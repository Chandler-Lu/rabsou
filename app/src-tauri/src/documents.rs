// SPDX-License-Identifier: AGPL-3.0-only
//! 任务入口重新验证当前搜索范围。按文件独立融合字段关键词与已有分块向量。
use crate::Session;
use egress::{
    Result,
    api::{Evidence, Reference},
};
use std::{cmp::Reverse, collections::BTreeSet, path::Path};
use store::{Reader, vectors::Source};

const STALE: &str = "资料或设置已更新，请重新提问";
pub struct Document {
    pub id: i64,
    pub name: String,
    pub relative: String,
    pub source: Option<Source>,
    pub chars: usize,
    pub blocks: usize,
}

impl Session {
    pub fn evidence_file(&self, source: Source) -> Option<(&str, &str)> {
        let file = indexer::find_file(&self.files, source.file)?;
        (file.root == source.root && file.text_id == Some(source.text))
            .then_some((&file.name, &file.relative))
    }

    pub fn documents(&self, dir: &Path, query_id: u64, ids: &[i64]) -> Result<Vec<Document>> {
        if !(1..=50).contains(&ids.len()) || ids.iter().collect::<BTreeSet<_>>().len() != ids.len()
        {
            return Err("请选择 1 至 50 份文件");
        }
        let current = self.current(query_id)?;
        let mut hits = BTreeSet::new();
        for hit in current
            .hits
            .get()
            .ok_or(STALE)?
            .iter()
            .chain(current.approximate.get().into_iter().flatten())
        {
            hits.insert(hit.id);
        }
        let db = Reader::open(dir).map_err(|_| STALE)?;
        ids.iter()
            .map(|&id| {
                let file = indexer::find_file(&self.files, id)
                    .filter(|_| hits.contains(&id))
                    .ok_or(STALE)?;
                let source = db
                    .file_source(id)
                    .ok()
                    .filter(|s| s.root == file.root && Some(s.text) == file.text_id);
                let (chars, blocks) = source
                    .and_then(|s| db.document(s.text).ok())
                    .map_or((0, 0), |doc| {
                        (doc.text.chars().count(), semantic::split(&doc).len())
                    });
                Ok(Document {
                    id,
                    name: file.name.clone(),
                    relative: file.relative.clone(),
                    source,
                    chars,
                    blocks,
                })
            })
            .collect()
    }

    pub fn table_sources(
        &self,
        dir: &Path,
        source: Source,
        query: &str,
        embedding: Option<(&str, &[i8])>,
    ) -> Result<Vec<Reference>> {
        let db = Reader::open(dir).map_err(|_| STALE)?;
        source.name(&db).map_err(|_| STALE)?;
        let doc = db.document(source.text).map_err(|_| STALE)?;
        let chunks = semantic::split(&doc);
        let mut order = (0..chunks.len()).collect::<Vec<_>>();
        if order.len() > 6 {
            let mut lexical = vec![];
            let tokens = query
                .split_whitespace()
                .map(|s| format!("\"{}\"", s.replace('"', " ")))
                .collect::<Vec<_>>()
                .join(" ");
            if let Ok(q) = search::parse(&tokens, search::Flags::default()) {
                let scores = q.passage_scores(&doc.text, &chunks);
                order.sort_by_key(|&i| Reverse(scores[i]));
                lexical.extend(
                    order
                        .iter()
                        .filter(|&&i| scores[i].1 > 0)
                        .map(|&i| (source.text, i as u32)),
                );
            }
            let mut scores = vec![];
            if let Some((model, q)) = embedding
                && let Ok(vectors) = self.vectors.lock().unwrap().load(dir, model)
            {
                for v in vectors.iter().filter(|v| {
                    v.text == source.text && v.seq == source.seq && (v.ord as usize) < chunks.len()
                }) {
                    if let Some(score) = semantic::recall::dot(q, &v.data) {
                        scores.push((Reverse(score), v.ord))
                    }
                }
            }
            scores.sort_unstable();
            let dense = scores
                .into_iter()
                .map(|(_, ord)| (source.text, ord))
                .collect::<Vec<_>>();
            let mut best = semantic::recall::fuse(&lexical, &dense)
                .into_iter()
                .map(|(_, i)| i as usize)
                .take(6)
                .collect::<Vec<_>>();
            for i in order {
                if best.len() == 6 {
                    break;
                }
                if !best.contains(&i) {
                    best.push(i)
                }
            }
            order = best;
        }
        order
            .into_iter()
            .enumerate()
            .map(|(i, ord)| {
                let c = &chunks[ord];
                let item = Evidence {
                    source,
                    identity: String::new(),
                    start: c.start,
                    end: c.end,
                    heading: c.heading.clone(),
                };
                let mut r = item.read(&db, &doc)?;
                r.id = (i + 1).to_string();
                if !r.body.starts_with(&c.heading) {
                    r.heading = c.heading.clone();
                }
                Ok(r)
            })
            .collect()
    }
}
