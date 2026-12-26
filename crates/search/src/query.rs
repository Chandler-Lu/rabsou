// SPDX-License-Identifier: AGPL-3.0-only
//! 查询编译：每个查询项同时产出“圈候选的计划”和“核对原文的正则”。
use crate::{Counts, Dictionary, NameTerms};
use index::Plan;
use regex::{Regex, RegexBuilder};
use regex_syntax::hir::{Class, Hir, HirKind};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use text::{fold, halfwidth, index_text, is_cjk, is_hspace};

#[derive(Clone, Copy, Debug, Default)]
pub struct Flags {
    pub regex: bool,
    pub case: bool,
    pub word: bool,
    pub name_only: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Both,
    Name,
}

enum Matcher {
    Pinyin {
        lattice: std::sync::Arc<crate::Lattice>,
        letters: String,
    },
    Re {
        re: Regex,
        word: bool,
    },
    Near {
        left: Regex,
        right: Regex,
        word: bool,
        max: usize,
    },
}

struct Term {
    plan: Plan,
    scope: Scope,
    matcher: Matcher,
}

impl Term {
    fn new(plan: Plan, re: Regex, flags: Flags) -> Self {
        Self {
            plan: if flags.name_only { Plan::All } else { plan },
            scope: if flags.name_only {
                Scope::Name
            } else {
                Scope::Both
            },
            matcher: Matcher::Re {
                re,
                word: flags.word,
            },
        }
    }

    fn body(&self) -> bool {
        self.scope == Scope::Both
    }
}
/// `must` 各组之间是“且”，组内是“或”；`not` 里的任意一项命中即排除。
pub struct Query {
    regex: bool,
    direct: bool,
    must: Vec<Vec<Term>>,
    not: Vec<Term>,
    // 全部词都只查文件名时，跳过正文读取。
    only_names: bool,
    expanded: usize,
    limited: bool,
}

const HS: &str = r"[\s--\n]";
const MAX_EXACT: usize = 100;

pub fn parse(input: &str, f: Flags) -> Result<Query, String> {
    parse_with_distance(input, f, 10)
}

type Token = (String, bool, bool);

fn operator(token: &Token) -> bool {
    !token.1 && (token.0 == "NEAR" || token.0.starts_with("NEAR/"))
}

const BAD_NEAR: &str = "NEAR 两侧各需要一个词或短语";
const NEG_NEAR: &str = "排除词不能用 NEAR";
const DISTANCE: &str = "NEAR 距离须为 1 到 100 的整数";

pub fn parse_with_distance(input: &str, f: Flags, default: usize) -> Result<Query, String> {
    parse_expanded(input, f, default, &Dictionary::default())
}

pub fn parse_expanded(
    input: &str,
    f: Flags,
    default: usize,
    dictionary: &Dictionary,
) -> Result<Query, String> {
    compile(input, f, default, dictionary, None)
}

pub fn parse_relaxed(
    input: &str,
    f: Flags,
    default: usize,
    dictionary: &Dictionary,
    lattice: std::sync::Arc<crate::Lattice>,
) -> Result<Query, String> {
    compile(input, f, default, dictionary, Some(lattice))
}

