// SPDX-License-Identifier: AGPL-3.0-only
//! 拼音格只保存文件名，每个位置引用共享音节表。按可达前缀合并多音字的分支。
use pinyin::ToPinyinMulti;
use std::{
    collections::HashMap,
    ops::Range,
    sync::atomic::{AtomicBool, Ordering},
};
use text::halfwidth;

#[derive(Default)]
pub struct Lattice {
    syllables: Vec<&'static str>,
    names: HashMap<String, Vec<Node>>,
}
struct Node {
    start: u16,
    end: u16,
    readings: smallvec::SmallVec<[u16; 1]>,
}
impl Lattice {
    pub fn build<'a>(names: impl Iterator<Item = &'a str>, stop: &AtomicBool) -> Option<Self> {
        let mut this = Self::default();
        let mut ids = HashMap::new();
        for name in names {
            if stop.load(Ordering::Relaxed) {
                return None;
            }
            if name.len() > u16::MAX as usize || this.names.contains_key(name) {
                continue;
            }
            let mut nodes = Vec::new();
            for (i, c) in name.char_indices() {
                let mut readings = smallvec::SmallVec::new();
                if let Some(p) = c.to_pinyin_multi() {
                    for syllable in p {
                        let value = syllable.plain();
                        let id = *ids.entry(value).or_insert_with(|| {
                            this.syllables.push(value);
                            (this.syllables.len() - 1) as u16
                        });
                        if !readings.contains(&id) {
                            readings.push(id);
                        }
                    }
                } else if !c.is_alphanumeric() {
                    continue;
                }
                nodes.push(Node {
                    start: i as u16,
                    end: (i + c.len_utf8()) as u16,
                    readings,
                });
            }
            this.names.insert(name.to_owned(), nodes);
        }
        Some(this)
    }

    pub(crate) fn ranges(&self, name: &str, input: &str) -> Vec<Range<usize>> {
        let Some(nodes) = self.names.get(name) else {
            return vec![];
        };
        let mut marks = vec![];
        let mut i = 0;
        while i < nodes.len() {
            let mut states = 1u64;
            let start = nodes[i].start as usize;
            let mut matched = None;
            for node in &nodes[i..] {
                let mut next = 0;
                while states != 0 {
                    let pos = states.trailing_zeros() as usize;
                    states &= states - 1;
                    let part = &input[pos..];
                    if node.readings.is_empty() {
                        let c = halfwidth(name[node.start as usize..].chars().next().unwrap())
                            .to_ascii_lowercase();
                        if part.starts_with(c) {
                            next |= 1u64 << (pos + 1);
                        }
                    }
                    for &id in &node.readings {
                        let syllable = self.syllables[id as usize];
                        if part.starts_with(syllable) {
                            next |= 1u64 << (pos + syllable.len());
                        }
                        if part.as_bytes().first() == syllable.as_bytes().first() {
                            next |= 1u64 << (pos + 1);
                        }
                    }
                }
                if next == 0 {
                    break;
                }
                if next & (1u64 << input.len()) != 0 {
                    matched = Some(node.end as usize);
                    break;
                }
                states = next;
            }
            if let Some(end) = matched {
                marks.push(start..end);
                while i < nodes.len() && (nodes[i].start as usize) < end {
                    i += 1;
                }
            } else {
                i += 1;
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
