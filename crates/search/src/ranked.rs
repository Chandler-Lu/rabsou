// SPDX-License-Identifier: AGPL-3.0-only
//! 排序和剪枝共用比较器。一个原文有多个副本时，以其中最靠前的上限排队。
use super::*;
use index::Plan;
use rank::Scoring;
use smallvec::SmallVec;

const FIRST: usize = 500;
const BATCH: usize = 1024;

pub enum RankProgress {
    Started {
        candidates: usize,
    },
    Batch {
        hits: Vec<Hit>,
        verified: usize,
    },
    Ranked {
        hits: Vec<Hit>,
        verified: usize,
        exact_ids: Option<Vec<i64>>,
    },
}

enum Limits {
    Name,
    All,
    Indexed(Vec<(i64, u32)>),
}

impl Limits {
    fn count(&self, id: Option<i64>) -> usize {
        let Some(id) = id else {
            return 0;
        };
        match self {
            Limits::Name => 0,
            Limits::All => u32::MAX as usize,
            Limits::Indexed(list) => list
                .binary_search_by_key(&id, |x| x.0)
                .map_or(0, |i| list[i].1 as usize),
        }
    }
}

impl Engine {
    fn limits(&self, query: &Query, stop: &AtomicBool) -> Result<Vec<Limits>> {
        let index = self.disk_index()?;
        let mut limits = vec![];
        for term in query.term_plans() {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            limits.push(match term {
                None => Limits::Name,
                Some((Plan::All, _)) => Limits::All,
                Some((Plan::Lit(s), true)) => Limits::Indexed(index.bounds(s, stop)?),
                // 邻近匹配会计入两侧的命中，采用保守上限。
                Some((plan, _)) => Limits::Indexed(
                    index
                        .ids(plan)?
                        .into_iter()
                        .map(|id| (id, u32::MAX))
                        .collect(),
                ),
            });
        }
        Ok(limits)
    }

    pub(super) fn body_scoring(&self, query: &Query) -> Result<Option<Scoring>> {
        if query.regex() {
            return Ok(None);
        }
        let index = self.disk_index()?;
        let mut frequencies = vec![];
        for term in query.term_plans() {
            frequencies.push(match term {
                None => 0,
                Some((Plan::All, _)) => self.lengths.len(),
                Some((plan, _)) => index.ids(plan)?.len(),
            });
        }
        Ok(Some(
            Corpus {
                total: self.lengths.len(),
                chars: self.chars,
            }
            .scoring(&frequencies),
        ))
    }

