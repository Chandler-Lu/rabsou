// SPDX-License-Identifier: AGPL-3.0-only
//! 临时搜索的发布队列只保存内存中的压缩文档。每次检索从头消费，随后等待新文件。
use super::{Corpus, Engine, FileRef, Hit, Name, Progress, Query};
use anyhow::{Result, ensure};
use std::{
    collections::HashMap,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use store::EncodedDocument;
use text::CanonicalText;

#[derive(Default)]
struct Cache {
    docs: HashMap<i64, Arc<EncodedDocument>>,
    ready: Vec<i64>,
    finished: bool,
    bytes: usize,
}

#[derive(Default)]
pub struct Memory {
    data: Mutex<Cache>,
    wake: Condvar,
}

impl Memory {
    pub fn push(&self, id: i64, document: Option<CanonicalText>) -> Result<bool> {
        let size = document.as_ref().map_or(0, |doc| doc.text.len());
        {
            let mut cache = self.data.lock().unwrap();
            if cache.finished || cache.bytes + size > 1 << 30 {
                return Ok(false);
            }
            cache.bytes += size;
        }
        let doc = document.map(EncodedDocument::encode).transpose()?;
        let mut data = self.data.lock().unwrap();
        if let Some(doc) = doc {
            data.docs.insert(id, Arc::new(doc));
        }
        data.ready.push(id);
        self.wake.notify_all();
        Ok(true)
    }

    pub fn finish(&self) {
        self.data.lock().unwrap().finished = true;
        self.wake.notify_all();
    }

    pub(super) fn get(&self, id: i64) -> Option<Arc<EncodedDocument>> {
        self.data.lock().unwrap().docs.get(&id).cloned()
    }

    pub(super) fn stream(
        &self,
        query: &Query,
        files: &[FileRef<'_>],
        stop: &AtomicBool,
        mut send: impl FnMut(Progress) -> bool,
    ) -> Result<Vec<Hit>> {
        let total = files.len();
        if !send(Progress::Started { candidates: total }) {
            stop.store(true, Ordering::Relaxed);
            return Ok(vec![]);
        }
        let mut pending: HashMap<_, _> = files.iter().map(|f| (f.id, f)).collect();
        let mut rows = Vec::new();
        let mut chars = 0;
        let mut next = 0;
        let mut batch = Vec::new();
        let mut last = Instant::now();
        let mut first = true;
        while !pending.is_empty() && !stop.load(Ordering::Relaxed) {
            let id = if query.name_only() {
                next += 1;
                files[next - 1].id
            } else {
                let mut cache = self.data.lock().unwrap();
                if next == cache.ready.len() && !cache.finished {
                    cache = self
                        .wake
                        .wait_timeout(cache, Duration::from_millis(40))
                        .unwrap()
                        .0;
                }
                if let Some(&id) = cache.ready.get(next) {
                    next += 1;
                    id
                } else if cache.finished {
                    *pending.keys().next().unwrap()
                } else {
                    continue;
                }
            };
            let Some(file) = pending.remove(&id) else {
                continue;
            };
            let body = if query.name_only() {
                None
            } else {
                self.get(id).map(|doc| doc.body_text()).transpose()?
            };
            let length = body.as_ref().map_or(0, |s| s.chars().count() as u32);
            chars += u64::from(length);
            if let Some((terms, counts)) = query.scan(file.name, body.as_deref()) {
                batch.push(Hit {
                    id,
                    count: counts.iter().sum(),
                    name_hit: terms.contains(&true),
                    score: 0.0,
                });
                rows.push((Name { id, terms }, length, counts));
            }
            if (first && !batch.is_empty())
                || batch.len() >= 50
                || last.elapsed() >= Duration::from_millis(100)
                || pending.is_empty()
            {
                first &= batch.is_empty();
                if !send(Progress::Batch {
                    hits: std::mem::take(&mut batch),
                    verified: total - pending.len(),
                }) {
                    stop.store(true, Ordering::Relaxed);
                }
                last = Instant::now();
            }
        }
        if stop.load(Ordering::Relaxed) {
            return Ok(vec![]);
        }
        ensure!(pending.is_empty(), "临时搜索中断");
        Ok(Corpus { total, chars }.score(rows))
    }
}

impl Engine {
    pub fn memory(cache: Arc<Memory>) -> Self {
        Self {
            path: Default::default(),
            index: None,
            lengths: Default::default(),
            chars: 0,
            snapshot: None,
            memory: Some(cache),
        }
    }
    pub fn has_document(&self, id: i64) -> bool {
        self.memory.as_ref().is_none_or(|m| m.get(id).is_some())
    }
    pub fn temporary(&self) -> bool {
        self.memory.is_some()
    }
}
