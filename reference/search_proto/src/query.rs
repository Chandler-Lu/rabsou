// SPDX-License-Identifier: AGPL-3.0-only
//! 查询编译：每个查询项同时产出“圈候选的计划”和“核对原文的正则”。
use crate::norm::*;
use regex::{Regex, RegexBuilder};
use regex_syntax::hir::{Class, Hir, HirKind};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Default)]
pub struct Flags { pub regex: bool, pub case: bool, pub word: bool }

/// 候选计划。`All` 表示无法用索引缩小范围，需要扫描全部原文。
#[derive(Clone, Debug, PartialEq)]
pub enum Plan { All, Lit(String), And(Vec<Plan>), Or(Vec<Plan>) }

pub struct Term { pub plan: Plan, pub re: Regex, pub word: bool }
/// `must` 各组之间是“且”，组内是“或”；`not` 里的任意一项命中即排除。
pub struct Query { pub must: Vec<Vec<Term>>, pub not: Vec<Term> }

const HS: &str = r"[\s--\n]";
const MAX_EXACT: usize = 100;

pub fn parse(input: &str, f: Flags) -> Result<Query, String> {
    if f.regex { return Ok(Query { must: vec![vec![regex_term(input, f)?]], not: vec![] }) }
    let (mut must, mut not): (Vec<Vec<Term>>, Vec<Term>) = (vec![], vec![]);
    let mut join = false;
    for (tok, quoted, neg) in tokens(input) {
        if !quoted && tok == "OR" { join = !must.is_empty(); continue }
        let t = literal_term(&tok, f)?;
        if neg { not.push(t) } else if join { must.last_mut().unwrap().push(t) } else { must.push(vec![t]) }
        join = false;
    }
    if must.is_empty() { return Err("至少需要一个非排除的查询词".into()) }
    Ok(Query { must, not })
}

/// 切词，返回（文本，是否带引号，是否排除）。`-词` 和 `-"词 组"` 都表示排除；单独的 `-` 是普通字符。
fn tokens(s: &str) -> Vec<(String, bool, bool)> {
    let (mut out, mut cur, mut quoted, mut neg) = (vec![], String::new(), false, false);
    let mut push = |cur: &mut String, quoted: bool, neg: bool| {
        let t = cur.trim().to_string(); cur.clear();
        match t.strip_prefix('-') {
            Some(r) if !quoted && !r.is_empty() => out.push((r.to_string(), false, true)),
            _ if !t.is_empty() => out.push((t, quoted, neg)),
            _ => {}
        }
    };
    for c in s.chars() {
        match c {
            '"' | '\u{201C}' | '\u{201D}' => {
                if !quoted && cur == "-" { cur.clear(); neg = true } else { push(&mut cur, quoted, neg); neg = false }
                quoted = !quoted;
            }
            c if c.is_whitespace() && !quoted => push(&mut cur, false, false),
            c => cur.push(c),
        }
    }
    push(&mut cur, quoted, neg);
    out
}

/// 文本模式：忽略全角半角差异；CJK 与相邻字符之间允许有行内空白；英文之间的空白至少一个。
pub fn literal_term(s: &str, f: Flags) -> Result<Term, String> {
    let half: Vec<char> = s.chars().map(|c| match c as u32 { u @ 0xFF01..=0xFF5E => char::from_u32(u - 0xFEE0).unwrap(), _ => c }).collect();
    let (mut pat, mut prev, mut gap) = (String::new(), None::<char>, false);
    for c in half {
        if c.is_whitespace() { gap = true; continue }
        if let Some(p) = prev {
            if is_cjk(p) || is_cjk(c) { pat += HS; pat.push('*') } else if gap { pat += HS; pat.push('+') }
        }
        gap = false;
        if c.is_ascii_graphic() {
            let full = char::from_u32(c as u32 + 0xFEE0).unwrap();
            pat += &format!("(?:{}|{})", regex::escape(&c.to_string()), full);
        } else { pat += &regex::escape(&c.to_string()) }
        prev = Some(c);
    }
    if prev.is_none() { return Err("查询为空".into()) }
    let lit: String = index_text(&s.replace('\n', " ")).into_iter().collect();
    Ok(Term { plan: Plan::Lit(lit), re: build(&pat, f)?, word: f.word })
}

fn build(p: &str, f: Flags) -> Result<Regex, String> {
    RegexBuilder::new(p).case_insensitive(!f.case).multi_line(true).size_limit(10 << 20).build().map_err(|e| e.to_string())
}

pub fn regex_term(p: &str, f: Flags) -> Result<Term, String> {
    let re = build(p, f)?;
    if re.is_match("") { return Err("表达式可以匹配空内容，请写得更具体".into()) }
    let h = regex_syntax::ParserBuilder::new().case_insensitive(!f.case).multi_line(true).build().parse(p).map_err(|e| e.to_string())?;
    Ok(Term { plan: simplify(plan(&h)), re, word: f.word })
}

