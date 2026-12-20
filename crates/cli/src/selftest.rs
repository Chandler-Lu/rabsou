// SPDX-License-Identifier: AGPL-3.0-only
//! 按参考程序的种子生成查询，比较候选核对和跳过索引的全部核对。
use anyhow::{Result, ensure};
use search::{Engine, FileRef, Flags, Input, parse};
use serde_json::{Value, json};
use std::path::Path;

struct Rng(u64);
impl Rng {
    fn n(&mut self, m: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % m.max(1) as u64) as usize
    }
}

/// 随机查询：从原文截取片段，再随机改写，比对“索引 + 核对”与“全部核对”。
fn random_query(r: &mut Rng, docs: &[String], f: Flags) -> String {
    let piece = |r: &mut Rng| -> Vec<char> {
        loop {
            let d: Vec<char> = docs[r.n(docs.len())].chars().collect();
            if d.len() < 20 {
                continue;
            }
            let s = r.n(d.len() - 14);
            let l = 1 + r.n(12);
            let p: Vec<char> = d[s..s + l]
                .iter()
                .copied()
                .take_while(|c| *c != '\n')
                .collect();
            if p.iter().any(|c| !c.is_whitespace()) {
                return p;
            }
        }
    };
    let p = piece(r);
    if !f.regex {
        let mut s = String::new();
        for c in p {
            if c == '"' {
                continue;
            }
            match r.n(12) {
                0 if text::is_cjk(c) => {
                    s.push(' ');
                    s.push(c)
                }
                1 if c.is_ascii_graphic() => s.push(char::from_u32(c as u32 + 0xFEE0).unwrap()),
                2 if !f.case => s.extend(c.to_uppercase()),
                _ => s.push(c),
            }
        }
        let q: String = piece(r)
            .iter()
            .filter(|c| !c.is_whitespace() && **c != '"')
            .collect();
        return match r.n(5) {
            0 => format!("\"{s}\" \"{q}\""),
            1 => format!("\"{s}\" OR \"{q}\""),
            2 => format!("\"{s}\" -{q}"),
            _ => format!("\"{s}\""),
        };
    }
    let mut s = String::new();
    for c in p {
        let e = regex::escape(&c.to_string());
        s += &match r.n(12) {
            0 => ".".into(),
            1 => format!("[{e}x]"),
            2 => format!("{e}+"),
            3 => format!("(?:{e}|zz)"),
            4 => format!("{e}\\s*"),
            5 if c.is_ascii_digit() => "\\d".into(),
            _ => e,
        }
    }
    if r.n(6) == 0 {
        s = format!(
            "{s}|{}",
            regex::escape(&piece(r).iter().collect::<String>())
        )
    }
    s
}

// 位序依次表示正则、区分大小写、全词、仅文件名。每 16 条有效查询跑完一轮。
fn flags(mask: usize) -> Flags {
    Flags {
        regex: mask & 1 != 0,
        case: mask & 2 != 0,
        word: mask & 4 != 0,
        name_only: mask & 8 != 0,
    }
}

fn sample(rng: &mut Rng, docs: &[String], names: &[String], f: Flags, round: usize) -> String {
    if round.is_multiple_of(5) {
        let ext = ["pdf", "docx", "xlsx", "pptx"][rng.n(4)];
        return match (f.name_only, f.regex) {
            (true, true) => format!(r"(?i:归档).*\.{ext}$"),
            (true, false) => format!("归档*?.{ext} -草案"),
            (false, true) => r"归档|使用\s*Kubernetes".to_string(),
            (false, false) => "归档 资料 OR 测试 -草案".to_string(),
        };
    }
    if !f.name_only && !f.regex && round % 5 == 1 {
        return format!(
            "{} {}",
            ["归档", "草案", "副本"][rng.n(3)],
            random_query(rng, docs, f)
        );
    }
    let source = if f.name_only || rng.n(4) == 0 {
        names
    } else {
        docs
    };
    random_query(rng, source, f)
}

