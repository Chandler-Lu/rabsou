// SPDX-License-Identifier: AGPL-3.0-only
//! 索引进程内的后台任务。每一批提交后才报告进度，暂停时只收尾当前一批。
use crate::{quantize, split};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, VecDeque},
    path::Path,
    time::Instant,
};
use store::{
    Reader, egress,
    vectors::{Batch, Index},
};

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Progress {
    pub root: i64,
    pub done: usize,
    pub total: usize,
    pub parts: usize,
    pub stopped: bool,
    pub model: String,
    pub seconds: Option<u64>,
    pub rate: Option<f64>,
}

#[derive(Default)]
struct Speed(VecDeque<f64>);
impl Speed {
    fn sample(&mut self, count: usize, seconds: f64) -> Option<f64> {
        for _ in 0..count {
            if self.0.len() == 200 {
                self.0.pop_front();
            }
            self.0.push_back(seconds / count as f64);
        }
        let elapsed = self.0.iter().sum::<f64>();
        (elapsed > 0.).then(|| self.0.len() as f64 / elapsed)
    }
}

pub fn run(
    dir: &Path,
    embed: impl FnMut(Batch) -> Option<Vec<Vec<f32>>>,
    update: impl FnMut(Progress),
) -> Result<()> {
    run_selected(dir, |_| true, embed, update)
}

pub fn run_selected(
    dir: &Path,
    selected: impl Fn(&str) -> bool,
    mut embed: impl FnMut(Batch) -> Option<Vec<Vec<f32>>>,
    mut update: impl FnMut(Progress),
) -> Result<()> {
    let snapshot = egress::load(dir)?;
    if snapshot.grants.is_empty() && !dir.join("vectors.db").exists() {
        return Ok(());
    }
    let mut index = Index::open(dir)?;
    if snapshot.grants.is_empty() {
        return Ok(());
    }
    let lengths = Reader::open(dir)?
        .lengths()?
        .into_iter()
        .collect::<HashMap<_, _>>();
    for root in &snapshot.roots {
        let Some(grant) = snapshot.grants.get(&root.identity) else {
            continue;
        };
        if grant.paused || !selected(&grant.model) {
            continue;
        }
        let sources = Reader::open(dir)?.sources(root.id)?;
        // 尚未切块的文件按正文长度估计。进入每份文件后用实际剩余块数替换。
        let estimate = |s: &store::vectors::Source| {
            lengths.get(&s.text).copied().unwrap_or(0).div_ceil(450) as usize
        };
        let mut remaining = sources.iter().map(estimate).sum::<usize>();
        let mut speed = Speed::default();
        let mut state = Progress {
            model: grant.model.clone(),
            root: root.id,
            total: sources.len(),
            ..Default::default()
        };
        update(state.clone());
        let active = || -> Result<bool> {
            let fresh = egress::load(dir)?;
            Ok(fresh.grants.get(&root.identity) == Some(grant))
        };
        'file: for source in sources {
            remaining -= estimate(&source);
            if state.done.is_multiple_of(32) && !active()? {
                state.stopped = true;
                break;
            }
            if let Some(parts) = index.cached(source, &grant.model)? {
                state.parts += parts;
            } else {
                let doc = {
                    let db = Reader::open(dir)?;
                    if source.name(&db).is_err() {
                        state.done += 1;
                        continue;
                    }
                    db.document(source.text)?
                };
                let chunks = split(&doc);
                let pending = index.prepare(source, &grant.model, &chunks)?;
                state.parts += chunks.len() - pending.len();
                let mut pending_count = pending.len();
                for ids in pending.chunks(16) {
                    if !active()? {
                        state.stopped = true;
                        break 'file;
                    }
                    let texts = ids
                        .iter()
                        .map(|&(_, i)| chunks[i].content(&doc.text).unwrap())
                        .collect();
                    let job = Batch {
                        identity: root.identity.clone(),
                        model: grant.model.clone(),
                        source,
                        texts,
                    };
                    let start = Instant::now();
                    let Some(rows) = embed(job) else {
                        state.stopped = true;
                        break 'file;
                    };
                    ensure!(rows.len() == ids.len(), "向量数量不匹配");
                    let packed = rows
                        .iter()
                        .map(|v| quantize(v))
                        .collect::<Option<Vec<_>>>()
                        .ok_or_else(|| anyhow::anyhow!("无效向量"))?;
                    index.save(source, &grant.model, ids, &packed)?;
                    pending_count -= ids.len();
                    state.rate = speed.sample(ids.len(), start.elapsed().as_secs_f64());
                    state.seconds = state
                        .rate
                        .map(|rate| ((remaining + pending_count) as f64 / rate).ceil() as u64);
                    state.parts += ids.len();
                    update(state.clone());
                }
            }
            state.done += 1;
            if state.done.is_multiple_of(32) {
                update(state.clone());
            }
        }
        state.seconds = None;
        update(state);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use store::{Input, Writer, catalog, egress::Grant};
    #[test]
    fn only_last_two_hundred_parts_affect_speed() {
        let mut speed = Speed::default();
        speed.sample(50, 500.);
        for _ in 0..13 {
            speed.sample(16, 8.);
        }
        assert_eq!(speed.0.len(), 200);
        assert_eq!(speed.sample(1, 0.5), Some(2.0));
    }
    #[test]
    fn pause_resume_restart_and_change_model_without_duplicate_requests() -> Result<()> {
        let d = tempfile::tempdir()?;
        let dir = d.path();
        let mut writer = Writer::create(dir)?;
        let id = catalog::register(dir, "合成卷", "/", "合成目录", 1)?;
        writer.transaction(|w| {
            let text = w.put(Input::plain(&"甲".repeat(9000)))?;
            for file in ["甲", "副本"] {
                w.save_file(
                    &catalog::FileMeta {
                        root: id,
                        relative: file.into(),
                        size: 1,
                        mtime: 1,
                        ctime: 1,
                    },
                    file,
                    Ok((text, false)),
                    0,
                )?;
            }
            Ok(())
        })?;
        let change = |model: &str, paused: bool| -> Result<()> {
            let s = egress::load(dir)?;
            egress::set_grant(
                dir,
                &s,
                &s.roots[0].identity,
                Some(Grant {
                    model: model.into(),
                    paused,
                }),
            )
        };
        run(dir, |_| panic!(), |_| panic!())?;
        assert!(!dir.join("vectors.db").exists());
        change("first", false)?;
        let mut emitted = 0;
        let mut last = Progress::default();
        run(
            dir,
            |job| {
                emitted += job.texts.len();
                change("first", true).unwrap();
                Some(vec![vec![1., 2.]; job.texts.len()])
            },
            |p| last = p,
        )?;
        assert_eq!(emitted, 16);
        assert!(last.stopped);
        run(dir, |_| panic!(), |_| panic!())?;
        change("first", false)?;
        run(
            dir,
            |job| {
                emitted += job.texts.len();
                Some(vec![vec![1., 2.]; job.texts.len()])
            },
            |p| last = p,
        )?;
        assert_eq!((last.done, last.total, last.parts, emitted), (1, 1, 20, 20));
        run(dir, |_| panic!(), |_| {})?;
        change("second", false)?;
        run(
            dir,
            |job| {
                emitted += job.texts.len();
                Some(vec![vec![1., 2., 3.]; job.texts.len()])
            },
            |_| {},
        )?;
        assert_eq!(emitted, 40);
        Ok(())
    }
}
