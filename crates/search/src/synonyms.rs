// SPDX-License-Identifier: AGPL-3.0-only
//! 每层按自己的开关选择词表，组内直接展开，排除词和正则保留原义。
use std::collections::HashMap;
use text::{Loc, TextBuilder, index_text};

fn key(word: &str) -> Vec<char> {
    let mut builder = TextBuilder::default();
    builder.push(Loc::Whole, word);
    index_text(&builder.finish().text)
}

#[derive(Default)]
pub struct Dictionary(HashMap<Vec<char>, Vec<String>>);

impl Dictionary {
    pub fn new<'a>(groups: impl IntoIterator<Item = &'a [String]>) -> Self {
        let mut table = Self::default();
        for group in groups {
            for word in group {
                let list = table.0.entry(key(word)).or_default();
                for term in group {
                    if !list.contains(term) {
                        list.push(term.clone());
                    }
                }
            }
        }
        table
    }

    pub(crate) fn words<'a>(&'a self, word: &'a str) -> Vec<&'a str> {
        if !self.0.is_empty()
            && let Some(terms) = self.0.get(&key(word))
        {
            let original = key(word);
            let mut words = vec![word];
            words.extend(
                terms
                    .iter()
                    .filter(|term| key(term) != original)
                    .map(String::as_str),
            );
            return words;
        }
        vec![word]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Engine, Flags, Input, parse, parse_expanded};
    #[test]
    fn equivalent_to_explicit_or() -> anyhow::Result<()> {
        let terms = [
            "电解液",
            "electrolyte",
            "电解质溶液",
            "高温",
            "cell",
            "battery",
            "温度",
            "test plan",
        ];
        let docs = [
            "电 解 液 高温",
            "battery 温度",
            "test plan cell",
            "高温 cell",
            "电解质溶液",
            "Electrolyte",
            "温度",
        ];
        let temp = tempfile::tempdir()?;
        let engine = Engine::build(temp.path(), docs.map(Input::plain))?;
        let flags = Flags::default();
        let mut seed = 42u64;
        let mut pick = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed as usize % n
        };
        for _ in 0..300 {
            let mut options = terms;
            for i in 0..options.len() {
                let j = pick(options.len());
                options.swap(i, j);
            }
            let group = options[..2 + pick(3)]
                .iter()
                .map(|w| w.to_string())
                .collect::<Vec<_>>();
            let dictionary = Dictionary::new([group.as_slice()]);
            let query = format!("\"{}\"", group[0]);
            let explicit = format!("\"{}\"", group.join("\" OR \""));
            let actual = parse_expanded(&query, flags, 10, &dictionary).unwrap();
            assert_eq!(
                engine.search(&actual)?,
                engine.search(&parse(&explicit, flags).unwrap())?
            );
            assert_eq!(engine.search(&actual)?, engine.full_scan(&actual)?);
            assert_eq!(
                engine
                    .search(&parse_expanded(&query, flags, 10, &Dictionary::default()).unwrap())?,
                engine.search(&parse(&query, flags).unwrap())?
            );
        }
        let group = ["电解液".to_owned(), "electrolyte".to_owned()];
        let table = Dictionary::new([group.as_slice()]);
        let q = parse_expanded(
            "ＥＬＥＣＴＲＯＬＹＴＥ NEAR 高温 -electrolyte",
            flags,
            10,
            &table,
        )
        .unwrap();
        assert_eq!(engine.search(&q)?.len(), 1);
        let q = parse_expanded(&"电解液 ".repeat(33), flags, 10, &table).unwrap();
        assert!(q.expansion_limit());
        assert_eq!(q.passage_matches("electrolyte"), (0, 0));
        println!("同义词对照=300 不一致=0");
        Ok(())
    }
}