/// 只使用可复现的合成语料，不依赖用户目录。混合大小写、宽度、分隔符和硬边界。
fn corpus() -> Vec<String> {
    let phrases = [
        "使用 Kubernetes 部署",
        "智慧水 务平台",
        "第３章（草案）",
        "负载均衡",
        "NodePort nodeport",
        "rollout restart",
        "set_x reset 使用set命令",
        "foo\t bar",
        "foobar",
        "计量 K ſ Ｓ",
        "部署\n服务",
        "甲 乙 OR 丙",
        "💡运行状态😀",
        "école Café",
        "水　务",
        "한 글",
        "ΔΣ σς",
        "上海2026年",
        "镜像[v2.0]+",
        "a+b? #1",
        "局部匹配 -abc",
        "a a a",
        "数据库_123",
        "原文中的“短语”",
        "设备? * [配置]",
        "한글テスト",
        "a\nb",
        "abc\nabc",
    ];
    let mut rng = Rng(73);
    (0..96)
        .map(|id| {
            let mut doc = format!("资料第{id}号 2026-{:02}-{:02} ", id % 12 + 1, id % 28 + 1);
            for _ in 0..8 {
                doc.push_str(phrases[rng.n(phrases.len())]);
                doc.push([' ', '\t', '\n', '，'][rng.n(4)]);
            }
            doc.push_str(["章", "结尾", "😀", "ABC"][id % 4]);
            doc
        })
        .collect()
}

pub fn run(queries: usize, data: Option<&Path>) -> Result<Value> {
    let docs = corpus();
    let temp = match data {
        Some(path) => {
            std::fs::create_dir_all(path)?;
            tempfile::tempdir_in(path)?
        }
        None => tempfile::tempdir()?,
    };
    let engine = Engine::build(temp.path(), docs.iter().map(|s| Input::plain(s)))?;
    let mut result = compare(&engine, &docs, queries.min(1000), 20261216)?;
    if queries > 1000 {
        extended(&engine, &docs, queries - 1000, &mut result)?;
    }
    Ok(result)
}

