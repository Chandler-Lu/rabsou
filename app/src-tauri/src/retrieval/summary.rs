// SPDX-License-Identifier: AGPL-3.0-only
//! 已核对的搜索结果直接选段，保留正则、全词、大小写和筛选范围。
use super::*;
use std::cmp::Reverse;

const FILE_LIMIT: usize = 50;
const PASSAGE_LIMIT: usize = 8;
const STALE: &str = "搜索结果已更新，请重新提问";

impl Session {
    pub fn summarize(
        &self,
        dir: &Path,
        query_id: u64,
        settings: &egress::Settings,
        valid: impl Fn() -> bool,
    ) -> egress::Result<(Retrieval, usize)> {
        let active = self.current(query_id)?;
        let query = active.query.get().ok_or(STALE)?;
        let hits = active.hits.get().filter(|v| !v.is_empty()).ok_or(STALE)?;
        let denied: BTreeSet<_> = settings
            .roots
            .iter()
            .filter(|r| r.mode == Some(egress::Mode::Off))
            .map(|r| r.id)
            .collect();
        let mut blocked = 0;
        let mut ranked = Vec::new();
        for hit in hits {
            let file = indexer::find_file(&self.files, hit.id).ok_or(STALE)?;
            let Some(text) = file.text_id else { continue };
            if denied.contains(&file.root) {
                blocked += 1;
                continue;
            }
            ranked.push((hit, file, text));
        }
        // 列表切换按日期或大小排序时，资料选择仍按相关性排序。编号用于稳定同分顺序。
        ranked.sort_unstable_by(|(a, _, _), (b, _, _)| {
            b.score
                .total_cmp(&a.score)
                .then(b.count.cmp(&a.count))
                .then(a.id.cmp(&b.id))
        });
        let db = store::Reader::open(dir).map_err(|_| STALE)?;
        let mut seen = BTreeSet::new();
        let mut candidates = Vec::new();
        for (_, file, text) in ranked {
            if !seen.insert(text) {
                continue;
            }
            if !valid() {
                return Err(STALE);
            }
            let source = db.file_source(file.id).map_err(|_| STALE)?;
            if source.root != file.root || source.text != text {
                return Err(STALE);
            }
            let doc = db.document(text).map_err(|_| STALE)?;
            let chunks = semantic::split(&doc);
            let scores = query.passage_scores(&doc.text, &chunks);
            let name_only = scores.iter().all(|&(_, count)| count == 0);
            let mut best: Vec<(_, Passage)> = Vec::new();
            for (ord, (chunk, (groups, count))) in chunks.into_iter().zip(scores).enumerate() {
                let body = &doc.text[chunk.start as usize..chunk.end as usize];
                // 仅文件名命中时，以首段介绍该文件。
                if count == 0 && !(name_only && ord == 0) {
                    continue;
                }
                let key = (Reverse(groups), Reverse(count), ord);
                let position = best.partition_point(|(k, _)| *k < key);
                if position >= PASSAGE_LIMIT
                    || best
                        .iter()
                        .any(|(_, p)| p.heading == chunk.heading && p.body == body)
                {
                    continue;
                }
                best.insert(
                    position,
                    (
                        key,
                        Passage {
                            source,
                            name: file.name.clone(),
                            start: chunk.start,
                            end: chunk.end,
                            heading: chunk.heading,
                            body: body.to_owned(),
                        },
                    ),
                );
                best.truncate(PASSAGE_LIMIT);
            }
            for (round, (key, passage)) in best.into_iter().enumerate() {
                candidates.push(((round, key.0, key.1, seen.len(), key.2), passage));
            }
            if seen.len() == FILE_LIMIT {
                break;
            }
        }
        // 每份资料先贡献最相关的一段，再轮到第二段。重复模板不占用多个引用编号。
        candidates.sort_unstable_by_key(|(key, _)| *key);
        let mut bodies = BTreeSet::new();
        let passages = candidates
            .into_iter()
            .map(|(_, p)| p)
            .filter(|p| bodies.insert((p.heading.clone(), p.body.clone())))
            .take(PASSAGE_LIMIT)
            .collect();
        self.current(query_id)?;
        Ok((
            Retrieval {
                passages,
                semantic: false,
                warning: None,
            },
            blocked,
        ))
    }
}
