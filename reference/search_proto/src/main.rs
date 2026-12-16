// SPDX-License-Identifier: AGPL-3.0-only
mod index; mod norm; mod query;
use index::*; use query::*;
use std::{path::Path, time::Instant};

struct Rng(u64);
impl Rng { fn n(&mut self, m: usize) -> usize { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; (self.0 % m.max(1) as u64) as usize } }

fn load(root: &str) -> Vec<String> {
    let mut f: Vec<_> = walkdir::WalkDir::new(root).into_iter().flatten().filter(|e| e.path().extension().map_or(false, |x| x == "md")).map(|e| e.into_path()).collect();
    f.sort(); f.iter().filter_map(|p| std::fs::read_to_string(p).ok()).map(|s| s.replace('\r', "").replace('\0', "")).collect()
}
fn size(p: &Path) -> u64 { walkdir::WalkDir::new(p).into_iter().flatten().filter(|e| e.file_type().is_file()).map(|e| e.metadata().unwrap().len()).sum() }

/// 随机查询：从原文截取片段，再随机改写，比对“索引 + 核对”与“全部核对”。
fn random_query(r: &mut Rng, docs: &[String]) -> (String, Flags) {
    let mut f = Flags { regex: r.n(3) == 0, case: r.n(3) == 0, word: r.n(5) == 0 };
    let piece = |r: &mut Rng| -> Vec<char> { loop {
        let d: Vec<char> = docs[r.n(docs.len())].chars().collect(); if d.len() < 20 { continue }
        let s = r.n(d.len() - 14); let l = 1 + r.n(12); let p: Vec<char> = d[s..s + l].iter().copied().take_while(|c| *c != '\n').collect();
        if p.iter().any(|c| !c.is_whitespace()) { return p } } };
    let p = piece(r);
    if !f.regex {
        let mut s = String::new();
        for c in p { if c == '"' { continue }
            match r.n(12) { 0 if norm::is_cjk(c) => { s.push(' '); s.push(c) } 1 if c.is_ascii_graphic() => s.push(char::from_u32(c as u32 + 0xFEE0).unwrap()), 2 if !f.case => s.extend(c.to_uppercase()), _ => s.push(c) } }
        let q: String = piece(r).iter().filter(|c| !c.is_whitespace() && **c != '"').collect();
        return (match r.n(5) { 0 => format!("\"{s}\" \"{q}\""), 1 => format!("\"{s}\" OR \"{q}\""), 2 => format!("\"{s}\" -{q}"), _ => format!("\"{s}\"") }, f);
    }
    let mut s = String::new();
    for c in p { let e = regex::escape(&c.to_string());
        s += &match r.n(12) { 0 => ".".into(), 1 => format!("[{e}x]"), 2 => format!("{e}+"), 3 => format!("(?:{e}|zz)"), 4 => format!("{e}\\s*"), 5 if c.is_ascii_digit() => "\\d".into(), _ => e } }
    if r.n(6) == 0 { s = format!("{s}|{}", regex::escape(&piece(r).iter().collect::<String>())) }
    f.word = f.word && r.n(2) == 0; (s, f)
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (cmd, mut docs) = (a[1].as_str(), load(&a[2]));
    if cmd == "diff" { // 随机比对
        let step = docs.len() / 1500 + 1; docs = docs.into_iter().step_by(step).collect();
        let st = Store::build(Path::new("/tmp/proto"), &docs); let all: Vec<usize> = (0..docs.len()).collect();
        let (mut r, mut bad, mut used, mut skip, mut hit, mut cand) = (Rng(20261216), 0, 0, 0, 0usize, 0usize);
        let mut kinds = [0usize; 2];
        while used < a.get(3).and_then(|x| x.parse().ok()).unwrap_or(1000) {
            let (s, f) = random_query(&mut r, &docs);
            let Ok(q) = parse(&s, f) else { skip += 1; continue };
            let c = st.candidates(&q); let x = st.verify(&q, &c); let y = st.verify(&q, &all);
            used += 1; kinds[f.regex as usize] += 1; hit += (!y.is_empty()) as usize; cand += c.len();
            if x.iter().map(|h| (h.id, h.count)).ne(y.iter().map(|h| (h.id, h.count))) { bad += 1; if bad <= 10 { println!("不一致 {s:?} {f:?} 索引={} 全量={}", x.len(), y.len()) } }
        }
        println!("docs={} 查询={used}（文本 {}，正则 {}） 有命中={hit} 跳过={skip} 平均候选={} 不一致={bad}", docs.len(), kinds[0], kinds[1], cand / used); return;
    }
    if cmd == "x10" { // 放大 10 倍：随机拼接原语料的行
        let l: Vec<&str> = docs.iter().flat_map(|d| d.lines()).collect(); let mut r = Rng(88172645463325252); let mut o = vec![];
        for _ in 0..10 { for d in &docs { let k = d.lines().count().max(1); let (mut x, mut i) = (String::new(), 0); while i < k { let s = r.n(l.len()); for y in l.iter().skip(s).take(5.min(k - i)) { x.push_str(y); x.push('\n') } i += 5 } o.push(x) } }
        docs = o;
    }
    let raw: usize = docs.iter().map(|d| d.len()).sum(); let t = Instant::now();
    let st = Store::build(Path::new("/tmp/proto"), &docs); let all: Vec<usize> = (0..docs.len()).collect();
    println!("docs={} text={:.1}MB build={:.1}s index={:.1}MB db={:.1}MB", docs.len(), raw as f64 / 1e6, t.elapsed().as_secs_f64(), size(Path::new("/tmp/proto/ix")) as f64 / 1e6, std::fs::metadata("/tmp/proto/main.db").unwrap().len() as f64 / 1e6);
    let fl = |regex, case, word| Flags { regex, case, word };
    println!("查询\t候选\t命中文件\t命中处\t圈候选ms\t合计ms\t全扫ms");
    for (s, f) in [("冗余", fl(false, false, false)), ("第[一二三四五]步", fl(true, false, false)), ("负载均衡", fl(false, false, false)), ("rollou", fl(false, false, false)), ("NodePort", fl(false, true, false)),
        ("配置", fl(false, false, false)), ("set", fl(false, false, true)), (r"\d{4}-\d{2}-\d{2}", fl(true, false, false)), ("pod 调度 -节点", fl(false, false, false)), ("\"使用Kubernetes\"", fl(false, false, false))] {
        let q = parse(s, f).unwrap(); let (mut ti, mut tt) = (vec![], vec![]); let mut out = (0, 0, 0);
        for _ in 0..5 { let t = Instant::now(); let c = st.candidates(&q); ti.push(t.elapsed().as_secs_f64() * 1e3); let h = st.verify(&q, &c); tt.push(t.elapsed().as_secs_f64() * 1e3); out = (c.len(), h.len(), h.iter().map(|x| x.count).sum()); }
        let t = Instant::now(); let full = st.verify(&q, &all).len(); let ts = t.elapsed().as_secs_f64() * 1e3; assert_eq!(full, out.1);
        ti.sort_by(f64::total_cmp); tt.sort_by(f64::total_cmp); println!("{s}\t{}\t{}\t{}\t{:.1}\t{:.0}\t{ts:.0}", out.0, out.1, out.2, ti[2], tt[2]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn n(text: &str, q: &str, case: bool, word: bool, regex: bool) -> usize { parse(q, Flags { regex, case, word }).unwrap().must[0][0].matches(text).len() }
    #[test] fn semantics() {
        assert_eq!(n("使用set命令，reset 不算，set_x 也不算", "set", false, true, false), 1);
        assert_eq!(n("使用 Kubernetes 部署", "使用kubernetes", false, false, false), 1);
        assert_eq!(n("使用Kubernetes部署", "\"使用 Kubernetes\"", false, false, false), 1);
        assert_eq!(n("第３章（草案）", "第3章(草案)", false, false, false), 1);
        assert_eq!(n("智慧水\n务平台", "水务", false, false, false), 0); // 换行是硬边界
        assert_eq!(n("智慧水 务平台", "水务", false, false, false), 1);
        assert_eq!(n("foo  bar foobar", "\"foo bar\"", false, false, false), 1);
        assert_eq!(n("NodePort nodeport", "NodePort", true, false, false), 1);
        assert_eq!(n("xa a a", "\"a a\"", false, true, false), 1);
        assert_eq!(n("2026年12月16日", r"\d{4}年\d+月", false, false, true), 1);
    }
    #[test] fn grammar() {
        let shape = |s: &str| { let q = parse(s, Flags::default()).unwrap(); (q.must.iter().map(Vec::len).collect::<Vec<_>>(), q.not.len()) };
        assert_eq!(shape("甲 乙 OR 丙"), (vec![1, 2], 0));
        assert_eq!(shape("甲 -乙"), (vec![1], 1));
        assert_eq!(shape("甲 -\"乙 丙\""), (vec![1], 1));
        assert_eq!(shape("\"甲 乙\" 丙"), (vec![1, 1], 0));
        assert_eq!(shape("“甲 乙” 丙"), (vec![1, 1], 0));
        assert_eq!(shape("a - b"), (vec![1, 1, 1], 0));
    }
    #[test] fn fold_matches_regex() { assert_eq!(norm::fold('ſ'), norm::fold('S')); assert_eq!(norm::fold('\u{212A}'), norm::fold('k')); assert_eq!(norm::fold('Ａ'), norm::fold('a')); }
    #[test] fn rejects() { assert!(parse("a*", Flags { regex: true, ..Default::default() }).is_err()); assert!(parse("-甲", Flags::default()).is_err()); }
}
