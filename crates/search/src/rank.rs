// SPDX-License-Identifier: AGPL-3.0-only
//! 分数只依赖本次检索的文件范围与核对结果。排序不改变分数。
use super::{Hit, Name};
use serde::Deserialize;
use std::cmp::Ordering;

#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SortKey {
    #[default]
    Default,
    Score,
    Size,
    Mtime,
    Type,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(default)]
pub struct SortOrder {
    pub sort: SortKey,
    pub desc: bool,
}

impl Default for SortOrder {
    fn default() -> Self {
        Self {
            sort: SortKey::Default,
            desc: true,
        }
    }
}

/// 排序时只借用文件类型，切换顺序无需读取原文或重新打分。
#[derive(Clone, Copy)]
pub struct Rank<'a> {
    pub id: i64,
    pub name_hit: bool,
    pub score: f64,
    pub size: u64,
    pub mtime: u64,
    pub ext: &'a str,
}

impl SortOrder {
    pub fn compare(self, a: Rank<'_>, b: Rank<'_>) -> Ordering {
        let direction = |o: Ordering| if self.desc { o.reverse() } else { o };
        let score = || a.score.total_cmp(&b.score);
        // 升序只切换主排序字段。默认始终优先文件名，类型组内始终高分在前。
        match self.sort {
            SortKey::Default => b
                .name_hit
                .cmp(&a.name_hit)
                .then_with(|| direction(score()))
                .then_with(|| b.mtime.cmp(&a.mtime)),
            SortKey::Score => direction(score()),
            SortKey::Size => direction(a.size.cmp(&b.size)),
            SortKey::Mtime => direction(a.mtime.cmp(&b.mtime)),
            SortKey::Type => direction(a.ext.cmp(b.ext)).then_with(|| score().reverse()),
        }
        .then_with(|| a.id.cmp(&b.id))
    }
}

pub(super) struct Corpus {
    pub total: usize,
    pub chars: u64,
}

impl Corpus {
    pub fn score(self, rows: Vec<(Name, u32, crate::Counts)>) -> Vec<Hit> {
        let Some((_, _, first)) = rows.first() else {
            return Vec::new();
        };
        let n = self.total as f64;
        // 全部文件都没有正文时，只有文件名加分。避免 0 / 0。
        let average = self.chars.max(1) as f64 / n;
        let weights: Vec<_> = (0..first.len())
            .map(|i| {
                let found = rows
                    .iter()
                    .filter(|(name, _, counts)| counts[i] > 0 || name.terms[i])
                    .count() as f64;
                ((n - found + 0.5) / (found + 0.5)).ln_1p()
            })
            .collect();
        rows.into_iter()
            .map(|(name, length, counts)| {
                let penalty = 1.2 * (0.25 + 0.75 * f64::from(length) / average);
                let score = counts
                    .iter()
                    .zip(&weights)
                    .zip(&name.terms)
                    .map(|((&count, &weight), &in_name)| {
                        let f = count as f64;
                        let body = f * 2.2 / (f + penalty);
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
            .collect()
    }
}