/// 能枚举出全部可能文本时返回它们（已折叠），否则 None。
fn exact(h: &Hir) -> Option<BTreeSet<String>> {
    let one = |s: String| Some(BTreeSet::from([s]));
    match h.kind() {
        HirKind::Empty | HirKind::Look(_) => one(String::new()),
        HirKind::Literal(l) => one(std::str::from_utf8(&l.0).ok()?.chars().map(fold).collect()),
        HirKind::Class(Class::Unicode(c)) => {
            let n: u32 = c.ranges().iter().map(|r| r.end() as u32 - r.start() as u32 + 1).sum();
            if n > 64 { return None }
            let s: BTreeSet<String> = c.ranges().iter().flat_map(|r| r.start()..=r.end()).map(|c| fold(c).to_string()).collect();
            (s.len() <= 16).then_some(s)
        }
        HirKind::Capture(c) => exact(&c.sub),
        HirKind::Concat(v) => v.iter().try_fold(BTreeSet::from([String::new()]), |a, h| cross(&a, &exact(h)?)),
        HirKind::Alternation(v) => { let mut s = BTreeSet::new(); for h in v { s.extend(exact(h)?) } (s.len() <= MAX_EXACT).then_some(s) }
        HirKind::Repetition(r) if r.max == Some(r.min) && r.min <= 4 => {
            let e = exact(&r.sub)?;
            (0..r.min).try_fold(BTreeSet::from([String::new()]), |a, _| cross(&a, &e))
        }
        _ => None,
    }
}
fn cross(a: &BTreeSet<String>, b: &BTreeSet<String>) -> Option<BTreeSet<String>> {
    (a.len() * b.len() <= MAX_EXACT).then(|| a.iter().flat_map(|x| b.iter().map(move |y| format!("{x}{y}"))).collect())
}
fn flush(run: &mut Option<BTreeSet<String>>, out: &mut Vec<Plan>) {
    if let Some(s) = run.take() {
        // 片段两端的行内空白不可靠：旁边若是 CJK，索引里已经删掉了
        let l: Vec<String> = s.iter().map(|x| index_text(x.trim_matches(is_hspace)).into_iter().collect()).collect();
        out.push(if l.iter().any(String::is_empty) { Plan::All } else { Plan::Or(l.into_iter().map(Plan::Lit).collect()) });
    }
}
fn plan(h: &Hir) -> Plan {
    if let Some(s) = exact(h) { let mut v = vec![]; flush(&mut Some(s), &mut v); return v.pop().unwrap() }
    match h.kind() {
        HirKind::Capture(c) => plan(&c.sub),
        HirKind::Repetition(r) if r.min >= 1 => plan(&r.sub),
        HirKind::Alternation(v) => Plan::Or(v.iter().map(plan).collect()),
        HirKind::Concat(v) => {
            let (mut out, mut run) = (vec![], None);
            for h in v {
                match exact(h) {
                    Some(e) => match run.as_ref().map(|r| cross(r, &e)) {
                        None => run = Some(e),
                        Some(Some(x)) => run = Some(x),
                        Some(None) => { flush(&mut run, &mut out); run = Some(e) }
                    },
                    None => { flush(&mut run, &mut out); out.push(plan(h)) }
                }
            }
            flush(&mut run, &mut out);
            Plan::And(out)
        }
        _ => Plan::All,
    }
}
fn simplify(p: Plan) -> Plan {
    match p {
        Plan::And(v) => { let mut v: Vec<_> = v.into_iter().map(simplify).filter(|p| *p != Plan::All).collect();
            match v.len() { 0 => Plan::All, 1 => v.pop().unwrap(), _ => Plan::And(v) } }
        Plan::Or(v) => { let mut v: Vec<_> = v.into_iter().map(simplify).collect();
            if v.contains(&Plan::All) { Plan::All } else if v.len() == 1 { v.pop().unwrap() } else { Plan::Or(v) } }
        p => p,
    }
}

impl Term {
    /// 返回每处命中的字节区间。全词判定看相邻字符：相邻的是英文、数字、下划线才算“没到边界”，
    /// 相邻的是汉字则算到了边界。不能用 `\b`，它把汉字也当作单词字符，“使用set命令”会搜不到 set。
    pub fn matches(&self, t: &str) -> Vec<(usize, usize)> {
        let (mut out, mut at) = (vec![], 0);
        while let Some(m) = self.re.find_at(t, at) {
            if !self.word || self.on_boundary(t, m.start(), m.end()) {
                out.push((m.start(), m.end()));
                at = if m.end() > m.start() { m.end() } else { next(t, m.end()) };
            } else { at = next(t, m.start()) }
            if at > t.len() { break }
        }
        out
    }
    fn on_boundary(&self, t: &str, s: usize, e: usize) -> bool {
        let w = |c: char| (c.is_alphanumeric() || c == '_') && !is_cjk(c);
        let (a, b) = (t[..s].chars().next_back(), t[e..].chars().next());
        let (f, l) = (t[s..e].chars().next(), t[s..e].chars().next_back());
        !(f.map_or(false, w) && a.map_or(false, w)) && !(l.map_or(false, w) && b.map_or(false, w))
    }
}
fn next(t: &str, i: usize) -> usize { t[i..].chars().next().map_or(t.len() + 1, |c| i + c.len_utf8()) }
