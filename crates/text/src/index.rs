// SPDX-License-Identifier: AGPL-3.0-only
//! 原文和查询片段共用的索引规范化。
use std::collections::HashSet;

/// 改动规范化规则时递增，旧索引需要重建。
pub const NORM_VERSION: u32 = 1;

const SIMPLE_FOLD: &[(char, char)] = include!(concat!(env!("OUT_DIR"), "/simple_fold.rs"));

/// 汉字、假名和 CJK 标点。韩文词间的空白有意义。
pub fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x3001..=0x30ff | 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xf900..=0xfaff | 0x20000..=0x323af)
}

pub fn is_hspace(c: char) -> bool {
    c != '\n' && c.is_whitespace()
}

pub fn halfwidth(c: char) -> char {
    match c {
        '！'..='～' => char::from_u32(c as u32 - 0xfee0).unwrap(),
        _ => c,
    }
}

/// 以等价类内最小的码点为代表。宽度折叠不属于此函数。
pub fn simple_fold(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_uppercase();
    }
    SIMPLE_FOLD
        .binary_search_by_key(&c, |&(source, _)| source)
        .map_or(c, |i| SIMPLE_FOLD[i].1)
}

pub fn fold(c: char) -> char {
    simple_fold(halfwidth(c))
}

fn index_chars(s: &str) -> impl Iterator<Item = char> + '_ {
    let mut gap = false;
    let mut left_allows_space = false;
    s.chars()
        .filter_map(move |c| {
            if is_hspace(c) {
                gap = true;
                return None;
            }
            let c = fold(c);
            let right_allows_space = !is_cjk(c) && c != '\n';
            let space = (gap && left_allows_space && right_allows_space).then_some(' ');
            left_allows_space = right_allows_space;
            gap = false;
            Some((space, c))
        })
        .flat_map(|(space, c)| space.into_iter().chain([c]))
}

pub fn index_text(s: &str) -> Vec<char> {
    index_chars(s).collect()
}

/// 输入为不含 NUL 的规范文本。每篇独立去重，保留首次出现顺序。
pub fn trigrams(s: &str) -> impl Iterator<Item = [char; 3]> + '_ {
    let mut seen = HashSet::new();
    all_trigrams(s).filter(move |gram| seen.insert(*gram))
}

/// 词频档只在次数达到 1、2、3、5、9……时再发出一次相同的片段。
pub fn frequency_trigrams(s: &str) -> impl Iterator<Item = [char; 3]> + '_ {
    let mut counts = std::collections::HashMap::<_, u32>::new();
    all_trigrams(s).filter(move |gram| {
        let count = counts.entry(*gram).or_default();
        let emit = *count == 0 || count.is_power_of_two();
        *count += 1;
        emit
    })
}

fn all_trigrams(s: &str) -> impl Iterator<Item = [char; 3]> + '_ {
    let mut chars = index_chars(s).chain(['\0', '\0']);
    let mut a = chars.next().unwrap();
    let mut b = chars.next().unwrap();
    chars.map(move |c| {
        let gram = [a, b, c];
        (a, b) = (b, c);
        gram
    })
}