/// 前一千条保留旧版种子和顺序。其余查询轮流覆盖近邻、分层和同义词。
fn extended(engine: &Engine, docs: &[String], count: usize, report: &mut Value) -> Result<()> {
    use search::{Dictionary, parse_expanded};
    let terms = regex::Regex::new(r"\p{Han}{1,3}|[A-Za-z0-9]{2,12}")?;
    let lines: Vec<Vec<_>> = docs
        .iter()
        .flat_map(|s| s.lines())
        .map(|s| terms.find_iter(s).map(|m| m.as_str()).collect::<Vec<_>>())
        .filter(|v| v.len() > 1)
        .collect();
    let names: Vec<_> = docs
        .iter()
        .enumerate()
        .map(|(i, s)| format!("归档 {i} {}.pdf", s.lines().next().unwrap()))
        .collect();
    let files: Vec<_> = engine
        .text_ids()
        .zip(&names)
        .map(|(id, name)| FileRef {
            id,
            text_id: Some(id),
            mtime: 0,
            name,
        })
        .collect();
    let mut rng = Rng(20270131);
    let mut totals = [0usize; 3];
    let (mut mismatches, mut matched, mut regex, mut mixed, mut names_only) = (0, 0, 0, 0, 0);
    for i in 0..count {
        let kind = i % 3;
        totals[kind] += 1;
        let line = &lines[rng.n(lines.len())];
        let a = line[rng.n(line.len())];
        let b = line[rng.n(line.len())];
        let mut left = flags(rng.n(16));
        left.regex &= kind == 1;
        let mut right = left;
        let mut equivalent = None;
        let mut ok = true;
        let parse_term = |term: &str, f| parse(term, f).map_err(anyhow::Error::msg);
        let query = match kind {
            0 => {
                let max = [1, 3, 10, 30][rng.n(4)];
                parse_term(&format!("\"{a}\" NEAR/{max} \"{b}\""), left)?
            }
            1 => {
                right = flags(rng.n(16));
                let l = format!("\"{a}\"");
                let r = format!("\"{b}\"");
                if !left.regex && !right.regex {
                    let unified = parse_term(&l, left)?.and(parse_term(&r, left)?);
                    ok = engine.search_files(&unified, &files)?
                        == engine.search_files(&parse_term(&format!("{l} {r}"), left)?, &files)?;
                }
                parse_term(if left.regex { a } else { &l }, left)?
                    .and(parse_term(if right.regex { b } else { &r }, right)?)
            }
            _ => {
                let n = 2 + rng.n(3);
                let mut group = vec![a.to_string()];
                while group.len() < n {
                    let other = &lines[rng.n(lines.len())];
                    let word = other[rng.n(other.len())].to_string();
                    if !group.iter().any(|s| s.eq_ignore_ascii_case(&word)) {
                        group.push(word);
                    }
                }
                let dict = Dictionary::new([group.as_slice()]);
                let original = format!("\"{a}\"");
                let expanded = format!("\"{}\"", group.join("\" OR \""));
                equivalent = Some(parse_term(&expanded, left)?);
                let off = parse_expanded(&original, left, 10, &Dictionary::default())
                    .map_err(anyhow::Error::msg)?;
                ok = engine.search_files(&off, &files)?
                    == engine.search_files(&parse_term(&original, left)?, &files)?;
                parse_expanded(&original, left, 10, &dict).map_err(anyhow::Error::msg)?
            }
        };
        let indexed = engine.search_files(&query, &files)?;
        let full = engine.full_scan_files(&query, &files)?;
        if let Some(explicit) = equivalent {
            ok &= indexed == engine.search_files(&explicit, &files)?;
        }
        mismatches += usize::from(!ok || indexed != full);
        matched += usize::from(!full.is_empty());
        regex += usize::from(left.regex || right.regex);
        names_only += usize::from(left.name_only && right.name_only);
        mixed += usize::from(full.iter().any(|hit| hit.name_hit && hit.count > 0));
        let mask = usize::from(left.regex)
            | usize::from(left.case) << 1
            | usize::from(left.word) << 2
            | usize::from(left.name_only) << 3;
        report["coverage"][mask] = json!(report["coverage"][mask].as_u64().unwrap() + 1);
    }
    for (key, delta) in [
        ("queries", count),
        ("matched", matched),
        ("regex", regex),
        ("literal", count - regex),
        ("mismatches", mismatches),
        ("name_only", names_only),
        ("mixed", mixed),
    ] {
        report[key] = json!(report[key].as_u64().unwrap() + delta as u64);
    }
    report["extended"] =
        json!({"near":totals[0],"merged":totals[1],"synonyms":totals[2],"mismatches":mismatches});
    Ok(())
}

