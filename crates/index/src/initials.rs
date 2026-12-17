// SPDX-License-Identifier: AGPL-3.0-only
//! 在已有三字词典中按汉字首字母筛选。只产生候选正文编号，连续性由原文核对。
use super::*;
use pinyin::ToPinyin;
use tantivy::query::{AutomatonWeight, EnableScoring, Weight};
use tantivy_fst::Automaton;

pub fn initial(c: char) -> u8 {
    c.to_pinyin()
        .map_or(0, |p| p.first_letter().as_bytes()[0].to_ascii_uppercase())
}

#[derive(Clone, Debug)]
struct InitialGram {
    field: Field,
    letters: [u8; 3],
}

#[derive(Clone, Copy, Default)]
struct State {
    matched: usize,
    used: usize,
    bytes: [u8; 4],
}

impl Automaton for InitialGram {
    type State = Option<State>;

    fn start(&self) -> Self::State {
        Some(State::default())
    }

    fn is_match(&self, state: &Self::State) -> bool {
        state.is_some_and(|s| s.matched == 3 && s.used == 0)
    }

    fn can_match(&self, state: &Self::State) -> bool {
        state.is_some()
    }

    // 词典沿 UTF-8 字节前进。读完一个汉字就核对，错一个即可跳过整支。
    fn accept(&self, state: &Self::State, byte: u8) -> Self::State {
        let mut next = (*state)?;
        let expected = self.letters.get(next.matched)?;
        next.bytes[next.used] = byte;
        next.used += 1;
        let size = match next.bytes[0] {
            0xe3..=0xef => 3,
            0xf0 => 4,
            _ => return None,
        };
        if next.used == size {
            let c = std::str::from_utf8(&next.bytes[..size])
                .ok()?
                .chars()
                .next()?;
            if initial(c) != *expected {
                return None;
            }
            next.matched += 1;
            next.used = 0;
        }
        Some(next)
    }
}

impl Query for InitialGram {
    fn weight(&self, _: EnableScoring<'_>) -> tantivy::Result<Box<dyn Weight>> {
        Ok(Box::new(AutomatonWeight::<Self>::new(
            self.field,
            self.clone(),
        )))
    }
}

impl Candidates {
    pub fn initial_ids(&self, letters: &[u8]) -> Result<Vec<i64>> {
        ensure!(
            (4..=12).contains(&letters.len()) && letters.iter().all(u8::is_ascii_uppercase),
            "首字母无效"
        );
        // 首尾两个片段足以缩小范围，查询长缩写也只遍历两次词典。
        let queries = [&letters[..3], &letters[letters.len() - 3..]].map(|part| {
            let gram = InitialGram {
                field: self.body,
                letters: [part[0], part[1], part[2]],
            };
            (Occur::Must, Box::new(gram) as Box<dyn Query>)
        });
        self.collect(&BooleanQuery::new(queries.into()))
    }
}
