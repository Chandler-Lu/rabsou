// SPDX-License-Identifier: AGPL-3.0-only
//! 从三字索引圈出候选，解压原文核对，再按正文的 BM25 分数排序。
mod query;

pub use query::{Flags, Query, parse};
pub use store::Input;

use anyhow::{Result, ensure};
use index::Candidates;
use rayon::prelude::*;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
use store::Reader;

#[derive(Debug, PartialEq)]
pub struct Hit {
    pub id: i64,
    pub count: usize,
    pub score: f64,
}

pub struct Engine {
    path: PathBuf,
    index: Candidates,
    lengths: BTreeMap<i64, u32>,
    average: f64,
    snapshot: Option<std::sync::Mutex<Reader>>,
}

/// 原文和序号在同一个 SQLite 读事务中取得，避免提交超过实际已处理的位置。
pub fn synchronize(dir: &Path) -> Result<usize> {
    let db = Reader::open(dir)?;
    index::synchronize(dir, db.sequence()?, |since| {
        let changes = match since {
            Some(seq) => db.changes(seq)?,
            None => db
                .lengths()?
                .into_iter()
                .map(|(id, _)| (id, false))
                .collect(),
        };
        Ok(changes.into_iter().map(move |(id, deleted)| {
            let content = if deleted { None } else { Some(db.body(id)?) };
            Ok((id, content))
        }))
    })
}

impl Engine {
    pub fn build<'a>(dir: &Path, inputs: impl IntoIterator<Item = Input<'a>>) -> Result<Self> {
        store::create(dir, inputs)?;
        synchronize(dir)?;
        Self::open(dir)
    }

    pub fn open(dir: &Path) -> Result<Self> {
        let mut engine = Self::from_snapshot(dir, Reader::open(dir)?)?;
        engine.snapshot = None;
        Ok(engine)
    }

    /// 桌面端在整批结果切换前持有同一事务，旧查询不会读到新文件内容。
    pub fn from_snapshot(dir: &Path, db: Reader) -> Result<Self> {
        let index = Candidates::open(dir, db.sequence()?)?;
        let lengths: BTreeMap<_, _> = db.lengths()?.into_iter().collect();
        let average =
            lengths.values().map(|&len| f64::from(len)).sum::<f64>() / lengths.len().max(1) as f64;
        Ok(Self {
            path: dir.into(),
            index,
            lengths,
            average,
            snapshot: Some(std::sync::Mutex::new(db)),
        })
    }

    pub fn candidates(&self, query: &Query) -> Result<Vec<i64>> {
        self.index.ids(&query.candidates())
    }

    pub fn search(&self, query: &Query) -> Result<Vec<Hit>> {
        self.verify(query, &self.candidates(query)?)
    }

    pub fn full_scan(&self, query: &Query) -> Result<Vec<Hit>> {
        self.verify(query, &self.lengths.keys().copied().collect::<Vec<_>>())
    }

    fn verify(&self, query: &Query, ids: &[i64]) -> Result<Vec<Hit>> {
        let batches = ids
            .par_chunks(64)
            .map(|chunk| {
                let local;
                let shared;
                let db = if let Some(snapshot) = &self.snapshot {
                    shared = snapshot
                        .lock()
                        .map_err(|_| anyhow::anyhow!("原文读取中断"))?;
                    &*shared
                } else {
                    local = Reader::open(&self.path)?;
                    &local
                };
                let mut matches = Vec::new();
                for &id in chunk {
                    ensure!(self.lengths.contains_key(&id), "候选编号不在原文库内");
                    if let Some(counts) = query.frequencies(&db.body(id)?) {
                        matches.push((id, counts));
                    }
                }
                Ok(matches)
            })
            .collect::<Result<Vec<_>>>()?;
        let rows: Vec<_> = batches.into_iter().flatten().collect();
        let Some((_, first)) = rows.first() else {
            return Ok(Vec::new());
        };
        let n = self.lengths.len() as f64;
        let weights: Vec<_> = (0..first.len())
            .map(|i| {
                let found = rows.iter().filter(|(_, counts)| counts[i] > 0).count() as f64;
                ((n - found + 0.5) / (found + 0.5)).ln_1p()
            })
            .collect();
        let mut hits: Vec<_> = rows
            .into_iter()
            .map(|(id, counts)| {
                let length = f64::from(self.lengths[&id]) / self.average.max(f64::EPSILON);
                let score = counts
                    .iter()
                    .zip(&weights)
                    .map(|(&count, &weight)| {
                        let f = count as f64;
                        weight * (f * 2.2) / (f + 1.2 * (0.25 + 0.75 * length))
                    })
                    .sum();
                Hit {
                    id,
                    count: counts.iter().sum(),
                    score,
                }
            })
            .collect();
        hits.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.id.cmp(&b.id)));
        Ok(hits)
    }
}