fn compile(
    input: &str,
    f: Flags,
    default: usize,
    dictionary: &Dictionary,
    lattice: Option<std::sync::Arc<crate::Lattice>>,
) -> Result<Query, String> {
    let mut expanded = 0;
    if f.regex {
        return Ok(Query {
            direct: false,
            regex: true,
            must: vec![vec![regex_term(input, f)?]],
            not: vec![],
            only_names: f.name_only,
            expanded,
            limited: false,
        });
    }
    let (mut must, mut not): (Vec<Vec<Term>>, Vec<Term>) = (vec![], vec![]);
    let mut join = false;
    let source = input;
    let mut input = tokens(input).into_iter().peekable();
    while let Some(token) = input.next() {
        if operator(&token) {
            return Err(if token.2 { NEG_NEAR } else { BAD_NEAR }.into());
        }
        let (tok, quoted, neg) = token;
        if !quoted && !neg && tok == "OR" {
            join = !must.is_empty();
            continue;
        }
        let near = if input.peek().is_some_and(operator) {
            let (op, _, negative) = input.next().unwrap();
            let next = input.next().ok_or(BAD_NEAR)?;
            if neg || negative || next.2 {
                return Err(NEG_NEAR.into());
            }
            if operator(&next) || (!next.1 && next.0 == "OR") {
                return Err(BAD_NEAR.into());
            }
            let max = match op.strip_prefix("NEAR/") {
                None => default,
                Some(n) if n.bytes().all(|c| c.is_ascii_digit()) => {
                    n.parse().map_err(|_| DISTANCE)?
                }
                _ => return Err(DISTANCE.into()),
            };
            if !(1..=100).contains(&max) {
                return Err(DISTANCE.into());
            }
            Some((next.0, max))
        } else {
            None
        };
        if neg {
            not.push(literal_term(&tok, f)?);
        } else {
            let left = dictionary.words(&tok);
            let right = near
                .as_ref()
                .map(|(word, max)| (dictionary.words(word), *max));
            let n = left.len() * right.as_ref().map_or(1, |(words, _)| words.len());
            if n > 1 {
                expanded += n;
            }
            if expanded > 64 {
                let mut plain = parse_with_distance(source, f, default)?;
                plain.limited = true;
                return Ok(plain);
            }
            if !join {
                must.push(vec![]);
            }
            let group = must.last_mut().unwrap();
            if !quoted
                && near.is_none()
                && let Some(lattice) = &lattice
            {
                let word: String = tok.chars().map(halfwidth).collect();
                if (5..=24).contains(&word.len()) && word.bytes().all(|b| b.is_ascii_alphanumeric())
                {
                    group.push(regex_term(
                        &crate::approx::typo(&word),
                        Flags { word: true, ..f },
                    )?);
                }
                if (3..=32).contains(&word.len()) && word.bytes().all(|b| b.is_ascii_alphabetic()) {
                    group.push(Term {
                        scope: Scope::Name,
                        plan: Plan::All,
                        matcher: Matcher::Pinyin {
                            lattice: lattice.clone(),
                            letters: word.to_ascii_lowercase(),
                        },
                    });
                }
            }
            for word in left {
                if let Some((others, max)) = &right {
                    for other in others {
                        let mut t = literal_term(word, f)?;
                        let r = literal_term(other, f)?;
                        let (Matcher::Re { re: left, .. }, Matcher::Re { re: right, .. }) =
                            (t.matcher, r.matcher)
                        else {
                            unreachable!()
                        };
                        t.matcher = Matcher::Near {
                            left,
                            right,
                            max: *max,
                            word: f.word,
                        };
                        t.plan = simplify(Plan::And(vec![t.plan, r.plan]));
                        group.push(t);
                    }
                } else {
                    group.push(literal_term(word, f)?);
                }
            }
        }
        join = false;
    }
    if must.is_empty() {
        return Err("至少需要一个非排除的查询词".into());
    }
    // 短字面量的前缀词典完整覆盖核对语义。复杂展开、空白和边界查询走逐份统计。
    let direct = !f.case
        && !f.word
        && !f.name_only
        && lattice.is_none()
        && not.is_empty()
        && must.len() == 1
        && must[0].len() == 1
        && matches!(&must[0][0].matcher, Matcher::Re { .. })
        && matches!(&must[0][0].plan,Plan::Lit(s) if (1..=3).contains(&s.chars().count()) &&
            s.chars().all(|c|c.is_ascii_alphanumeric() || ('一'..='龥').contains(&c)));
    Ok(Query {
        direct,
        regex: false,
        must,
        not,
        only_names: f.name_only,
        expanded,
        limited: false,
    })
}

