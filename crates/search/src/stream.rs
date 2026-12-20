// SPDX-License-Identifier: AGPL-3.0-only
//! 工作线程只核对同一份原文一次。由调用线程计时、分批发送，最后统一打分。
use super::{Engine, FileRef, Hit, Query};
use anyhow::Result;
use std::{
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{RecvTimeoutError, sync_channel},
    },
    time::{Duration, Instant},
};

const INTERVAL: Duration = Duration::from_millis(100);
const LIMIT: usize = 50;

pub enum Progress {
    Started { candidates: usize },
    Batch { hits: Vec<Hit>, verified: usize },
}

impl Engine {
    /// 回调返回 false 表示接收端已关闭。取消时不再为部分结果打分。
    pub fn stream_files(
        &self,
        query: &Query,
        files: &[FileRef<'_>],
        cancelled: &AtomicBool,
        mut emit: impl FnMut(Progress) -> bool,
    ) -> Result<Vec<Hit>> {
        if let Some(memory) = &self.memory {
            return memory.stream(query, files, cancelled, emit);
        }
        let jobs = self.jobs(query, files, cancelled)?;
        let candidates = jobs.iter().map(|j| j.files.len()).sum();
        let stopped = || cancelled.load(Ordering::Relaxed);
        if stopped() || !emit(Progress::Started { candidates }) {
            cancelled.store(true, Ordering::Relaxed);
            return Ok(Vec::new());
        }
        if jobs.is_empty() || stopped() {
            return Ok(Vec::new());
        }
        let workers = rayon::current_num_threads().clamp(1, 8).min(jobs.len());
        let queue = Mutex::new(jobs.into_iter());
        let rows = std::thread::scope(|scope| -> Result<_> {
            // 有界队列避免发送端迟缓时核对线程堆积整份结果。
            let (tx, rx) = sync_channel(64);
            for _ in 0..workers {
                let sender = tx.clone();
                let queue = &queue;
                scope.spawn(move || {
                    let mut local = None;
                    while !stopped() {
                        let Some(job) = queue.lock().unwrap().next() else {
                            break;
                        };
                        let result = self.verify_job(query, &job, &mut local, Some(cancelled));
                        if stopped() || sender.send((job.files, result)).is_err() {
                            break;
                        }
                    }
                });
            }
            drop(tx);
            let mut rows = Vec::new();
            let mut verified = 0;
            let mut batch = Vec::with_capacity(LIMIT);
            let mut last = Instant::now();
            let mut flush = |batch: &mut Vec<Hit>, verified| {
                if !stopped()
                    && !emit(Progress::Batch {
                        hits: std::mem::take(batch),
                        verified,
                    })
                {
                    cancelled.store(true, Ordering::Relaxed);
                }
            };
            while !stopped() {
                let wait = INTERVAL.saturating_sub(last.elapsed());
                match rx.recv_timeout(wait) {
                    Ok((files, result)) => {
                        let result = result?;
                        for name in files {
                            if stopped() {
                                break;
                            }
                            verified += 1;
                            if let Some((length, counts)) = &result
                                && query.satisfied(&name.terms, |_, range| {
                                    counts[range].iter().any(|&n| n > 0)
                                })
                            {
                                batch.push(Hit {
                                    id: name.id,
                                    name_hit: name.terms.contains(&true),
                                    count: counts.iter().sum(),
                                    score: 0.0,
                                });
                                rows.push((name, *length, counts.clone()));
                            }
                            if batch.len() == LIMIT || last.elapsed() >= INTERVAL {
                                flush(&mut batch, verified);
                                last = Instant::now();
                            }
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        flush(&mut batch, verified);
                        last = Instant::now();
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
            if !batch.is_empty() {
                flush(&mut batch, verified);
            }
            Ok(rows)
        })?;
        if stopped() {
            return Ok(Vec::new());
        }
        Ok(self.corpus(query, files).score(rows))
    }
}
