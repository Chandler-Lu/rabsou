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