/// 切词，返回（文本，是否带引号，是否排除）。`-词` 和 `-"词 组"` 都表示排除；单独的 `-` 是普通字符。
fn tokens(s: &str) -> Vec<(String, bool, bool)> {
    let (mut out, mut cur, mut quoted, mut neg) = (vec![], String::new(), false, false);
    let mut push = |cur: &mut String, quoted: bool, neg: bool| {
        let t = cur.trim().to_string();
        cur.clear();
        match t.strip_prefix('-') {
            Some(r) if !quoted && !r.is_empty() => out.push((r.to_string(), false, true)),
            _ if !t.is_empty() => out.push((t, quoted, neg)),
            _ => {}
        }
    };
    for c in s.chars() {
        match c {
            '"' | '\u{201C}' | '\u{201D}' => {
                if !quoted && cur == "-" {
                    cur.clear();
                    neg = true
                } else {
                    push(&mut cur, quoted, neg);
                    neg = false
                }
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
fn literal_term(s: &str, f: Flags) -> Result<Term, String> {
    let mut builder = text::TextBuilder::default();
    builder.push(text::Loc::Whole, &s.replace('\n', " "));
    let s = builder.finish().text;
    // 带通配符的词匹配整个文件名（含扩展名），普通词仍查子串。
    let wildcard = f.name_only && s.contains(['*', '?']);
    let (mut pat, mut prev, mut gap) = (String::new(), None::<char>, false);
    if wildcard {
        pat.push_str(r"\A");
    }
    for raw in s.chars() {
        let c = if f.case { halfwidth(raw) } else { fold(raw) };
        if c.is_whitespace() {
            gap = true;
            continue;
        }
        if let Some(p) = prev {
            if is_cjk(p) || is_cjk(c) {
                pat += HS;
                pat.push('*')
            } else if gap {
                pat += HS;
                pat.push('+')
            }
        }
        gap = false;
        if wildcard && raw == '*' {
            pat.push_str(".*");
        } else if wildcard && raw == '?' {
            pat.push('.');
        } else if c.is_ascii_graphic() {
            let full = char::from_u32(c as u32 + 0xFEE0).unwrap();
            pat += &format!("(?:{}|{})", regex::escape(&c.to_string()), full);
        } else {
            pat += &regex::escape(&c.to_string())
        }
        prev = Some(c);
    }
    if prev.is_none() {
        return Err("查询为空".into());
    }
    if wildcard {
        pat.push_str(r"\z");
    }
    Ok(Term::new(
        Plan::Lit(index_text(&s).into_iter().collect()),
        build(&pat, f)?,
        f,
    ))
}

fn build(p: &str, f: Flags) -> Result<Regex, String> {
    RegexBuilder::new(p)
        .case_insensitive(!f.case)
        .multi_line(true)
        .size_limit(10 << 20)
        .build()
        .map_err(|e| e.to_string())
}

fn regex_term(p: &str, f: Flags) -> Result<Term, String> {
    let re = build(p, f)?;
    let h = regex_syntax::ParserBuilder::new()
        .case_insensitive(!f.case)
        .multi_line(true)
        .build()
        .parse(p)
        .map_err(|e| e.to_string())?;
    if h.properties().minimum_len() == Some(0) {
        return Err("表达式可以匹配空内容，请写得更具体".into());
    }
    let candidate = if f.name_only {
        Plan::All
    } else {
        simplify(plan(&h))
    };
    Ok(Term::new(candidate, re, f))
}

/// 能枚举出全部可能文本时返回它们（已折叠），否则 None。
fn exact(h: &Hir) -> Option<BTreeSet<String>> {
    let one = |s: String| Some(BTreeSet::from([s]));
    match h.kind() {
        HirKind::Empty | HirKind::Look(_) => one(String::new()),
        HirKind::Literal(l) => one(std::str::from_utf8(&l.0).ok()?.chars().map(fold).collect()),
        HirKind::Class(Class::Unicode(c)) => {
            let n: u32 = c
                .ranges()
                .iter()
                .map(|r| r.end() as u32 - r.start() as u32 + 1)
                .sum();
            if n > 64 {
                return None;
            }
            let s: BTreeSet<String> = c
                .ranges()
                .iter()
                .flat_map(|r| r.start()..=r.end())
                .map(|c| fold(c).to_string())
                .collect();
            (s.len() <= 16).then_some(s)
        }
        HirKind::Capture(c) => exact(&c.sub),
        HirKind::Concat(v) => v.iter().try_fold(BTreeSet::from([String::new()]), |a, h| {
            cross(&a, &exact(h)?)
        }),
        HirKind::Alternation(v) => {
            let mut s = BTreeSet::new();
            for h in v {
                s.extend(exact(h)?)
            }
            (s.len() <= MAX_EXACT).then_some(s)
        }
        HirKind::Repetition(r) if r.max == Some(r.min) && r.min <= 4 => {
            let e = exact(&r.sub)?;
            (0..r.min).try_fold(BTreeSet::from([String::new()]), |a, _| cross(&a, &e))
        }
        _ => None,
    }
}
fn cross(a: &BTreeSet<String>, b: &BTreeSet<String>) -> Option<BTreeSet<String>> {
    (a.len() * b.len() <= MAX_EXACT).then(|| {
        a.iter()
            .flat_map(|x| b.iter().map(move |y| format!("{x}{y}")))
            .collect()
    })
}
fn flush(run: &mut Option<BTreeSet<String>>, out: &mut Vec<Plan>) {
    if let Some(s) = run.take() {
        // 片段两端的行内空白不可靠：旁边若是 CJK，索引里已经删掉了
        let l: Vec<String> = s
            .iter()
            .map(|x| index_text(x.trim_matches(is_hspace)).into_iter().collect())
            .collect();
        out.push(if l.is_empty() || l.iter().any(String::is_empty) {
            Plan::All
        } else {
            Plan::Or(l.into_iter().map(Plan::Lit).collect())
        });
    }
}
fn plan(h: &Hir) -> Plan {
    if let Some(s) = exact(h) {
        let mut v = vec![];
        flush(&mut Some(s), &mut v);
        return v.pop().unwrap();
    }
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
                        Some(None) => {
                            flush(&mut run, &mut out);
                            run = Some(e)
                        }
                    },
                    None => {
                        flush(&mut run, &mut out);
                        out.push(plan(h))
                    }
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
        Plan::And(v) => {
            let mut v: Vec<_> = v
                .into_iter()
                .map(simplify)
                .filter(|p| *p != Plan::All)
                .collect();
            match v.len() {
                0 => Plan::All,
                1 => v.pop().unwrap(),
                _ => Plan::And(v),
            }
        }
        Plan::Or(v) => {
            let mut v: Vec<_> = v.into_iter().map(simplify).collect();
            if v.contains(&Plan::All) {
                Plan::All
            } else if v.len() == 1 {
                v.pop().unwrap()
            } else {
                Plan::Or(v)
            }
        }
        p => p,
    }
}

impl Matcher {
    /// 统计通过边界核对的命中次数。全词判定看相邻字符：相邻的是英文、数字、下划线才算“没到边界”，
    /// 相邻的是汉字则算到了边界。不能用 `\b`，它把汉字也当作单词字符，“使用set命令”会搜不到 set。
    fn matches(&self, t: &str) -> bool {
        if let Self::Re { re, word: false } = self {
            return re.is_match(t);
        }
        self.ranges(t).next().is_some()
    }

    fn count(&self, t: &str) -> usize {
        if let Self::Re { re, word: false } = self {
            return re.find_iter(t).count();
        }
        self.count_until(t, None)
    }

    fn ranges<'a>(&'a self, t: &'a str) -> impl Iterator<Item = std::ops::Range<usize>> + 'a {
        self.matches_until(t, None)
    }

    fn matches_until<'a>(
        &'a self,
        t: &'a str,
        stop: Option<&'a AtomicBool>,
    ) -> impl Iterator<Item = std::ops::Range<usize>> + 'a {
        self.iter(t, stop, true)
    }
    fn count_until(&self, t: &str, stop: Option<&AtomicBool>) -> usize {
        self.iter(t, stop, false).count()
    }

    fn iter<'a>(
        &'a self,
        t: &'a str,
        stop: Option<&'a AtomicBool>,
        highlight: bool,
    ) -> impl Iterator<Item = std::ops::Range<usize>> + 'a {
        let (re, near) = match self {
            Self::Pinyin { lattice, letters } => (None, Some(lattice.ranges(t, letters))),
            Self::Re { re, word } => (Some(Self::regular(re, *word, t, stop)), None),
            Self::Near {
                left,
                right,
                max,
                word,
            } => (
                None,
                Some(crate::near::find(
                    t,
                    Self::regular(left, *word, t, stop),
                    Self::regular(right, *word, t, stop),
                    *max,
                    highlight,
                    stop,
                )),
            ),
        };
        re.into_iter().flatten().chain(near.into_iter().flatten())
    }

    fn regular<'a>(
        re: &'a Regex,
        word: bool,
        t: &'a str,
        stop: Option<&'a AtomicBool>,
    ) -> impl Iterator<Item = std::ops::Range<usize>> + 'a {
        let mut at = 0;
        std::iter::from_fn(move || {
            while at < t.len() && !stop.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                let m = re.find_at(t, at)?;
                if !word || Self::on_boundary(t, m.start(), m.end()) {
                    // 编译时已经拒绝所有可匹配空串的表达式。
                    at = m.end();
                    return Some(m.range());
                }
                at = next(t, m.start());
            }
            None
        })
    }
    fn on_boundary(t: &str, s: usize, e: usize) -> bool {
        let w = |c: char| halfwidth(c).is_ascii_alphanumeric() || halfwidth(c) == '_';
        let (a, b) = (t[..s].chars().next_back(), t[e..].chars().next());
        let (f, l) = (t[s..e].chars().next(), t[s..e].chars().next_back());
        !(f.is_some_and(w) && a.is_some_and(w) || l.is_some_and(w) && b.is_some_and(w))
    }
}
fn next(t: &str, i: usize) -> usize {
    t[i..]
        .chars()
        .next()
        .map_or(t.len() + 1, |c| i + c.len_utf8())
}

