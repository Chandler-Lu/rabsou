// SPDX-License-Identifier: AGPL-3.0-only
//! 按文件合并名称与正文命中。相同原文只核对一次，不同副本分别判定。
mod approx;
pub use approx::Lattice;
mod initials;
mod memory;
pub use memory::Memory;
mod near;
mod synonyms;
pub use synonyms::Dictionary;
mod pdf;
pub use pdf::PdfRun;
mod preview;
pub use preview::{Direction, Preview, PreviewRequest, passage};
mod query;
mod rank;
mod ranked;
pub use ranked::RankProgress;
mod similar;
pub use similar::MatchedPassages;
mod stream;
pub use query::{Snippet, TermShape, cross_line_pattern, shape, without_exclusions};
use rank::Corpus;
pub use rank::{Rank, SortKey, SortOrder};
use std::sync::atomic::{AtomicBool, Ordering};
pub use stream::Progress;

pub use query::{Flags, Query, parse, parse_expanded, parse_relaxed, parse_with_distance};
pub use store::Input;

use anyhow::{Result, ensure};
use index::Candidates;
use rayon::prelude::*;
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
};
use store::Reader;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    pub id: i64,
    pub count: usize,
    pub name_hit: bool,
    pub score: f64,
}

/// 连续编号直接寻址。删除造成编号空洞时只增加一列有序编号。
#[derive(Default)]
struct Lengths {
    first: i64,
    sparse: Vec<i64>,
    values: Vec<u32>,
}

impl Lengths {
    fn from_sorted(rows: Vec<(i64, u32)>) -> Self {
        let first = rows.first().map_or(0, |row| row.0);
        let dense = rows
            .last()
            .is_none_or(|row| row.0.checked_sub(first) == Some(rows.len() as i64 - 1));
        let sparse = if dense {
            Vec::new()
        } else {
            rows.iter().map(|r| r.0).collect()
        };
        Self {
            first,
            sparse,
            values: rows.iter().map(|r| r.1).collect(),
        }
    }

    fn len(&self) -> usize {
        self.values.len()
    }

    fn ids(&self) -> impl Iterator<Item = i64> + '_ {
        (0..self.len()).map(|i| {
            self.sparse
                .get(i)
                .copied()
                .unwrap_or_else(|| self.first + i as i64)
        })
    }

    fn get(&self, id: &i64) -> Option<&u32> {
        let slot = if self.sparse.is_empty() {
            usize::try_from(id.checked_sub(self.first)?).ok()?
        } else {
            self.sparse.binary_search(id).ok()?
        };
        self.values.get(slot)
    }

    fn contains_key(&self, id: &i64) -> bool {
        self.get(id).is_some()
    }
}

impl std::ops::Index<&i64> for Lengths {
    type Output = u32;
    fn index(&self, id: &i64) -> &Self::Output {
        self.get(id).expect("已核对的正文编号")
    }
}

pub struct Engine {
    path: PathBuf,
    index: Option<Candidates>,
    memory: Option<std::sync::Arc<Memory>>,
    lengths: Lengths,
    chars: u64,
    snapshot: Option<std::sync::Mutex<Reader>>,
}

/// 原文和序号在同一个 SQLite 读事务中取得，避免提交超过实际已处理的位置。
pub fn synchronize(dir: &Path) -> Result<usize> {
    synchronize_progress(dir, |_, _| Ok(()))
}

pub use index::{SpaceNeeded, merge_idle};

/// 校验同一快照的序号、文档数和均匀抽取的正文片段。
pub fn check_index(dir: &Path, full: bool, stop: &std::sync::atomic::AtomicBool) -> Result<()> {
    let db = Reader::open(dir)?;
    let index = Candidates::open(dir, db.sequence()?)?;
    let count = db.text_count()?;
    index.validate(count, full)?;
    if count == 0 {
        return Ok(());
    }
    let ids = db.text_ids_after(0)?;
    for i in 0..count.min(200) {
        ensure!(
            !stop.load(std::sync::atomic::Ordering::Relaxed),
            "已停止体检"
        );
        let id = ids[i * count / count.min(200)];
        let body = db.body(id)?;
        if let Some(gram) = text::trigrams(&body).next() {
            let plan = index::Plan::Lit(gram.iter().collect());
            ensure!(index.ids(&plan)?.contains(&id), "抽样反查失败");
        }
    }
    Ok(())
}

