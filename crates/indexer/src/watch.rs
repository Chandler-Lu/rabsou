// SPDX-License-Identifier: AGPL-3.0-only
//! notify 提醒目录可能有变化。通知丢失时仍以目录比对为准，不依赖事件的到达顺序。
use super::{Process, Report, Request, run_job, scan::Scanner};
use anyhow::Result;
use notify::{RecursiveMode, Watcher};
use std::{
    io,
    path::Path,
    sync::{Arc, Condvar, Mutex, mpsc},
    time::{Duration, Instant},
};

pub fn index(data: &Path) -> io::Result<Report> {
    let start = || {
        run_job(Request::Index {
            data: data.to_owned(),
            watch: false,
        })
    };
    match start() {
        Err(err) if err.kind() == io::ErrorKind::BrokenPipe => start(),
        result => result,
    }
}

pub struct Monitor(Process);

#[derive(serde::Serialize, serde::Deserialize)]
pub enum MonitorEvent {
    Embed(store::vectors::Batch),
    VectorProgress(semantic::build::Progress),
    VectorError,
    VectorsCleared(String, bool),
    Recognize(
        store::egress::Document,
        #[serde(skip)] Option<ocr::RgbImage>,
    ),
    Current(Vec<(i64, String)>),
    // 根目录编号、已处理文件数、待处理总数。
    Progress(Vec<(i64, usize, usize)>),
    Upgrade(usize, usize),
    SpaceNeeded(u64),
    Repaired(bool),
    GuideIndex,
    PicturesReady(bool, usize, usize),
    Recognition(usize, usize, Option<u64>, bool),
    Snapshot(Report, ScanStatus),
    Paused(bool),
}

#[derive(serde::Serialize, serde::Deserialize)]
pub enum Control {
    RecognitionPause(bool),
    Preview(Option<i64>),
    Repair(crate::health::Repair),
    Current,
    FormatsChanged,
    RefreshVectors,
    ClearVectors(String),
    Embedded(Option<Vec<Vec<f32>>>),
    Plan(store::egress::Plan),
    Recognized(Option<Vec<Vec<text::OcrLine>>>),
    Retry(i64),
    RetryFiles { project: i64, ids: Vec<i64> },
    Rebuild { project: i64, roots: Vec<i64> },
    Deep(Vec<i64>),
    Rescan(i64),
    Pause(bool),
}

type Reply = mpsc::Sender<Option<Vec<Vec<text::OcrLine>>>>;

#[derive(Clone)]
pub struct Controller(Arc<Mutex<std::process::ChildStdin>>);

impl Controller {
    pub fn send(&mut self, command: Control) -> io::Result<()> {
        ipc::send(&mut *self.0.lock().unwrap(), &command)
    }
}

#[derive(Default)]
pub(crate) struct Gate {
    pub pictures: crate::scan::queue::Queue,
    external: Mutex<()>,
    current: Mutex<std::collections::HashMap<std::thread::ThreadId, (i64, String)>>,
    paused: Mutex<bool>,
    scanning: Mutex<bool>,
    scanned: Condvar,
    reply: Mutex<Option<Reply>>,
    wake: Condvar,
}

struct Processing<'a> {
    gate: &'a Gate,
    thread: std::thread::ThreadId,
    previous: Option<(i64, String)>,
}

impl Drop for Processing<'_> {
    fn drop(&mut self) {
        // 离开压缩包成员时恢复外层文件，出错返回时也清理。
        let mut files = self.gate.current.lock().unwrap();
        if let Some(previous) = self.previous.take() {
            files.insert(self.thread, previous);
        } else {
            files.remove(&self.thread);
        }
    }
}