#[derive(Debug, Default, PartialEq)]
pub struct Snippet {
    pub text: String,
    /// 相对摘要的 UTF-16 码元，左闭右开。
    pub marks: Vec<(usize, usize)>,
}

impl Query {
    /// 保留组的顺序与每个词独立编译的选项，统一核对和计分。
    pub fn and(mut self, other: Self) -> Self {
        self.direct = false;
        self.regex |= other.regex;
        self.expanded += other.expanded;
        self.limited |= other.limited || self.expanded > 64;
        self.only_names &= other.only_names;
        self.must.extend(other.must);
        self.not.extend(other.not);
        self
    }

    pub(crate) fn group_searches_body(&self, i: usize) -> bool {
        self.must[i].iter().any(Term::body)
    }

    pub fn expansion_limit(&self) -> bool {
        self.limited
    }

    pub fn pinyin_match(&self, name: &str) -> bool {
        self.must
            .iter()
            .flatten()
            .any(|t| matches!(t.matcher, Matcher::Pinyin { .. }) && t.matcher.count(name) > 0)
    }
    pub fn name_only(&self) -> bool {
        self.only_names
    }

    pub(crate) fn has_other_terms(&self) -> bool {
        self.must.len() > 1 || !self.not.is_empty()
    }

    pub(crate) fn matches_other_terms(&self, name: &str, body: Option<&str>) -> bool {
        let matches = |term: &Term| {
            term.matcher.matches(name)
                || term.body() && body.is_some_and(|text| term.matcher.matches(text))
        };
        !self.not.iter().any(matches)
            && self
                .must
                .iter()
                .skip(1)
                .all(|group| group.iter().any(matches))
    }