pub fn rebuild_index(dir: &Path) -> Result<usize> {
    let db = Reader::open(dir)?;
    index::rebuild(dir, db.sequence()?, |_, after| {
        Ok(db
            .text_ids_after(after)?
            .into_iter()
            .map(move |id| Ok((id, Some(db.body(id)?)))))
    })
}

pub fn synchronize_progress(
    dir: &Path,
    mut progress: impl FnMut(usize, usize) -> Result<()>,
) -> Result<usize> {
    let db = Reader::open(dir)?;
    index::synchronize(dir, db.sequence()?, |since, after| {
        let changes = match since {
            Some(seq) => db.changes(seq)?,
            None => db
                .text_ids_after(after)?
                .into_iter()
                .map(|id| (id, false))
                .collect(),
        };
        let total = if since.is_none() { db.text_count()? } else { 0 };
        let offset = total.saturating_sub(changes.len());
        Ok(changes
            .into_iter()
            .enumerate()
            .map(move |(i, (id, deleted))| {
                if total > 0 && (i.is_multiple_of(1000) || i + 1 == total - offset) {
                    progress(offset + i, total)?;
                }
                let content = if deleted { None } else { Some(db.body(id)?) };
                Ok((id, content))
            }))
    })
}

impl Engine {
    pub fn uses_legacy_index(&self) -> bool {
        self.index.as_ref().is_some_and(Candidates::is_legacy)
    }

