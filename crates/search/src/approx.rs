// SPDX-License-Identifier: AGPL-3.0-only
//! 按需匹配单个文件名。位图合并多音字产生的可达前缀，返回原名的字节范围。
use pinyin::ToPinyinMulti;
use std::{
    ops::Range,
    sync::atomic::{AtomicBool, Ordering},
};
use text::halfwidth;

#[cfg(test)]
mod legacy;

#[derive(Default)]
pub struct Lattice;

impl Lattice {
    /// 保留原有构造入口。无需遍历文件清单或保存拼音。
    pub fn build<'a>(_names: impl Iterator<Item = &'a str>, stop: &AtomicBool) -> Option<Self> {
        (!stop.load(Ordering::Relaxed)).then_some(Self)
    }

    pub(crate) fn ranges(&self, name: &str, input: &str) -> Vec<Range<usize>> {
        let mut marks = Vec::new();
        if name.len() > u16::MAX as usize
            || input.is_empty()
            || input.len() >= 64
            || !input.is_ascii()
        {
            return marks;
        }
        let mut skip = 0;
        for (start, first) in name.char_indices() {
            if start < skip || (!first.is_alphanumeric() && first.to_pinyin_multi().is_none()) {
                continue;
            }
            let mut states = 1u64;
            for (offset, c) in name[start..].char_indices() {
                let mut next = 0;
                if let Some(readings) = c.to_pinyin_multi() {
                    for reading in readings {
                        let syllable = reading.plain();
                        let mut active = states;
                        while active != 0 {
                            let pos = active.trailing_zeros() as usize;
                            active &= active - 1;
                            let part = &input[pos..];
                            if part.starts_with(syllable) {
                                next |= 1u64 << (pos + syllable.len());
                            }
                            if part.as_bytes().first() == syllable.as_bytes().first() {
                                next |= 1u64 << (pos + 1);
                            }
                        }
                    }
                } else if c.is_alphanumeric() {
                    let letter = halfwidth(c).to_ascii_lowercase();
                    while states != 0 {
                        let pos = states.trailing_zeros() as usize;
                        states &= states - 1;
                        if input[pos..].starts_with(letter) {
                            next |= 1u64 << (pos + 1);
                        }
                    }
                } else {
                    continue;
                }
                if next == 0 {
                    break;
                }
                if next & (1u64 << input.len()) != 0 {
                    skip = start + offset + c.len_utf8();
                    marks.push(start..skip);
                    break;
                }
                states = next;
            }
        }
        marks
    }
}

// 用纯字面量与单字符选择构造分支，复用正则的索引计划与全词核对。
pub(crate) fn typo(word: &str) -> String {
    let mut branches = Vec::new();
    for i in 0..word.len() {
        let (a, b) = word.split_at(i);
        branches.push(format!("{a}.{}", &b[1..]));
        branches.push(format!("{a}{}", &b[1..]));
        branches.push(format!("{a}.{b}"));
        if b.len() >= 2 {
            branches.push(format!("{a}{}{}{}", &b[1..2], &b[..1], &b[2..]));
        }
    }
    branches.push(format!("{word}."));
    branches.join("|")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Dictionary, Engine, Flags, Input, parse_relaxed};
    use std::sync::Arc;

    #[test]
    fn lattice_matches_polyphones_punctuation_and_initials() {
        let names = [
            "重庆-银行报告.PDF",
            "长安·AI 实验室",
            "音乐，乐队",
            "重庆，测试",
        ];
        let grid = Lattice::build(names.into_iter(), &AtomicBool::new(false)).unwrap();
        for (i, q) in [
            (0, "chongqingyinhang"),
            (0, "zhongqing"),
            (0, "cqyh"),
            (0, "chongqyinH"),
            (1, "changanaisyS"),
            (2, "yinyue"),
            (2, "yuedui"),
            (3, "cqcs"),
        ] {
            assert!(
                !grid.ranges(names[i], &q.to_ascii_lowercase()).is_empty(),
                "{q}"
            );
        }
        assert!(grid.ranges(names[0], "chonghang").is_empty());
    }

    #[test]
    fn ten_thousand_names_match_v07_ranges() {
        let pool: Vec<_> = "银行音乐长重庆测量地报单行区搜兔计划书1aＡ9Ｑ。- .·_，🎵"
            .chars()
            .collect();
        let mut state = 987654321u64;
        let mut pick = |n| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as usize % n
        };
        let names: Vec<String> = (0..10_000)
            .map(|_| {
                (0..(pick(25) + 1))
                    .map(|_| pool[pick(pool.len())])
                    .collect()
            })
            .collect();
        let old = legacy::Lattice::build(names.iter().map(String::as_str), &AtomicBool::new(false))
            .unwrap();
        let mut matched = 0;
        for name in &names {
            for needle in [
                "a", "1", "y", "cq", "cqyh", "xing", "yin", "le", "chang", "a9", "jihuashu", "bao",
                "sh", "zhongq", "q", "ce", "tusou",
            ] {
                let actual = Lattice.ranges(name, needle);
                assert_eq!(actual, old.ranges(name, needle));
                matched += usize::from(!actual.is_empty());
            }
        }
        assert!(matched > 10_000);
        assert_eq!(std::mem::size_of::<Lattice>(), 0);
        eprintln!("随机文件名=10000 比较=170000 非空={matched} 范围差异=0");
    }

    #[test]
    fn typo_plans_match_full_verification() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let docs = [
            "battery",
            "battrey",
            "batter",
            "baattery",
            "buttery",
            "xbatteryx",
            "bat\ntery",
            "better",
        ];
        let engine = Engine::build(dir.path(), docs.map(Input::plain))?;
        let parse = |s| {
            parse_relaxed(
                s,
                Flags::default(),
                10,
                &Dictionary::default(),
                Arc::default(),
            )
            .unwrap()
        };
        let q = parse("battery");
        let hits = engine.search(&q)?;
        assert_eq!(hits, engine.full_scan(&q)?);
        assert_eq!(hits.len(), 6);
        assert_eq!(engine.search(&parse("\"battery\""))?.len(), 2);
        assert_eq!(engine.search(&parse("battery -battrey"))?.len(), 5);
        Ok(())
    }
}