    // 每个词的命中已按位置排列。用小顶堆合并，保留重叠和相邻命中各自的序号。
    pub(crate) fn preview_ranges<'a>(
        &'a self,
        body: &'a str,
        stop: &'a AtomicBool,
    ) -> impl Iterator<Item = std::ops::Range<usize>> + 'a {
        use std::{cmp::Reverse, collections::BinaryHeap};
        let mut streams: Vec<_> = self
            .must
            .iter()
            .flatten()
            .filter(|term| term.body())
            .map(|term| term.matcher.matches_until(body, Some(stop)))
            .collect();
        let mut heap: BinaryHeap<_> = streams
            .iter_mut()
            .enumerate()
            .filter_map(|(i, stream)| stream.next().map(|r| Reverse((r.start, r.end, i))))
            .collect();
        std::iter::from_fn(move || {
            let Reverse((a, b, i)) = heap.pop()?;
            if let Some(range) = streams[i].next() {
                heap.push(Reverse((range.start, range.end, i)));
            }
            Some(a..b)
        })
    }

    pub fn name_snippet(&self, name: &str) -> Snippet {
        self.snippet(name, true)
    }

    pub(super) fn snippet(&self, source: &str, name: bool) -> Snippet {
        let terms = || {
            self.must
                .iter()
                .flatten()
                .filter(|term| name || term.body())
        };
        let Some(first) = terms()
            .filter_map(|t| t.matcher.ranges(source).next())
            .map(|r| r.start)
            .min()
        else {
            return Snippet::default();
        };
        // 先在完整原文核对，再裁剪，保留全词边界、锚点和跨段正则的语义。
        let (start, end) = if name {
            (0, source.len())
        } else {
            let start = source[..first]
                .char_indices()
                .rev()
                .nth(15)
                .map_or(0, |(at, _)| at);
            let end = source[start..]
                .char_indices()
                .nth(96)
                .map_or(source.len(), |(at, _)| start + at);
            (start, end)
        };
        let mut text = String::new();
        if start > 0 {
            text.push('…');
        }

        text.extend(
            source[start..end]
                .chars()
                .map(|c| if c.is_whitespace() { ' ' } else { c }),
        );
        if end < source.len() {
            text.push('…');
        }
        let mut ranges: Vec<_> = terms()
            .flat_map(|t| t.matcher.ranges(source).take_while(|r| r.start < end))
            .map(|r| (r.start, r.end.min(end)))
            .collect();
        ranges.sort_unstable();
        let offset = |at| usize::from(start > 0) + source[start..at].encode_utf16().count();
        let mut marks: Vec<(usize, usize)> = Vec::new();
        for (a, b) in ranges {
            let (a, b) = (offset(a), offset(b));
            if let Some(last) = marks.last_mut()
                && last.1 >= a
            {
                last.1 = last.1.max(b);
            } else {
                marks.push((a, b));
            }
        }
        Snippet { text, marks }
    }

    pub(crate) fn direct_count(&self) -> bool {
        self.direct
    }

    pub(crate) fn regex(&self) -> bool {
        self.regex
    }

    pub(crate) fn term_plans(&self) -> impl Iterator<Item = Option<(&Plan, bool)>> {
        self.must.iter().flatten().map(|t| {
            t.body()
                .then_some((&t.plan, matches!(t.matcher, Matcher::Re { .. })))
        })
    }

    pub(crate) fn groups(&self) -> impl Iterator<Item = Plan> + '_ {
        self.must.iter().map(|group| {
            if group.iter().any(Term::body) {
                simplify(Plan::Or(
                    group
                        .iter()
                        .filter(|t| t.body())
                        .map(|t| t.plan.clone())
                        .collect(),
                ))
            } else {
                Plan::All
            }
        })
    }

    pub(crate) fn candidates(&self) -> Plan {
        simplify(Plan::And(self.groups().collect()))
    }

    /// 在已通过整份文件核对的结果内，按块统计命中的关键词组和次数。
    pub fn passage_matches(&self, field: &str) -> (usize, usize) {
        self.must
            .iter()
            .map(|group| {
                group
                    .iter()
                    .filter(|t| t.body())
                    .map(|t| t.matcher.count(field))
                    .sum::<usize>()
            })
            .fold((0, 0), |(groups, total), n| {
                (groups + usize::from(n != 0), total + n)
            })
    }

    /// 已命中文件按原文位置给有序分块计分。全文核对保留正则锚点和全词边界，
    /// 同一命中在重叠区只计一次，跨越多块的长匹配则保留首尾两段。
    pub fn passage_scores(
        &self,
        text: &str,
        chunks: &[store::vectors::Chunk],
    ) -> Vec<(usize, usize)> {
        let mut scores = vec![(0, 0); chunks.len()];
        if self.only_names {
            return scores;
        }
        let mut seen = vec![None; chunks.len()];
        for (group, terms) in self.must.iter().enumerate() {
            for term in terms.iter().filter(|term| term.body()) {
                let mut index = 0;
                for hit in term.matcher.iter(text, None, false) {
                    while index < chunks.len() && chunks[index].end as usize <= hit.start {
                        index += 1;
                    }
                    if index == chunks.len() {
                        break;
                    }
                    if chunks[index].start as usize >= hit.end {
                        continue;
                    }
                    let mut mark = |i: usize| {
                        if seen[i] != Some(group) {
                            seen[i] = Some(group);
                            scores[i].0 += 1;
                        }
                        scores[i].1 += 1;
                    };
                    if hit.end <= chunks[index].end as usize {
                        mark(index);
                    } else {
                        let end = chunks.partition_point(|c| (c.start as usize) < hit.end) - 1;
                        if (chunks[end].start as usize) > hit.start && end != index {
                            mark(index);
                        }
                        mark(end);
                    }
                }
            }
        }
        scores
    }

    pub fn has_exclusions(&self) -> bool {
        !self.not.is_empty()
    }

    pub fn excluded(&self, field: &str) -> bool {
        self.not.iter().any(|term| term.matcher.matches(field))
    }

    pub fn excluded_body(&self, body: &str) -> bool {
        self.not
            .iter()
            .any(|term| term.body() && term.matcher.matches(body))
    }

    pub(crate) fn name_hits(&self, name: &str) -> NameTerms {
        self.must
            .iter()
            .flatten()
            .map(|term| !name.is_empty() && term.matcher.matches(name))
            .collect()
    }

    pub(crate) fn counts(&self, body: &str, stop: Option<&AtomicBool>) -> Option<Counts> {
        // 单篇正文可能有大量命中，全词边界不合格时也要及时响应取消。
        let Some(flag) = stop else {
            return (!self.excluded_body(body)).then(|| {
                self.must
                    .iter()
                    .flatten()
                    .map(|term| {
                        if term.body() {
                            term.matcher.count(body)
                        } else {
                            0
                        }
                    })
                    .collect()
            });
        };
        if self
            .not
            .iter()
            .any(|term| term.body() && term.matcher.matches_until(body, stop).next().is_some())
        {
            return None;
        }
        let counts = self
            .must
            .iter()
            .flatten()
            .map(|term| {
                if term.body() {
                    term.matcher.count_until(body, stop)
                } else {
                    0
                }
            })
            .collect();
        (!flag.load(Ordering::Relaxed)).then_some(counts)
    }

    /// 自测独立按组遍历两个字段，不走候选筛选、跨文件复用或扁平位置计算。
    pub fn matches_file(&self, name: &str, body: Option<&str>) -> bool {
        self.scan(name, body).is_some()
    }

    pub(crate) fn scan(&self, name: &str, body: Option<&str>) -> Option<(NameTerms, Counts)> {
        if self.not.iter().any(|t| {
            t.matcher.count(name) > 0 || t.body() && body.is_some_and(|s| t.matcher.count(s) > 0)
        }) {
            return None;
        }
        let mut names = NameTerms::new();
        let mut counts = Counts::new();
        for group in &self.must {
            let mut matched = false;
            for term in group {
                let in_name = !name.is_empty() && term.matcher.count(name) > 0;
                let n = body
                    .filter(|_| term.body())
                    .map_or(0, |s| term.matcher.count(s));
                names.push(in_name);
                counts.push(n);
                matched |= in_name || n > 0;
            }
            if !matched {
                return None;
            }
        }
        Some((names, counts))
    }

    /// 每一组都要有来源。索引阶段只判断可能性，最终判定使用两处实际命中。
    pub(crate) fn satisfied(
        &self,
        name: &[bool],
        mut body: impl FnMut(usize, std::ops::Range<usize>) -> bool,
    ) -> bool {
        let mut start = 0;
        self.must.iter().enumerate().all(|(i, group)| {
            let range = start..start + group.len();
            start = range.end;
            name[range.clone()].contains(&true) || body(i, range)
        })
    }
}

