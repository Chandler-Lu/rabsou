// SPDX-License-Identifier: AGPL-3.0-only
//! 主扫描和后台识别共用唯一写入器。队列只保留原文编号、图片锚点和文件版本。
use super::{Hash, Key, Pending};
use crate::{
    Extracted, Formats, Kind, MonitorEvent, Report,
    recognize::{
        Local,
        embedded::{Job, Storage},
        lanes::Lanes,
    },
    watch::Gate,
};
use anyhow::Result;
use std::{
    collections::{HashMap, VecDeque},
    io,
    ops::ControlFlow,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};
use store::{Input, Reader, Writer, catalog::Root};

type Shared = Mutex<Option<Writer>>;

pub(super) struct Work {
    pub id: i64,
    pub files: Vec<Pending>,
    pub roots: Vec<Root>,
    pub formats: Formats,
    pub kind: Kind,
    pub hash: Hash,
    pub parser: String,
    pub attempts: u8,
    pub partial: bool,
    pub pictures: Vec<extract::Picture>,
    pub external: Option<store::egress::Document>,
}

impl Work {
    fn priority(&self, preview: Option<i64>) -> (bool, i64) {
        (
            preview == Some(self.id),
            self.files
                .iter()
                .map(|f| f.meta.mtime)
                .max()
                .unwrap_or_default(),
        )
    }

    fn keys(&self) -> impl Iterator<Item = Key> + '_ {
        self.files
            .iter()
            .map(|f| (f.meta.root, f.meta.relative.clone()))
    }

    fn run(&self, data: &Path, writer: &Shared, gate: &Gate, lanes: &mut Lanes) -> Result<()> {
        let source = &self.files[0];
        let _current = gate.processing(&source.meta);
        let mut document = Reader::open(data)?.document(self.id)?;
        document.partial = self.partial;
        let mut doc = Extracted {
            document,
            pictures: self.pictures.clone(),
            pages: vec![],
            joins: 0,
            skipped_pictures: 0,
        };
        let mut local = Local::new(data, &self.formats);
        let mut links = Vec::new();
        let mut report = Report::default();
        let job = Job {
            root: source.meta.root,
            path: &source.path,
            hash: self.hash,
            external: self.external.clone(),
            resume_engine: source.resume_engine.as_deref(),
            gate,
        };
        let ControlFlow::Continue(flags) = local.pictures(
            Storage::Queued(writer, lanes),
            job,
            &mut doc,
            &mut links,
            &mut report,
        )?
        else {
            return Ok(());
        };
        let current = self
            .files
            .iter()
            .filter(|f| crate::document_unchanged(&f.path, self.hash))
            .collect::<Vec<_>>();
        let mut lock = writer.lock().unwrap();
        let Some(w) = lock.as_mut() else {
            return Ok(());
        };
        let changed = w.transaction(|batch| {
            let mut valid = vec![];
            for f in current {
                if batch.root_matches(&self.roots, f.meta.root)?
                    && batch.awaiting_pictures(&f.meta, self.id, &self.hash)?
                {
                    valid.push(f);
                }
            }
            if valid.is_empty() {
                return Ok(false);
            }
            let result = match flags {
                Ok(flags) => {
                    let partial = doc.document.partial;
                    let id = batch.put_with_flags(
                        Input {
                            hash: self.hash,
                            parser: &self.parser,
                            version: self.kind.version(),
                            document: doc.document,
                        },
                        flags,
                    )?;
                    batch.picture_links(id, &links)?;
                    Ok((id, partial))
                }
                Err(reason) => Err(reason),
            };
            for item in valid {
                item.save(
                    batch,
                    result,
                    if report.needs_model { 0 } else { self.attempts },
                )?;
            }
            batch.release_deferred(self.id)?;
            Ok(true)
        })?;
        if changed {
            search::synchronize(data)?;
            ipc::send(
                &mut io::stdout().lock(),
                &MonitorEvent::PicturesReady(
                    report.needs_model,
                    report.ocr_pages,
                    report.ocr_reused,
                ),
            )?;
        }
        Ok(())
    }
}

