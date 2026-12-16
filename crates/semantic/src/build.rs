// SPDX-License-Identifier: AGPL-3.0-only
//! 索引进程内的后台任务。每一批提交后才报告进度，暂停时只收尾当前一批。
use crate::{quantize, split};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::Path;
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
}

pub fn run(
    dir: &Path,
    mut embed: impl FnMut(Batch) -> Option<Vec<Vec<f32>>>,
    mut update: impl FnMut(Progress),
) -> Result<()> {
    let snapshot = egress::load(dir)?;
    if snapshot.grants.is_empty() && !dir.join("vectors.db").exists() {
        return Ok(());
    }
    let mut index = Index::open(dir)?;
    for root in &snapshot.roots {
        let Some(grant) = snapshot.grants.get(&root.identity) else {
            continue;
        };
        if grant.paused {
            continue;
        }
        let sources = Reader::open(dir)?.sources(root.id)?;
        let mut state = Progress {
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
                    state.parts += ids.len();
                    update(state.clone());
                }
            }
            state.done += 1;
            if state.done.is_multiple_of(32) {
                update(state.clone());
            }
        }
        update(state);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use store::{Input, Writer, catalog, egress::Grant};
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
