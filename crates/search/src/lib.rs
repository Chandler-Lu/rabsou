// SPDX-License-Identifier: AGPL-3.0-only
//! 按文件合并名称与正文命中。相同原文只核对一次，不同副本分别判定。
mod query;

pub use query::{Flags, Query, parse};
pub use store::Input;

use anyhow::{Result, ensure};
use index::Candidates;
use rayon::prelude::*;
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
};
use store::Reader;

#[derive(Debug, PartialEq)]
pub struct Hit {
    pub id: i64,
    pub count: usize,
    pub name_hit: bool,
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

    /// 从原文快照取得编号，供自测建立独立于索引的文件清单。
    pub fn text_ids(&self) -> impl Iterator<Item = i64> + '_ {
        self.lengths.keys().copied()
    }

    pub fn candidates(&self, query: &Query) -> Result<Vec<i64>> {
        self.index.ids(&query.candidates())
    }

    /// 保留仅有原文、没有文件清单的检索入口，编号指向 texts。
    pub fn search(&self, query: &Query) -> Result<Vec<Hit>> {
        self.verify_bodies(query, self.candidates(query)?)
    }

    pub fn full_scan(&self, query: &Query) -> Result<Vec<Hit>> {
        self.verify_bodies(query, self.lengths.keys().copied())
    }

    fn verify_bodies(&self, query: &Query, ids: impl IntoIterator<Item = i64>) -> Result<Vec<Hit>> {
        if query.name_only {
            return Ok(Vec::new());
        }
        let work = ids
            .into_iter()
            .map(|id| Job {
                text_id: Some(id),
                files: vec![Name {
                    id,
                    terms: query.name_hits(""),
                }],
                name_hit: false,
                mtime: 0,
            })
            .collect::<Vec<_>>();
        self.verify(query, work, self.lengths.len())
    }

    /// 文件清单和本引擎必须来自同一份快照。结果编号指向文件，非共享原文。
    pub fn search_files(&self, query: &Query, files: &[FileRef<'_>]) -> Result<Vec<Hit>> {
        let groups = if query.name_only {
            Vec::new()
        } else {
            query
                .groups()
                .map(|plan| self.index.ids(&plan))
                .collect::<Result<Vec<_>>>()?
        };
        let mut by_text = HashMap::new();
        let mut work = Vec::<Job>::new();
        for file in files {
            let text_id = if query.name_only { None } else { file.text_id };
            let terms = query.name_hits(file.name);
            if !query.satisfied(&terms, |i, _| {
                text_id.is_some_and(|id| groups[i].binary_search(&id).is_ok())
            }) {
                continue;
            }
            // 此处核对的是实际文件名。绝不从候选中减去排除词的索引结果。
            if query.excluded(file.name) {
                continue;
            }
            let slot = *by_text.entry(text_id).or_insert_with(|| {
                work.push(Job {
                    text_id,
                    files: Vec::new(),
                    name_hit: false,
                    mtime: 0,
                });
                work.len() - 1
            });
            let job = &mut work[slot];
            job.name_hit |= terms.contains(&true);
            job.mtime = job.mtime.max(file.mtime);
            job.files.push(Name { id: file.id, terms });
        }
        work.sort_unstable_by(|a, b| b.name_hit.cmp(&a.name_hit).then(b.mtime.cmp(&a.mtime)));
        self.verify(query, work, files.len())
    }

    /// 跳过索引并独立逐文件核对。即使多个副本共用一段正文，也逐个读取。
    pub fn full_scan_files(&self, query: &Query, files: &[FileRef<'_>]) -> Result<Vec<Hit>> {
        let mut local = None;
        let mut rows = Vec::new();
        for file in files {
            let mut length = 0;
            let body = if !query.name_only
                && let Some(id) = file.text_id
            {
                let text = self.read_body(id, &mut local)?;
                length = self.lengths[&id];
                Some(text)
            } else {
                None
            };
            if let Some((terms, counts)) = query.scan(file.name, body.as_deref()) {
                rows.push((Name { id: file.id, terms }, length, counts));
            }
        }
        Ok(self.score(rows, files.len()))
    }

    fn read_body(&self, id: i64, local: &mut Option<Reader>) -> Result<String> {
        ensure!(self.lengths.contains_key(&id), "候选编号不在原文库内");
        // 同一快照只在读库时持锁，正则核对可以并行。
        if let Some(snapshot) = &self.snapshot {
            snapshot
                .lock()
                .map_err(|_| anyhow::anyhow!("原文读取中断"))?
                .body(id)
        } else {
            if local.is_none() {
                *local = Some(Reader::open(&self.path)?);
            }
            local.as_ref().unwrap().body(id)
        }
    }

    fn verify(&self, query: &Query, jobs: Vec<Job>, total: usize) -> Result<Vec<Hit>> {
        let batches = jobs
            .into_par_iter()
            .chunks(64)
            .map(|chunk| {
                let mut local = None;
                let mut matches = Vec::new();
                for job in chunk {
                    let (length, counts) = if let Some(id) = job.text_id {
                        let body = self.read_body(id, &mut local)?;
                        if query.excluded(&body) {
                            continue;
                        }
                        (self.lengths[&id], query.counts(&body))
                    } else {
                        // 仅文件名查询和没有正文的记录都不读取原文。
                        (0, vec![0; job.files[0].terms.len()])
                    };
                    for name in job.files {
                        if query
                            .satisfied(&name.terms, |_, range| counts[range].iter().any(|&n| n > 0))
                        {
                            matches.push((name, length, counts.clone()));
                        }
                    }
                }
                Ok(matches)
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(self.score(batches.into_iter().flatten().collect(), total))
    }

    fn score(&self, rows: Vec<(Name, u32, Vec<usize>)>, total: usize) -> Vec<Hit> {
        let Some((_, _, first)) = rows.first() else {
            return Vec::new();
        };
        let n = total as f64;
        let weights: Vec<_> = (0..first.len())
            .map(|i| {
                let found = rows
                    .iter()
                    .filter(|(name, _, counts)| counts[i] > 0 || name.terms[i])
                    .count() as f64;
                ((n - found + 0.5) / (found + 0.5)).ln_1p()
            })
            .collect();
        let mut hits: Vec<_> = rows
            .into_iter()
            .map(|(name, length, counts)| {
                let length = f64::from(length) / self.average.max(f64::EPSILON);
                let score = counts
                    .iter()
                    .zip(&weights)
                    .zip(&name.terms)
                    .map(|((&count, &weight), &in_name)| {
                        let f = count as f64;
                        let body = (f * 2.2) / (f + 1.2 * (0.25 + 0.75 * length));
                        weight * (body + if in_name { 1.5 } else { 0.0 })
                    })
                    .sum();
                Hit {
                    id: name.id,
                    count: counts.iter().sum(),
                    name_hit: name.terms.contains(&true),
                    score,
                }
            })
            .collect();
        hits.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.id.cmp(&b.id)));
        hits
    }
}

/// 文件名使用库中已规范化的末级名称，保留扩展名，不含所在目录。
#[derive(Clone, Copy)]
pub struct FileRef<'a> {
    pub id: i64,
    pub name: &'a str,
    pub text_id: Option<i64>,
    pub mtime: u64,
}

struct Name {
    id: i64,
    terms: Vec<bool>,
}

struct Job {
    text_id: Option<i64>,
    files: Vec<Name>,
    name_hit: bool,
    mtime: u64,
}
