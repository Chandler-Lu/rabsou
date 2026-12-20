// SPDX-License-Identifier: AGPL-3.0-only
//! 在一次检索中按修改时间从新到旧加入正文，比较实际命中段落。
use super::{Engine, Query};
use std::{
    collections::{HashMap, HashSet},
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Default)]
pub struct MatchedPassages {
    seen: HashSet<i64>,
    kept: Vec<Vec<u64>>,
    prefixes: HashMap<u64, Vec<usize>>,
}

impl MatchedPassages {
    pub fn duplicate(
        &mut self,
        engine: &Engine,
        query: &Query,
        text_id: i64,
        stop: &AtomicBool,
    ) -> bool {
        if !self.seen.insert(text_id) {
            return true;
        }
        let Ok(body) = engine.read_body(text_id, &mut None) else {
            return false;
        };
        let Some(grams) = signature(&body, query, stop) else {
            return false;
        };
        self.insert(grams, stop)
    }

    fn insert(&mut self, grams: Vec<u64>, stop: &AtomicBool) -> bool {
        // Dice ≥ 0.85 时，交集至少占各自长度的 17/23。
        // 排序后第一个共有项一定落在两边的前缀内。
        let prefix = &grams[..grams.len() - (17 * grams.len()).div_ceil(23) + 1];
        let mut visited = HashSet::new();
        for &key in prefix {
            if let Some(indices) = self.prefixes.get(&key) {
                for &i in indices {
                    if stop.load(Ordering::Relaxed) {
                        return false;
                    }
                    if visited.insert(i) && similar(&grams, &self.kept[i]) {
                        return true;
                    }
                }
            }
        }
        for &key in prefix {
            let ids = self.prefixes.entry(key).or_default();
            if ids.last() != Some(&self.kept.len()) {
                ids.push(self.kept.len());
            }
        }
        self.kept.push(grams);
        false
    }
}

fn signature(body: &str, query: &Query, stop: &AtomicBool) -> Option<Vec<u64>> {
    let mut chars = Vec::new();
    let mut end = 0;
    for hit in query.preview_ranges(body, stop) {
        if hit.end <= end || hit.is_empty() {
            continue;
        }
        // 同一段内多次命中只纳入一次，保留跨行匹配涉及的每一行。
        let start = body[..hit.start].rfind('\n').map_or(0, |p| p + 1).max(end);
        end = body[hit.end..]
            .find('\n')
            .map_or(body.len(), |p| hit.end + p);
        for c in body[start..end]
            .chars()
            .map(text::fold)
            .filter(|c| c.is_alphanumeric())
        {
            chars.push(c);
            // 很短或超长的命中只按共享的正文编号合并。
            if chars.len() > 4096 {
                return None;
            }
        }
    }
    if chars.len() < 12 {
        return None;
    }
    // 每个 Unicode 码点占 21 位。奇数乘法打散排序，减少公共开头造成的候选。
    let mut grams: Vec<_> = chars
        .windows(2)
        .map(|pair| {
            let key = (u64::from(pair[0]) << 21) | u64::from(pair[1]);
            key.wrapping_mul(0x9e37_79b9_7f4a_7c15)
        })
        .collect();
    grams.sort_unstable();
    Some(grams)
}

fn similar(a: &[u64], b: &[u64]) -> bool {
    let needed = (17 * (a.len() + b.len())).div_ceil(40);
    let (mut i, mut j, mut common) = (0, 0, 0);
    while common + (a.len() - i).min(b.len() - j) >= needed {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                common += 1;
                if common >= needed {
                    return true;
                }
                i += 1;
                j += 1;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compare_only_matched_paragraphs_once_and_keep_distinct_evidence() {
        let stop = AtomicBool::new(false);
        let query = crate::parse("预算", Default::default()).unwrap();
        let make = |s| signature(s, &query, &stop);
        let a = make("甲材料\n预算复核由项目组负责，年度预算执行情况将在月底统一公布。\n其他内容")
            .unwrap();
        let b = make("乙材料\n预算复核由项目组负责 年度预算执行情况将在月末统一公布！").unwrap();
        let c = make("预算复核由项目组负责，年度预算执行情况将在月底统一公布。\n追加预算需要写明明细并提交给相关负责人审批。").unwrap();
        let mut passages = MatchedPassages::default();
        assert!(!passages.insert(a, &stop));
        assert!(passages.insert(b, &stop));
        assert!(!passages.insert(c, &stop));
        assert!(make("预算").is_none());
    }
}