/// 故障测试必须核对原库，不能调用会创建新库的命令行入口。
pub fn compare(engine: &Engine, docs: &[String], queries: usize, seed: u64) -> Result<Value> {
    ensure!(
        seed != 0
            && docs.iter().any(|s| s.chars().count() >= 20
                && s.chars()
                    .take(s.chars().count() - 14)
                    .any(|c| !c.is_whitespace())),
        "没有可抽样的原文"
    );
    let ids: Vec<_> = engine.text_ids().collect();
    ensure!(!ids.is_empty(), "原文库为空");
    // 原库的编号可能不连续。让部分文件共用原文，另加一份仅有名称的记录。
    let names: Vec<_> = (0..=ids.len() + ids.len() / 4)
        .map(|i| {
            let ext = ["pdf", "docx", "xlsx", "pptx"][i % 4];
            let kind = if i >= ids.len() {
                "副本"
            } else if i % 3 == 0 {
                "草案"
            } else {
                "归档"
            };
            let title = [
                "NodePort",
                "中文set命令",
                "Ｋ８Ｓ",
                "Café",
                "水 务",
                "😀 2026",
                "ABC",
                "foo bar",
            ][i % 8];
            format!("{kind} 第{i:03}期 文件名样本 {title} 记录.{ext}")
        })
        .collect();
    let files: Vec<_> = names
        .iter()
        .enumerate()
        .map(|(i, name)| FileRef {
            id: (i + 1) as i64,
            name,
            mtime: i as u64,
            text_id: (i + 1 < names.len()).then_some(ids[i % ids.len()]),
        })
        .collect();
    let mut rng = Rng(seed);
    let mut coverage = [0usize; 16];
    let mut name_queries = 0;
    let mut mixed = 0;
    let (mut used, mut skipped, mut hits, mut regex, mut mismatches) = (0, 0, 0, 0, 0);
    while used < queries {
        let mask = used % 16;
        let flags = flags(mask);
        let input = sample(&mut rng, docs, &names, flags, used / 16);
        let Ok(query) = parse(&input, flags) else {
            skipped += 1;
            ensure!(skipped <= queries.saturating_add(100), "无效查询过多");
            continue;
        };
        let indexed = engine.search_files(&query, &files)?;
        let full = engine.full_scan_files(&query, &files)?;
        coverage[mask] += 1;
        name_queries += usize::from(flags.name_only);
        mixed += usize::from(full.iter().any(|hit| hit.name_hit && hit.count > 0));
        used += 1;
        regex += usize::from(flags.regex);
        hits += usize::from(!full.is_empty());
        mismatches += usize::from(indexed != full);
    }
    Ok(
        json!({"queries":used,"documents":docs.len(),"regex":regex,"literal":used-regex,
        "matched":hits,"skipped":skipped,"mismatches":mismatches,
        "name_only":name_queries,"mixed":mixed,"coverage":coverage,
        "combinations":coverage.iter().filter(|&&n| n>0).count()}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merged_queries_match_full_scan_and_plain_text() -> Result<()> {
        let docs = corpus();
        let dir = tempfile::tempdir()?;
        let engine = Engine::build(dir.path(), docs.iter().map(|s| Input::plain(s)))?;
        let names: Vec<_> = (0..=docs.len())
            .map(|i| {
                format!(
                    "归档 {i} {} 第三季度报告 草案.{}",
                    if i % 2 == 0 { "部署" } else { "资料" },
                    if i % 3 == 0 { "pdf" } else { "docx" }
                )
            })
            .collect();
        let files: Vec<_> = names
            .iter()
            .enumerate()
            .map(|(i, name)| FileRef {
                id: i as i64 + 1,
                name,
                mtime: i as u64,
                text_id: (i < docs.len()).then_some(i as i64 + 1),
            })
            .collect();
        let mut rng = Rng(20270104);
        let texts = [
            "归档",
            "*案.pdf",
            "资料 OR 部署",
            "使用 -资料",
            "部署 OR 测试 -草案",
            "部署",
            "Kubernetes",
            "nodeport",
            "草案",
            r#""rollout restart""#,
            "结尾",
            "2026",
            "服务",
            "ＡＢＣ",
        ];
        let regexes = [
            r"^归档",
            r"(?i)nodeport",
            r"第.章",
            r"部署|使用",
            r"\.pdf$",
            r"(?s)资料.*部署",
        ];
        let sample = |rng: &mut Rng, f: Flags| {
            let pool = if f.regex {
                regexes.as_slice()
            } else {
                texts.as_slice()
            };
            pool[rng.n(pool.len())]
        };
        let mut matched = 0;
        let mut direct = 0;
        for i in 0..1000 {
            let left = flags(rng.n(16));
            let same = i % 3 == 0;
            let right = if same { left } else { flags(rng.n(16)) };
            let (a, b) = (sample(&mut rng, left), sample(&mut rng, right));
            let merged = parse(a, left).unwrap().and(parse(b, right).unwrap());
            let indexed = engine.search_files(&merged, &files)?;
            assert_eq!(
                indexed,
                engine.full_scan_files(&merged, &files)?,
                "第 {i} 条"
            );
            matched += usize::from(!indexed.is_empty());
            if !left.regex && !right.regex {
                // 同一输入框只有一套开关。异组选项另以左侧开关统一编译后再比较。
                let unified = parse(a, left).unwrap().and(parse(b, left).unwrap());
                let plain = parse(&format!("{a} {b}"), left).unwrap();
                assert_eq!(
                    engine.search_files(&unified, &files)?,
                    engine.search_files(&plain, &files)?
                );
                direct += 1;
            }
        }
        assert!(matched > 100 && direct > 100);
        println!("合并查询=1000 有命中={matched} 直接输入对照={direct} 不一致=0");
        Ok(())
    }
}