    fn disk_index(&self) -> Result<&Candidates> {
        self.index
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("临时搜索没有索引"))
    }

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
        let lengths = match index.lengths()? {
            Some(values) => values,
            None => db.lengths()?,
        };
        let lengths = Lengths::from_sorted(lengths);
        let chars = lengths.values.iter().map(|&len| u64::from(len)).sum();
        Ok(Self {
            path: dir.into(),
            index: Some(index),
            memory: None,
            lengths,
            chars,
            snapshot: Some(std::sync::Mutex::new(db)),
        })
    }

    /// 从原文快照取得编号，供自测建立独立于索引的文件清单。
    pub fn text_ids(&self) -> impl Iterator<Item = i64> + '_ {
        self.lengths.ids()
    }

    pub fn file_state(&self, id: i64) -> Result<(String, u32, Option<u32>)> {
        if let Some(db) = &self.snapshot {
            return db.lock().unwrap().file_state(id);
        }
        Reader::open(&self.path)?.file_state(id)
    }

    pub fn diagnostic_body(&self, id: i64) -> Result<String> {
        self.read_body(id, &mut None)
    }

    pub fn file_candidate(&self, query: &Query, name: &str, id: i64) -> Result<bool> {
        let groups = query
            .groups()
            .map(|plan| {
                Ok(plan == index::Plan::All
                    || self.disk_index()?.ids(&plan)?.binary_search(&id).is_ok())
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(query.satisfied(&query.name_hits(name), |i, _| {
            query.group_searches_body(i) && groups[i]
        }))
    }

    pub fn candidates(&self, query: &Query) -> Result<Vec<i64>> {
        self.disk_index()?.ids(&query.candidates())
    }

    /// 保留仅有原文、没有文件清单的检索入口，编号指向 texts。
    pub fn search(&self, query: &Query) -> Result<Vec<Hit>> {
        self.verify_bodies(query, self.candidates(query)?)
    }

    pub fn full_scan(&self, query: &Query) -> Result<Vec<Hit>> {
        self.verify_bodies(query, self.lengths.ids())
    }

    fn verify_bodies(&self, query: &Query, ids: impl IntoIterator<Item = i64>) -> Result<Vec<Hit>> {
        if query.name_only() {
            return Ok(Vec::new());
        }
        let work = ids
            .into_iter()
            .map(|id| Job {
                text_id: Some(id),
                files: smallvec::smallvec![Name {
                    id,
                    terms: query.name_hits(""),
                }],
                name_hit: false,
                mtime: 0,
            })
            .collect::<Vec<_>>();
        let mut hits = self.verify(
            query,
            work,
            self.body_scoring(query)?,
            Corpus {
                total: self.lengths.len(),
                chars: self.chars,
            },
        )?;
        hits.sort_unstable_by(|a, b| b.score.total_cmp(&a.score).then(a.id.cmp(&b.id)));
        Ok(hits)
    }

    /// 文件清单和本引擎必须来自同一份快照。结果编号指向文件，非共享原文。
    pub fn search_files(&self, query: &Query, files: &[FileRef<'_>]) -> Result<Vec<Hit>> {
        let mut hits = self.matching_files(query, files)?;
        sort_default(&mut hits, files);
        Ok(hits)
    }

    fn corpus(&self, query: &Query, files: &[FileRef<'_>]) -> Corpus {
        // 平均长度和 N 必须来自同一批文件。共用原文的副本各计一次。
        let chars = if query.name_only() {
            0
        } else {
            files
                .iter()
                .filter_map(|f| self.lengths.get(&f.text_id?))
                .map(|&n| u64::from(n))
                .sum()
        };
        Corpus {
            total: files.len(),
            chars,
        }
    }

    /// 交给持有文件大小和类型的上层按指定顺序排列，避免二次排序。
    pub fn matching_files(&self, query: &Query, files: &[FileRef<'_>]) -> Result<Vec<Hit>> {
        let work = self.jobs(query, files, &AtomicBool::new(false))?;
        self.verify(
            query,
            work,
            self.file_scoring(query, files)?,
            self.corpus(query, files),
        )
    }

    fn jobs(
        &self,
        query: &Query,
        files: &[FileRef<'_>],
        cancelled: &AtomicBool,
    ) -> Result<Vec<Job>> {
        let groups = if query.name_only() {
            Vec::new()
        } else {
            query
                .groups()
                .take_while(|_| !cancelled.load(Ordering::Relaxed))
                // 全量候选只需确认文件有正文，避免从倒排索引复制全部编号。
                .map(|plan| match plan {
                    index::Plan::All => Ok(None),
                    _ => self.disk_index()?.ids(&plan).map(Some),
                })
                .collect::<Result<Vec<_>>>()?
        };
        let mut by_text = HashMap::with_capacity(if query.name_only() {
            0
        } else {
            self.lengths.len().min(files.len())
        });
        let mut work = Vec::<Job>::with_capacity(files.len());
        for file in files {
            if cancelled.load(Ordering::Relaxed) {
                return Ok(Vec::new());
            }
            let text_id = if query.name_only() {
                None
            } else {
                file.text_id
            };
            let terms = query.name_hits(file.name);
            if !query.satisfied(&terms, |i, _| {
                query.group_searches_body(i)
                    && text_id.is_some_and(|id| {
                        groups[i]
                            .as_ref()
                            .is_none_or(|ids| ids.binary_search(&id).is_ok())
                    })
            }) {
                continue;
            }
            // 此处核对的是实际文件名。绝不从候选中减去排除词的索引结果。
            if query.excluded(file.name) {
                continue;
            }
            let Some(id) = text_id else {
                work.push(Job {
                    text_id: None,
                    name_hit: terms.contains(&true),
                    mtime: file.mtime,
                    files: smallvec::smallvec![Name { id: file.id, terms }],
                });
                continue;
            };
            let slot = *by_text.entry(id).or_insert_with(|| {
                work.push(Job {
                    text_id,
                    files: smallvec::SmallVec::new(),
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
        Ok(work)
    }

    /// 跳过索引并独立逐文件核对。即使多个副本共用一段正文，也逐个读取。
    pub fn full_scan_files(&self, query: &Query, files: &[FileRef<'_>]) -> Result<Vec<Hit>> {
        let mut local = None;
        let mut rows = Vec::new();
        for file in files {
            let mut length = 0;
            let body = if !query.name_only()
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
        let mut hits = self.score_files(query, files, rows)?;
        sort_default(&mut hits, files);
        Ok(hits)
    }

    fn read_body(&self, id: i64, local: &mut Option<Reader>) -> Result<String> {
        if let Some(cache) = &self.memory {
            return cache
                .get(id)
                .ok_or_else(|| anyhow::anyhow!("正文尚未就绪"))?
                .body_text();
        }
        ensure!(self.lengths.contains_key(&id), "候选编号不在原文库内");
        // 同一快照只在读库时持锁，解压和正则核对可以并行。
        if let Some(snapshot) = &self.snapshot {
            let encoded = snapshot
                .lock()
                .map_err(|_| anyhow::anyhow!("原文读取中断"))?
                .encoded_body(id)?;
            encoded.decode()
        } else {
            if local.is_none() {
                *local = Some(Reader::open(&self.path)?);
            }
            local.as_ref().unwrap().body(id)
        }
    }

    fn verify_job(
        &self,
        query: &Query,
        job: &Job,
        local: &mut Option<Reader>,
        stop: Option<&AtomicBool>,
    ) -> Result<Option<(u32, Counts)>> {
        let Some(id) = job.text_id else {
            return Ok(Some((0, smallvec::smallvec![0; job.files[0].terms.len()])));
        };
        let body = self.read_body(id, local)?;
        Ok(query
            .counts(&body, stop)
            .map(|counts| (self.lengths[&id], counts)))
    }

    /// 只在可见行请求时读取同一快照的原文。
    pub fn snippet(&self, query: &Query, text_id: i64) -> Result<Snippet> {
        ensure!(!query.name_only(), "仅文件名查询无需正文");
        Ok(query.snippet(&self.read_body(text_id, &mut None)?, false))
    }

    fn verify(
        &self,
        query: &Query,
        jobs: Vec<Job>,
        scoring: Option<rank::Scoring>,
        corpus: Corpus,
    ) -> Result<Vec<Hit>> {
        let batches = jobs
            .into_par_iter()
            .chunks(64)
            .map(|chunk| {
                let mut local = None;
                let mut matches = Vec::new();
                for job in chunk {
                    let Some((length, counts)) = self.verify_job(query, &job, &mut local, None)?
                    else {
                        continue;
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
        let rows = batches.into_iter().flatten().collect();
        Ok(match scoring {
            Some(model) => model.score(rows),
            None => corpus.score(rows),
        })
    }
}

fn sort_default(hits: &mut [Hit], files: &[FileRef<'_>]) {
    let times: HashMap<_, _> = files.iter().map(|f| (f.id, f.mtime)).collect();
    let rank = |h: &Hit| Rank {
        id: h.id,
        name_hit: h.name_hit,
        score: h.score,
        size: 0,
        mtime: times[&h.id],
        ext: "",
    };
    hits.sort_unstable_by(|a, b| SortOrder::default().compare(rank(a), rank(b)));
}

/// 文件名使用库中已规范化的末级名称，保留扩展名，不含所在目录。
#[derive(Clone, Copy)]
pub struct FileRef<'a> {
    pub id: i64,
    pub name: &'a str,
    pub text_id: Option<i64>,
    pub mtime: u64,
}

// 常见查询只有一两个词，多数正文只关联一份文件。将短数组直接存入任务。
type NameTerms = smallvec::SmallVec<[bool; 8]>;
type Counts = smallvec::SmallVec<[usize; 2]>;

struct Name {
    id: i64,
    terms: NameTerms,
}

struct Job {
    text_id: Option<i64>,
    files: smallvec::SmallVec<[Name; 1]>,
    name_hit: bool,
    mtime: u64,
}

#[cfg(test)]
mod length_tests {
    use super::Lengths;
    #[test]
    fn dense_and_sparse_lengths_keep_zero_and_large_ids() {
        for rows in [
            vec![],
            vec![(11, 0), (12, 90)],
            vec![(1, 3), (3, 0), (i64::MAX, 8)],
        ] {
            let values = Lengths::from_sorted(rows.clone());
            assert_eq!(
                values.ids().map(|id| (id, values[&id])).collect::<Vec<_>>(),
                rows
            );
            assert!(!values.contains_key(&2));
            assert!(!values.contains_key(&i64::MIN));
        }
    }
}