#[derive(serde::Serialize)]
pub struct TermShape {
    class: &'static str,
    chars: usize,
}

pub fn shape(input: &str, regex: bool) -> (usize, Vec<TermShape>) {
    let items = if regex {
        vec![(input.to_owned(), true, false)]
    } else {
        tokens(input)
    };
    let mut terms = Vec::new();
    let mut join = false;
    let mut groups = 0;
    for token in items {
        if operator(&token) || (!token.1 && !token.2 && token.0 == "OR") {
            join = true;
            continue;
        }
        if !join && !token.2 {
            groups += 1;
        }
        join = false;
        let word = token.0;
        let class = if regex {
            "regex"
        } else if word.chars().all(is_cjk) {
            "cjk"
        } else if word.chars().all(|c| c.is_ascii_digit()) {
            "number"
        } else if word.chars().all(|c| c.is_ascii_alphabetic()) {
            "latin"
        } else {
            "mixed"
        };
        terms.push(TermShape {
            class,
            chars: word.chars().count(),
        });
    }
    (groups, terms)
}

pub fn without_exclusions(input: &str) -> String {
    tokens(input)
        .into_iter()
        .filter(|(_, _, neg)| !*neg)
        .map(|(w, q, _)| if q { format!("\"{w}\"") } else { w })
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn cross_line_pattern(input: &str) -> Option<String> {
    let mut words = tokens(input);
    if words.len() != 1 {
        return None;
    }
    let (word, _, neg) = words.pop()?;
    if neg {
        return None;
    }
    Some(
        word.chars()
            .filter(|c| !c.is_whitespace())
            .map(|c| regex::escape(&c.to_string()))
            .collect::<Vec<_>>()
            .join(r"\s*"),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    fn n(text: &str, q: &str, case: bool, word: bool, regex: bool) -> usize {
        parse(
            q,
            Flags {
                regex,
                case,
                word,
                ..Default::default()
            },
        )
        .unwrap()
        .must[0][0]
            .matcher
            .count(text)
    }
    #[test]
    fn name_terms_never_count_or_highlight_in_body() {
        let query = parse(
            "标题 -草稿",
            Flags {
                name_only: true,
                ..Default::default()
            },
        )
        .unwrap()
        .and(parse("正文", Flags::default()).unwrap());
        let body = "草稿标题😀正文";
        assert_eq!(query.snippet(body, false).marks, [(6, 8)]);
        assert_eq!(query.name_snippet("标题").marks, [(0, 2)]);
        assert_eq!(query.passage_matches(body), (1, 1));
        let stop = AtomicBool::new(false);
        assert_eq!(
            query.preview_ranges(body, &stop).collect::<Vec<_>>(),
            std::iter::once(16..22).collect::<Vec<_>>()
        );
        for flag in [None, Some(&stop)] {
            assert_eq!(query.counts(body, flag).unwrap().as_slice(), [0, 1]);
        }
        assert!(query.scan("无", Some(body)).is_none());
        assert!(query.scan("标题", Some(body)).is_some());
        assert!(query.scan("标题草稿", Some(body)).is_none());
    }

    #[test]
    fn semantics() {
        assert_eq!(
            n(
                "使用set命令，reset 不算，set_x 也不算",
                "set",
                false,
                true,
                false
            ),
            1
        );
        assert_eq!(
            n(
                "使用 Kubernetes 部署",
                "使用kubernetes",
                false,
                false,
                false
            ),
            1
        );
        assert_eq!(
            n(
                "使用Kubernetes部署",
                "\"使用 Kubernetes\"",
                false,
                false,
                false
            ),
            1
        );
        assert_eq!(n("第３章（草案）", "第3章(草案)", false, false, false), 1);
        assert_eq!(n("智慧水\n务平台", "水务", false, false, false), 0); // 换行是硬边界
        assert_eq!(n("智慧水 务平台", "水务", false, false, false), 1);
        assert_eq!(n("foo  bar foobar", "\"foo bar\"", false, false, false), 1);
        assert_eq!(n("NodePort nodeport", "NodePort", true, false, false), 1);
        assert_eq!(n("xa a a", "\"a a\"", false, true, false), 1);
        assert_eq!(n("2026年12月16日", r"\d{4}年\d+月", false, false, true), 1);
    }
    #[test]
    fn grammar() {
        let shape = |s: &str| {
            let q = parse(s, Flags::default()).unwrap();
            (q.must.iter().map(Vec::len).collect::<Vec<_>>(), q.not.len())
        };
        assert_eq!(shape("甲 乙 OR 丙"), (vec![1, 2], 0));
        assert_eq!(shape("甲 -乙"), (vec![1], 1));
        assert_eq!(shape("甲 -\"乙 丙\""), (vec![1], 1));
        assert_eq!(shape("\"甲 乙\" 丙"), (vec![1, 1], 0));
        assert_eq!(shape("“甲 乙” 丙"), (vec![1, 1], 0));
        assert_eq!(shape("a - b"), (vec![1, 1, 1], 0));
    }
    #[test]
    fn fold_matches_regex() {
        assert_eq!(text::fold('ſ'), text::fold('S'));
        assert_eq!(text::fold('\u{212A}'), text::fold('k'));
        assert_eq!(text::fold('Ａ'), text::fold('a'));
    }
    #[test]
    fn summary_scoring_keeps_real_boundaries_and_counts_overlap_once() {
        let chunks = [(0, 6), (4, 11), (10, 16)].map(|(start, end)| store::vectors::Chunk {
            start,
            end,
            heading: String::new(),
        });
        let text = "abcdefghi jklmno";
        let score = |pat| {
            parse(
                pat,
                Flags {
                    regex: true,
                    ..Default::default()
                },
            )
            .unwrap()
            .passage_scores(text, &chunks)
        };
        assert_eq!(score("^ef"), [(0, 0); 3]);
        assert_eq!(score("ef"), [(1, 1), (0, 0), (0, 0)]);
        assert_eq!(score("efg"), [(0, 0), (1, 1), (0, 0)]);
        assert_eq!(score("abc.*mno"), [(1, 1), (0, 0), (1, 1)]);
        let whole = parse(
            "efghi",
            Flags {
                word: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(whole.passage_scores(text, &chunks), [(0, 0); 3]);
    }
    #[test]
    fn rejects() {
        assert!(
            parse(
                "a*",
                Flags {
                    regex: true,
                    ..Default::default()
                }
            )
            .is_err()
        );
        assert!(parse("-甲", Flags::default()).is_err());
    }
}