#[derive(Default)]
struct State {
    waiting: VecDeque<Work>,
    active: HashMap<Key, usize>,
    preview: Option<i64>,
    paused: bool,
    done: usize,
    total: usize,
    times: VecDeque<Instant>,
}

impl State {
    fn publish(&self) {
        let remaining = self.total.saturating_sub(self.done);
        let seconds = self
            .times
            .front()
            .zip(self.times.back())
            .filter(|_| self.times.len() > 1 && !self.paused)
            .map(|(first, last)| {
                ((last.duration_since(*first).as_secs_f64() * remaining as f64
                    / (self.times.len() - 1) as f64)
                    .ceil() as u64)
                    .max(1)
            });
        let _ = ipc::send(
            &mut io::stdout().lock(),
            &MonitorEvent::Recognition(self.done, self.total, seconds, self.paused),
        );
    }
}

#[derive(Default)]
pub(crate) struct Queue {
    state: Mutex<State>,
    wake: Condvar,
}

impl Queue {
    pub(super) fn push(&self, work: Work) {
        let mut state = self.state.lock().unwrap();
        if state.total == 0 {
            state.times.push_back(Instant::now());
        }
        state.total += work.pictures.len();
        for key in work.keys() {
            *state.active.entry(key).or_default() += 1;
        }
        if state.paused {
            state.publish();
        }
        state.waiting.push_back(work);
        self.wake.notify_all();
    }

    pub(super) fn contains(&self, key: &Key) -> bool {
        self.state.lock().unwrap().active.contains_key(key)
    }

    pub fn pause(&self, value: bool) {
        let mut state = self.state.lock().unwrap();
        state.paused = value;
        state.times.clear();
        if !value {
            state.times.push_back(Instant::now());
        }
        state.publish();
        self.wake.notify_all();
    }

    pub fn preview(&self, id: Option<i64>) {
        self.state.lock().unwrap().preview = id;
    }

    pub(crate) fn idle(&self) -> bool {
        self.state.lock().unwrap().active.is_empty()
    }

    pub fn paused(&self) -> bool {
        self.state.lock().unwrap().paused
    }

    pub fn wait(&self) {
        let mut state = self.state.lock().unwrap();
        while state.paused {
            state = self.wake.wait(state).unwrap();
        }
    }

    pub fn advance(&self, count: usize) {
        let mut state = self.state.lock().unwrap();
        state.done += count;
        for _ in 0..count {
            state.times.push_back(Instant::now());
            if state.times.len() > 51 {
                state.times.pop_front();
            }
        }
        state.publish();
    }

    pub fn start(gate: Arc<Gate>, data: PathBuf, writer: Arc<Shared>) {
        std::thread::spawn(move || {
            let queue = &gate.pictures;
            let mut lanes = Lanes::new(data.clone());
            loop {
                {
                    let mut state = queue.state.lock().unwrap();
                    while state.waiting.is_empty() || state.paused {
                        state = queue.wake.wait(state).unwrap();
                    }
                }
                gate.wait_for_scan();
                let (work, end) = {
                    let mut state = queue.state.lock().unwrap();
                    if state.paused {
                        continue;
                    }
                    let Some((index, _)) =
                        state.waiting.iter().enumerate().max_by_key(|(i, w)| {
                            (w.priority(state.preview), std::cmp::Reverse(*i))
                        })
                    else {
                        continue;
                    };
                    let work = state.waiting.remove(index).unwrap();
                    state.publish();
                    let end = state.done + work.pictures.len();
                    (work, end)
                };
                if work.run(&data, &writer, &gate, &mut lanes).is_err() {
                    // 文件被移动、移除或设置改变时，让下一轮扫描重新核对。
                    lanes = Lanes::new(data.clone());
                    std::thread::sleep(Duration::from_millis(50));
                }
                let mut state = queue.state.lock().unwrap();
                for key in work.keys() {
                    let count = state.active.get_mut(&key).unwrap();
                    *count -= 1;
                    if *count == 0 {
                        state.active.remove(&key);
                    }
                }
                state.done = end;
                if state.waiting.is_empty() {
                    state.done = 0;
                    state.total = 0;
                    state.times.clear();
                }
                state.publish();
            }
        });
    }
}
