// SPDX-License-Identifier: AGPL-3.0-only
//! 智能找文件的本地拼音线索。只统计当前筛选范围内确实连续出现的汉字。
use super::*;
use std::collections::BTreeSet;

fn collect_names(input: &str, letters: &[u8], filename: bool, names: &mut BTreeMap<String, u32>) {
    'start: for (i, first) in input.char_indices() {
        if index::initial(first) != letters[0] {
            continue;
        }
        let mut rest = input[i + first.len_utf8()..].chars();
        let mut name = [first; 12];
        for j in 1..letters.len() {
            let Some(c) = rest.find(|c| !text::is_hspace(*c)) else {
                break 'start;
            };
            if index::initial(c) != letters[j] {
                continue 'start;
            }
            name[j] = c;
        }
        let after = rest.as_str();
        let organization = ["股份", "有限", "集团", "公司", "科技", "实业", "材料"]
            .iter()
            .any(|s| after.starts_with(s));
        let separate = !input[..i].ends_with(char::is_alphanumeric)
            && !after.starts_with(char::is_alphanumeric);
        let score =
            1 + 32 * u32::from(filename) + 16 * u32::from(organization) + 4 * u32::from(separate);
        let key = name[..letters.len()].iter().collect::<String>();
        names
            .entry(key)
            .and_modify(|best| *best = (*best).max(score))
            .or_insert(score);
    }
}

impl Engine {
    pub fn initial_names(
        &self,
        term: &str,
        query: &Query,
        files: &[FileRef<'_>],
        valid: impl Fn() -> bool,
    ) -> Result<Vec<String>> {
        if !(4..=12).contains(&term.len())
            || !term.bytes().all(|c| c.is_ascii_alphabetic())
            || files.is_empty()
        {
            return Ok(vec![]);
        }
        let letters = term.to_ascii_uppercase();
        let letters = letters.as_bytes();
        let candidates = if query.name_only() {
            Vec::new()
        } else {
            self.disk_index()?.initial_ids(letters)?
        };
        let mut local = None;
        let mut scores = BTreeMap::<String, u32>::new();
        let mut seen = BTreeSet::new();
        let mut names = BTreeMap::new();
        for (n, file) in files.iter().enumerate() {
            if n % 128 == 0 && !valid() {
                break;
            }
            collect_names(file.name, letters, true, &mut names);
            let matched = file
                .text_id
                .filter(|id| candidates.binary_search(id).is_ok() && !seen.contains(id));
            // 文件名命中时，仍须核对其他关键词和排除词。
            if matched.is_none() && names.is_empty() {
                continue;
            }
            let read = !query.name_only() && (matched.is_some() || query.has_other_terms());
            let body = file
                .text_id
                .filter(|_| read)
                .map(|id| self.read_body(id, &mut local))
                .transpose()?;
            if !query.matches_other_terms(file.name, body.as_deref()) {
                names.clear();
                continue;
            }
            if let (Some(id), Some(body)) = (matched, body) {
                seen.insert(id);
                collect_names(&body, letters, false, &mut names);
            }
            for (key, score) in std::mem::take(&mut names) {
                *scores.entry(key).or_default() += score;
            }
        }
        let mut ranked = scores.into_iter().collect::<Vec<_>>();
        ranked.sort_by_key(|(_, score)| std::cmp::Reverse(*score));
        // 库很大时常有偶然连在一起的四个字。并列的弱匹配不作为名称。
        let threshold = if ranked.len() > 1 { 2 } else { 1 };
        Ok(ranked
            .into_iter()
            .take(3)
            .filter(|(_, score)| *score >= threshold)
            .map(|(name, _)| name)
            .collect())
    }
}