impl Gate {
    pub fn processing(&self, file: &store::catalog::FileMeta) -> impl Drop + '_ {
        let thread = std::thread::current().id();
        let previous = self
            .current
            .lock()
            .unwrap()
            .insert(thread, (file.root, file.relative.clone()));
        Processing {
            gate: self,
            thread,
            previous,
        }
    }

    fn files(&self) -> Vec<(i64, String)> {
        let mut files: Vec<_> = self.current.lock().unwrap().values().cloned().collect();
        files.sort();
        files.dedup();
        files
    }

    // 索引串行等待本次答复，控制线程仍可接收暂停或设置变更。
    pub fn recognize(&self, doc: store::egress::Document) -> Option<Vec<Vec<text::OcrLine>>> {
        self.recognize_with(doc, None)
    }

    pub fn recognize_with(
        &self,
        doc: store::egress::Document,
        image: Option<&ocr::RgbImage>,
    ) -> Option<Vec<Vec<text::OcrLine>>> {
        let _request = self.external.lock().ok()?;
        if doc.embedded != image.is_some() {
            return None;
        }
        let (tx, rx) = mpsc::channel();
        *self.reply.lock().ok()? = Some(tx);
        {
            let mut out = io::stdout().lock();
            ipc::send(&mut out, &MonitorEvent::Recognize(doc, None)).ok()?;
            if let Some(image) = image {
                crate::pictures::write_rgb(&mut out, image).ok()?;
            }
        }
        rx.recv().ok()?
    }
    pub fn wait(&self) {
        let mut paused = self.paused.lock().unwrap();
        while *paused {
            paused = self.wake.wait(paused).unwrap();
        }
    }

    pub(crate) fn wait_for_scan(&self) {
        let mut active = self.scanning.lock().unwrap();
        while *active {
            active = self.scanned.wait(active).unwrap();
        }
        drop(active);
        self.wait();
    }

    fn paused(&self) -> bool {
        *self.paused.lock().unwrap()
    }

    fn set(&self, paused: bool) {
        *self.paused.lock().unwrap() = paused;
        self.wake.notify_all();
    }
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct ScanStatus {
    pub scanned: Vec<i64>,
    pub offline: Vec<i64>,
    #[serde(default)]
    pub unreadable: std::collections::BTreeMap<i64, usize>,
}

impl Monitor {
    pub fn start(data: &Path) -> io::Result<Self> {
        Self::start_with_plan(data, Default::default())
    }

    pub fn start_with_plan(data: &Path, plan: store::egress::Plan) -> io::Result<Self> {
        let mut process = Process::start("--worker")?;
        ipc::send(
            process.0.stdin.as_mut().unwrap(),
            &Request::WatchProjects(data.to_owned(), plan),
        )?;
        Ok(Self(process))
    }

    /// 分别采样当前进程和索引进程的常驻字节数、系统记账的物理内存。
    #[cfg(target_os = "macos")]
    pub fn memory_bytes(&self) -> io::Result<[(u64, u64); 2]> {
        fn usage(pid: u32) -> io::Result<(u64, u64)> {
            let mut info = std::mem::MaybeUninit::<libc::rusage_info_v2>::uninit();
            // 给内核提供与 RUSAGE_INFO_V2 相同版本的缓冲区，调用成功后才读取。
            let result = unsafe {
                libc::proc_pid_rusage(pid as i32, libc::RUSAGE_INFO_V2, info.as_mut_ptr().cast())
            };
            if result != 0 {
                return Err(io::Error::last_os_error());
            }
            let info = unsafe { info.assume_init() };
            Ok((info.ri_resident_size, info.ri_phys_footprint))
        }
        Ok([usage(std::process::id())?, usage(self.0.0.id())?])
    }

    pub fn take_sender(&mut self) -> Option<Controller> {
        self.0
            .0
            .stdin
            .take()
            .map(|input| Controller(Arc::new(Mutex::new(input))))
    }

    pub fn next_report(&mut self) -> io::Result<Report> {
        Ok(self.next_snapshot()?.0)
    }

    pub fn next_snapshot(&mut self) -> io::Result<(Report, ScanStatus)> {
        loop {
            if let MonitorEvent::Snapshot(report, status) = self.next_event()? {
                return Ok((report, status));
            }
        }
    }

    pub fn next_event(&mut self) -> io::Result<MonitorEvent> {
        let input = self.0.0.stdout.as_mut().unwrap();
        let mut event = ipc::receive(input)?;
        if let MonitorEvent::Recognize(ref job, ref mut image) = event
            && job.embedded
        {
            *image =
                Some(crate::pictures::read_rgb(input)?.map_err(|_| io::ErrorKind::InvalidData)?);
        }
        Ok(event)
    }
}

fn notify_roots(
    scanner: &Scanner,
    data: &Path,
    tx: mpsc::SyncSender<()>,
) -> Option<notify::RecommendedWatcher> {
    let cache = data.to_owned();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if let Ok(event) = &event
            && !event.need_rescan()
            && (event.kind.is_access()
                || (!event.paths.is_empty() && event.paths.iter().all(|p| p.starts_with(&cache))))
        {
            return;
        }
        // 错误、丢失通知和普通变更都触发一次完整元数据比对，队列中最多放一个提醒。
        let _ = tx.try_send(());
    })
    .ok()?;
    for root in &scanner.roots {
        if root.kind != store::catalog::VolumeKind::Internal {
            continue;
        }
        watcher
            .watch(&root.path()?, RecursiveMode::Recursive)
            .ok()?;
    }
    Some(watcher)
}

