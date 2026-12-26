// SPDX-License-Identifier: AGPL-3.0-only
//! 短词按前缀累加各片段，长词对各片段取最小值。跳过已删除的段内记录。
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use tantivy::{DocSet, TERMINATED, postings::Postings};

impl Candidates {
    /// 仅接受按本索引版本折叠过的字面量。旧版只能给候选，次数按未知处理。
    pub fn bounds(&self, value: &str, stop: &AtomicBool) -> Result<Vec<(i64, u32)>> {
        if self.legacy || value.is_empty() {
            return Ok(self
                .ids(&Plan::Lit(value.to_owned()))?
                .into_iter()
                .map(|id| (id, u32::MAX))
                .collect());
        }
        let chars: Vec<_> = value.chars().collect();
        let grams: BTreeSet<String> = chars.windows(3).map(|w| w.iter().collect()).collect();
        let mut result = Vec::new();
        for segment in self.searcher.segment_readers() {
            let field = segment.inverted_index(self.body)?;
            let ids = segment.fast_fields().i64("id")?;
            let mut counts = vec![0u32; segment.max_doc() as usize];
            let collect = |prefix: &str, target: &mut [u32]| -> Result<()> {
                let mut terms = field.terms().range().ge(prefix.as_bytes()).into_stream()?;
                while terms.advance() && terms.key().starts_with(prefix.as_bytes()) {
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let mut postings = field
                        .read_postings_from_terminfo(terms.value(), IndexRecordOption::WithFreqs)?;
                    while postings.doc() != TERMINATED {
                        let doc = postings.doc();
                        if doc.is_multiple_of(64) && stop.load(Ordering::Relaxed) {
                            return Ok(());
                        }
                        let bucket = postings.term_freq();
                        ensure!((1..=32).contains(&bucket), "三字词频档异常");
                        let slot = &mut target[doc as usize];
                        *slot = slot.saturating_add(1u32 << (bucket - 1));
                        postings.advance();
                    }
                }
                Ok(())
            };
            if grams.is_empty() {
                collect(value, &mut counts)?;
            } else {
                let mut iter = grams.iter();
                collect(iter.next().unwrap(), &mut counts)?;
                let mut other = Vec::new();
                for gram in iter {
                    if stop.load(Ordering::Relaxed) {
                        return Ok(vec![]);
                    }
                    other.resize(counts.len(), 0);
                    other.fill(0);
                    collect(gram, &mut other)?;
                    for (n, &m) in counts.iter_mut().zip(&other) {
                        *n = (*n).min(m);
                    }
                }
            }
            for doc in segment.doc_ids_alive() {
                let n = counts[doc as usize];
                if n > 0 {
                    result.push((
                        ids.first(doc)
                            .ok_or_else(|| anyhow::anyhow!("索引缺少文档编号"))?,
                        n,
                    ));
                }
            }
        }
        result.sort_unstable_by_key(|&(id, _)| id);
        Ok(result)
    }
}