    // 逐份核对也使用同一份索引统计，只让核对结果决定是否命中。
    pub(super) fn file_scoring(
        &self,
        query: &Query,
        files: &[FileRef<'_>],
    ) -> Result<Option<Scoring>> {
        if query.regex() || self.temporary() {
            return Ok(None);
        }
        let index = self.disk_index()?;
        let mut sets = vec![];
        for term in query.term_plans() {
            let ids = match term {
                Some((Plan::All, _)) => None,
                Some((plan, _)) => Some(index.ids(plan)?),
                None => Some(vec![]),
            };
            sets.push(ids);
        }
        let mut frequencies = vec![0; sets.len()];
        for file in files {
            let names = query.name_hits(file.name);
            for (i, ids) in sets.iter().enumerate() {
                if names[i]
                    || file
                        .text_id
                        .is_some_and(|id| ids.as_ref().is_none_or(|v| v.binary_search(&id).is_ok()))
                {
                    frequencies[i] += 1;
                }
            }
        }
        Ok(Some(self.corpus(query, files).scoring(&frequencies)))
    }

    pub(super) fn score_files(
        &self,
        query: &Query,
        files: &[FileRef<'_>],
        rows: Vec<(Name, u32, Counts)>,
    ) -> Result<Vec<Hit>> {
        Ok(match self.file_scoring(query, files)? {
            Some(scoring) => scoring.score(rows),
            None => self.corpus(query, files).score(rows),
        })
    }
}

struct Pending<'a> {
    job: Job,
    best: Rank<'a>,
}

struct Estimate {
    name: Name,
    text_id: Option<i64>,
    counts: Counts,
}

impl Engine {
    /// rank 提供同一快照的修改时间、大小和类型，须与最终展示使用相同字段。
    pub fn ranked_files<'a>(
        &self,
        query: &Query,
        files: &[FileRef<'_>],
        order: SortOrder,
        rank: impl Fn(Hit) -> Rank<'a>,
        stop: &AtomicBool,
        mut emit: impl FnMut(RankProgress) -> bool,
    ) -> Result<Vec<Hit>> {
        let stopped = || stop.load(Ordering::Relaxed);
        let mut send = |event| {
            if stopped() || !emit(event) {
                stop.store(true, Ordering::Relaxed);
                return false;
            }
            true
        };
        if query.regex() || self.temporary() {
            let mut hits = self.stream_files(query, files, stop, |event| {
                send(match event {
                    Progress::Started { candidates } => RankProgress::Started { candidates },
                    Progress::Batch { hits, verified } => RankProgress::Batch { hits, verified },
                })
            })?;
            hits.sort_unstable_by(|a, b| order.compare(rank(*a), rank(*b)));
            return Ok(hits);
        }
        let limits = self.limits(query, stop)?;
        let mut frequencies = vec![0; limits.len()];
        let mut estimates = vec![];
        for file in files {
            if stopped() {
                return Ok(vec![]);
            }
            let terms = query.name_hits(file.name);
            let counts: Counts = limits.iter().map(|l| l.count(file.text_id)).collect();
            for (i, n) in frequencies.iter_mut().enumerate() {
                *n += usize::from(terms[i] || counts[i] > 0);
            }
            if query.satisfied(&terms, |_, range| counts[range].iter().any(|&n| n > 0))
                && !query.excluded(file.name)
            {
                estimates.push(Estimate {
                    name: Name { id: file.id, terms },
                    text_id: if query.name_only() {
                        None
                    } else {
                        file.text_id
                    },
                    counts,
                });
            }
        }
        drop(limits);
        let candidates = estimates.len();
        if !send(RankProgress::Started { candidates }) {
            return Ok(vec![]);
        }
        let model = self.corpus(query, files).scoring(&frequencies);
        let mut work = Vec::<Pending>::with_capacity(candidates);
        let mut by_text = HashMap::with_capacity(candidates.min(self.lengths.len()));
        for Estimate {
            name,
            text_id,
            counts,
        } in estimates
        {
            if stopped() {
                return Ok(vec![]);
            }
            let length = text_id
                .and_then(|id| self.lengths.get(&id))
                .copied()
                .unwrap_or_default();
            let mut hit = model.hit(&name, length, &counts);
            if !order.desc && matches!(order.sort, SortKey::Default | SortKey::Score) {
                hit.score = 0.0;
            }
            let bound = rank(hit);
            let slot = if let Some(id) = text_id {
                *by_text.entry(id).or_insert(work.len())
            } else {
                work.len()
            };
            if slot == work.len() {
                work.push(Pending {
                    best: bound,
                    job: Job {
                        text_id,
                        files: SmallVec::new(),
                        name_hit: false,
                        mtime: 0,
                    },
                });
            }
            let entry = &mut work[slot];
            if order.compare(bound, entry.best).is_lt() {
                entry.best = bound;
            }
            entry.job.files.push(name);
        }
        drop(by_text);
        work.sort_unstable_by(|a, b| order.compare(a.best, b.best));
        let mut hits = Vec::new();
        let mut top: Vec<(Rank, Hit)> = Vec::with_capacity(FIRST + BATCH);
        let mut published = false;
        let mut verified = 0;
        for (batch_no, chunk) in work.chunks(BATCH).enumerate() {
            if stopped() {
                return Ok(vec![]);
            }
            let batches = chunk
                .par_chunks(64)
                .map(|jobs| -> Result<Vec<Hit>> {
                    let mut local = None;
                    let mut found = Vec::new();
                    for pending in jobs {
                        if stopped() {
                            break;
                        }
                        let job = &pending.job;
                        if let Some((length, counts)) =
                            self.verify_job(query, job, &mut local, Some(stop))?
                        {
                            for name in &job.files {
                                if query.satisfied(&name.terms, |_, range| {
                                    counts[range].iter().any(|&n| n > 0)
                                }) {
                                    found.push(model.hit(name, length, &counts));
                                }
                            }
                        }
                    }
                    Ok(found)
                })
                .collect::<Result<Vec<_>>>()?;
            verified += chunk.iter().map(|item| item.job.files.len()).sum::<usize>();
            let before = hits.len();
            hits.extend(batches.into_iter().flatten());
            if stopped() {
                return Ok(vec![]);
            }
            if !published {
                top.extend(hits[before..].iter().map(|&hit| (rank(hit), hit)));
                top.sort_unstable_by(|a, b| order.compare(a.0, b.0));
                top.truncate(FIRST);
            }
            let batch = &hits[before..];
            if batch.is_empty()
                && !send(RankProgress::Batch {
                    hits: vec![],
                    verified,
                })
            {
                return Ok(vec![]);
            }
            for group in batch.chunks(50) {
                if !send(RankProgress::Batch {
                    hits: group.to_vec(),
                    verified,
                }) {
                    return Ok(vec![]);
                }
            }
            if !published
                && work.get((batch_no + 1) * BATCH).is_none_or(|next| {
                    top.len() == FIRST && order.compare(top[FIRST - 1].0, next.best).is_lt()
                })
            {
                if !send(RankProgress::Ranked {
                    hits: top.iter().map(|&(_, hit)| hit).collect(),
                    exact_ids: (query.direct_count() && verified < candidates).then(|| {
                        work.iter()
                            .flat_map(|item| item.job.files.iter().map(|name| name.id))
                            .collect()
                    }),
                    verified,
                }) {
                    return Ok(vec![]);
                }
                published = true;
            }
        }
        if !published
            && !send(RankProgress::Ranked {
                exact_ids: None,
                hits: vec![],
                verified,
            })
        {
            return Ok(vec![]);
        }
        if stopped() {
            return Ok(vec![]);
        }
        hits.sort_unstable_by(|a, b| order.compare(rank(*a), rank(*b)));
        ensure!(
            top.iter().map(|(_, h)| h).eq(hits.iter().take(FIRST)),
            "首屏排序前后不一致"
        );
        Ok(hits)
    }
}