fn clear_vectors(dir: &Path, model: &str) -> Result<()> {
    let snapshot = store::egress::load(dir)?;
    anyhow::ensure!(
        !snapshot.grants.values().any(|g| g.model == model),
        "请先停用该模型的文件夹"
    );
    let mut index = store::vectors::Index::open(dir)?;
    index.clear_model(model)?;
    Ok(())
}

pub(crate) enum Mode {
    Repair,
    Once,
    Watch,
    Projects(store::egress::Plan),
}

pub(crate) fn run(data: &Path, mode: Mode) -> Result<()> {
    let once_repair = matches!(mode, Mode::Repair);
    let watch = !matches!(mode, Mode::Once | Mode::Repair);
    let projects = matches!(mode, Mode::Projects(_));
    let writer = if projects && data.join("main.db").try_exists()? {
        let mut writer = store::Writer::open(data)?;
        writer.reset_interrupted()?;
        let mut upgrading = false;
        let result = search::synchronize_progress(data, |done, total| {
            upgrading = true;
            ipc::send(
                &mut io::stdout().lock(),
                &MonitorEvent::Upgrade(done, total),
            )?;
            Ok(())
        });
        if let Err(err) = &result
            && let Some(needed) = err.downcast_ref::<search::SpaceNeeded>()
        {
            ipc::send(
                &mut io::stdout().lock(),
                &MonitorEvent::SpaceNeeded(needed.0),
            )?;
            return Ok(());
        }
        result?;
        if upgrading {
            ipc::send(&mut io::stdout().lock(), &MonitorEvent::Upgrade(0, 0))?;
        }
        writer
    } else if data.join("main.db").try_exists()? {
        super::restore(data)?.0
    } else {
        store::Writer::create(data)?
    };
    let data = data.canonicalize()?;
    let shared = Arc::new(Mutex::new(Some(writer)));
    let mut scanner = Scanner::default();
    let (tx, rx) = mpsc::sync_channel(1);
    let (command_tx, commands) = mpsc::channel();
    let gate = Arc::new(Gate::default());
    if let Mode::Projects(plan) = mode {
        scanner.defer_new = true;
        scanner.plan = plan;
    }
    let (vectors, refresh) = mpsc::sync_channel(1);
    let (answers, responses) = mpsc::channel();
    if projects {
        crate::scan::queue::Queue::start(gate.clone(), data.clone(), shared.clone());
        let dir = data.clone();
        let wait = gate.clone();
        let (clears, deletions) = mpsc::channel::<String>();
        std::thread::spawn(move || {
            let publish = |event| ipc::send(&mut io::stdout().lock(), &event);
            let cache = local_models::EmbeddingCache::default();
            while refresh.recv().is_ok() {
                for model in deletions.try_iter() {
                    let result = clear_vectors(&dir, &model);
                    let _ = publish(MonitorEvent::VectorsCleared(model, result.is_ok()));
                }
                wait.wait_for_scan();
                let Ok(active) = local_models::selected_embedding(&dir) else {
                    let _ = publish(MonitorEvent::VectorError);
                    continue;
                };
                let selected = |key: &str| match &active {
                    Some(m) => m.key == key,
                    None => !key.starts_with("local:"),
                };
                let result = semantic::build::run_selected(
                    &dir,
                    selected,
                    |job| {
                        wait.wait_for_scan();
                        if job.model.starts_with("local:") {
                            let texts = job.texts.iter().map(String::as_str).collect::<Vec<_>>();
                            return cache
                                .with(&dir, &job.model, |model| model.documents(&texts))
                                .ok();
                        }
                        if local_models::selected_embedding(&dir).ok()?.is_some() {
                            return None;
                        }
                        publish(MonitorEvent::Embed(job)).ok()?;
                        responses.recv().ok()?
                    },
                    |progress| {
                        let _ = publish(MonitorEvent::VectorProgress(progress));
                    },
                );
                if result.is_err() {
                    let _ = publish(MonitorEvent::VectorError);
                }
            }
        });
        let refresh = vectors.clone();
        let wake = tx.clone();
        let gate = gate.clone();
        std::thread::spawn(move || {
            let mut input = io::stdin().lock();
            while let Ok(command) = ipc::receive::<Control>(&mut input) {
                if let Control::Embedded(rows) = command {
                    let _ = answers.send(rows);
                    continue;
                }
                if let Control::ClearVectors(model) = command {
                    let _ = clears.send(model);
                    let _ = refresh.try_send(());
                    continue;
                }
                if let Control::RefreshVectors = command {
                    let _ = refresh.try_send(());
                    continue;
                }
                if let Control::Recognized(result) = command {
                    if let Some(reply) = gate.reply.lock().unwrap().take() {
                        let _ = reply.send(result);
                    }
                    continue;
                }
                if let Control::Preview(id) = command {
                    gate.pictures.preview(id);
                    continue;
                }
                if let Control::RecognitionPause(value) = command {
                    gate.pictures.pause(value);
                    continue;
                }
                if let Control::Current = command {
                    let files = gate.files();
                    let _ = ipc::send(&mut io::stdout().lock(), &MonitorEvent::Current(files));
                    continue;
                }
                if let Control::Pause(value) = command {
                    let mut out = io::stdout().lock();
                    gate.set(value);
                    let _ = ipc::send(&mut out, &MonitorEvent::Paused(value));
                } else if command_tx.send(command).is_err() {
                    break;
                }
                let _ = wake.try_send(());
            }
            gate.reply.lock().unwrap().take();
            gate.set(false);
        });
    }
    let mut watcher = None;
    let mut initial = true;
    let mut check_segments = true;
    loop {
        let previous = scanner.roots.clone();
        gate.wait();
        let jobs = commands.try_iter().collect::<Vec<_>>();
        let mut repaired = None;
        let mut writer = shared.lock().unwrap();
        for job in &jobs {
            if let Control::Repair(plan) = job {
                writer.take();
                let result = crate::health::apply(&data, plan);
                *writer = Some(store::Writer::open(&data)?);
                repaired = Some(result.is_ok());
                if result.is_ok() {
                    initial = true;
                }
            }
        }
        *gate.scanning.lock().unwrap() = true;
        let report = scanner.scan(
            &data,
            writer.as_mut().unwrap(),
            initial,
            &jobs,
            &gate,
            |counts| {
                if projects {
                    let entries = counts
                        .iter()
                        .map(|(&id, &(done, total))| (id, done, total))
                        .collect();
                    ipc::send(&mut io::stdout().lock(), &MonitorEvent::Progress(entries))?;
                }
                Ok(())
            },
        )?;
        *gate.scanning.lock().unwrap() = false;
        gate.scanned.notify_all();
        if watch && (initial || scanner.roots != previous) {
            watcher = notify_roots(&scanner, &data, tx.clone());
        }
        if let Some(mut report) = report {
            check_segments = true;
            if !watch {
                // 单次建库在最后一批写入结束后整理，失败时已有段仍可查。
                let _ = search::merge_idle(&data);
            }
            report.polling = watch && watcher.is_none();
            if projects {
                let status = ScanStatus {
                    scanned: scanner.roots.iter().map(|r| r.id).collect(),
                    offline: scanner.offline.iter().copied().collect(),
                    unreadable: scanner.unreadable.clone(),
                };
                ipc::send(
                    &mut io::stdout().lock(),
                    &MonitorEvent::Snapshot(report, status),
                )?;
                let _ = vectors.try_send(());
            } else if !once_repair {
                ipc::send(&mut io::stdout().lock(), &report)?;
            }
        }
        if let Some(ok) = repaired {
            ipc::send(&mut io::stdout().lock(), &MonitorEvent::Repaired(ok))?;
        }
        drop(writer);
        if !watch {
            return Ok(());
        }
        initial = false;
        // 即使监听启动成功，定期核对也能发现静默丢事件和根目录配置变化。
        let interval = if watcher.is_none() {
            Duration::from_millis(650)
        } else {
            Duration::from_secs(2)
        };
        let wait = scanner.deadline().map_or(interval, |t| {
            t.saturating_duration_since(Instant::now()).min(interval)
        });
        if rx.recv_timeout(wait).is_ok() {
            std::thread::sleep(Duration::from_millis(60));
            let _ = rx.try_recv();
        } else if check_segments
            && scanner.deadline().is_none()
            && !gate.paused()
            && gate.pictures.idle()
            && let Ok(_writer) = shared.try_lock()
        {
            // 监听和识别都空闲后再合并。整理失败时，下一次发布或重启会重试。
            let _ = search::merge_idle(&data);
            check_segments = false;
        }
    }
}

#[test]
fn current_files_track_parallel_work_and_restore_archive() {
    let gate = Gate::default();
    let file = |name: &str| store::catalog::FileMeta {
        root: 1,
        relative: name.into(),
        size: 0,
        mtime: 0,
        ctime: 0,
    };
    {
        let _archive = gate.processing(&file("a.zip"));
        {
            let _member = gate.processing(&file("a.zip/b.txt"));
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    let _other = gate.processing(&file("c.pdf"));
                    assert_eq!(
                        gate.files(),
                        [(1, "a.zip/b.txt".into()), (1, "c.pdf".into())]
                    );
                });
            });
        }
        assert_eq!(gate.files(), [(1, "a.zip".into())]);
    }
    assert!(gate.files().is_empty());
}
