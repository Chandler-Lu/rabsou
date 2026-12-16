// SPDX-License-Identifier: AGPL-3.0-only
//! 索引规范化。规则必须与 `query.rs` 生成的核对正则保持“超集”关系：
//! 只要核对正则能命中原文，规范化后的查询片段就一定出现在规范化后的原文里。
use regex_syntax::hir::{ClassUnicode, ClassUnicodeRange};
use std::{collections::HashMap, sync::OnceLock};

/// 汉字、假名、CJK 标点。不含谚文：韩文用空格分词，空格有意义。
pub fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x3001..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x323AF)
}

/// 除换行以外的空白。换行是段落（或单元格、标题）的硬边界，任何查询都不跨越它。
pub fn is_hspace(c: char) -> bool {
    c.is_whitespace() && c != '\n'
}

/// 与 regex 的 `(?i)` 使用同一份 simple case folding，取等价类里最小的码点作代表。
/// 不能用 `to_lowercase`：例如 `(?i)s` 会命中 'ſ'，而 'ſ'.to_lowercase() 还是 'ſ'。
fn fold_table() -> &'static HashMap<char, char> {
    static T: OnceLock<HashMap<char, char>> = OnceLock::new();
    T.get_or_init(|| {
        let mut m = HashMap::new();
        for cp in (0..=0x1FFFFu32).filter(|c| !(0x3400..0xA000).contains(c)) {
            let Some(c) = char::from_u32(cp) else { continue };
            let mut k = ClassUnicode::new([ClassUnicodeRange::new(c, c)]);
            if k.try_case_fold_simple().is_err() { continue }
            let min = k.ranges()[0].start();
            if min != c { m.insert(c, min); }
        }
        m
    })
}

/// 单字符折叠：全角 ASCII 转半角，再折叠大小写。一对一，不改变字符数。
pub fn fold(c: char) -> char {
    let c = match c as u32 { u @ 0xFF01..=0xFF5E => char::from_u32(u - 0xFEE0).unwrap(), _ => c };
    if c.is_ascii() { return if c.is_ascii_lowercase() { c.to_ascii_uppercase() } else { c }; }
    *fold_table().get(&c).unwrap_or(&c)
}

/// 规范化为索引文本：折叠；行内空白贴着 CJK 或换行时删除，否则并成一个空格。
pub fn index_text(s: &str) -> Vec<char> {
    let mut out: Vec<char> = Vec::with_capacity(s.len());
    let mut gap = false;
    for c in s.chars() {
        if is_hspace(c) { gap = true; continue }
        let f = fold(c);
        if gap {
            if let Some(&p) = out.last() {
                if !is_cjk(p) && !is_cjk(f) && p != '\n' && f != '\n' { out.push(' ') }
            }
            gap = false;
        }
        out.push(f);
    }
    out
}
