// SPDX-License-Identifier: AGPL-3.0-only
//! 对照完整扫描，同时比较前 500 名和所有尾部命中，包括同分、共享正文和名称命中。
use anyhow::Result;
use search::{
    Dictionary, Engine, FileRef, Flags, Hit, Input, Lattice, Rank, RankProgress, SortKey,
    SortOrder, parse, parse_expanded, parse_relaxed,
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

fn rank(hit: Hit) -> Rank<'static> {
    Rank {
        id: hit.id,
        name_hit: hit.name_hit,
        score: hit.score,
        size: hit.id as u64 % 17,
        mtime: hit.id as u64 % 11,
        ext: if hit.id % 2 == 0 { "pdf" } else { "md" },
    }
}

fn files(n: i64) -> Vec<FileRef<'static>> {
    (1..=n)
        .map(|id| FileRef {
            id,
            mtime: id as u64 % 11,
            name: match id % 41 {
                0 => "重庆银行配置.pdf",
                1 => "SET.md",
                2 => "草案.md",
                _ => "文件.md",
            },
            text_id: match id % 89 {
                0 => None,
                1 => Some(2),
                _ => Some(id),
            },
        })
        .collect()
}

#[test]
fn five_hundred_queries_agree_with_full_verification() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let n = 1120;
    let files = files(n);
    let mut seed = 20261227u64;
    let mut rand = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed as usize % n
    };
    let parts = [
        "set",
        "SET",
        "设置",
        "重 庆",
        "草案",
        "节点",
        "重试",
        "reset",
        "ｓＥｔ",
        "搜😀",
        "ABC DEF",
        "机房",
    ];
    let engine = Engine::build(
        temp.path(),
        (1..=n).map(|id| {
            let a = parts[rand(parts.len())];
            let b = parts[rand(parts.len())];
            Input::plain(&format!(
                "配置 {} {a} {b}\n报告 {id}",
                "节点 ".repeat(id as usize % 6)
            ))
        }),
    )?;
    let aliases = ["设置".to_string(), "配置".to_string()];
    let dict = Dictionary::new([aliases.as_slice()]);
    let grid =
        Arc::new(Lattice::build(files.iter().map(|f| f.name), &AtomicBool::new(false)).unwrap());
    let terms = [
        "配置", "节点", "set", "设置", "重庆", "报告", "😀", "重试", "草案", "机房", "ABC", "搜😀",
    ];
    let mut early = 0;
    for i in 0..500 {
        let a = terms[rand(terms.len())];
        let b = terms[rand(terms.len())];
        let text = match i % 10 {
            0 => format!("{a} {b}"),
            1 => format!("{a} -{b}"),
            2 => format!("{a} OR {b}"),
            3 => format!("\"{a} {b}\""),
            4 => format!("{a} NEAR/3 {b}"),
            5 => format!("配置 -{a}"),
            6 => format!("节点 OR {a}"),
            7 => format!("配置 OR {a}"),
            8 => format!("报告 {a}"),
            _ => a.to_string(),
        };
        let flags = Flags {
            case: rand(4) == 0,
            word: rand(5) == 0,
            ..Flags::default()
        };
        let q = if i % 50 == 0 {
            parse_relaxed("cqyh OR nodes", flags, 10, &dict, grid.clone())
        } else {
            parse_expanded(&text, flags, 10, &dict)
        }
        .unwrap();
        let sort = match rand(9) {
            0 => SortKey::Size,
            1 => SortKey::Mtime,
            2 => SortKey::Type,
            3 => SortKey::Score,
            _ => SortKey::Default,
        };
        let order = SortOrder {
            sort,
            desc: rand(4) != 0,
        };
        let mut expected = engine.full_scan_files(&q, &files)?;
        expected.sort_unstable_by(|&a, &b| order.compare(rank(a), rank(b)));
        let mut candidates = 0;
        let mut first = None;
        let mut batched = vec![];
        let hits =
            engine.ranked_files(&q, &files, order, rank, &AtomicBool::new(false), |event| {
                match event {
                    RankProgress::Started { candidates: n } => candidates = n,
                    RankProgress::Ranked { hits, verified, .. } => {
                        assert!(first.is_none());
                        if verified < candidates {
                            early += 1;
                        }
                        first = Some(hits);
                    }
                    RankProgress::Batch { hits, .. } => batched.extend(hits),
                }
                true
            })?;
        assert_eq!(
            first.unwrap(),
            expected[..expected.len().min(500)],
            "首屏差异，第{i}次"
        );
        assert_eq!(hits, expected, "完成差异，第{i}次");
        batched.sort_unstable_by(|&a, &b| order.compare(rank(a), rank(b)));
        assert_eq!(batched, expected);
    }
    assert!(early > 0);
    println!("随机查询=500 提前排定={early} 首屏差异=0 最终差异=0");
    Ok(())
}

#[test]
fn ranking_precedes_tail_and_cancellation_stops_verification() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let n = 2100;
    let files = files(n);
    let engine = Engine::build(
        temp.path(),
        (1..=n).map(|id| Input::plain(&format!("查询 {id:04}"))),
    )?;
    let q = parse("查询", Flags::default()).unwrap();
    let stop = AtomicBool::new(false);
    let mut early = false;
    let hits = engine.ranked_files(&q, &files, SortOrder::default(), rank, &stop, |event| {
        if let RankProgress::Ranked { hits, verified, .. } = event {
            assert_eq!(hits.len(), 500);
            assert!(verified < 2000);
            early = true;
            return false;
        }
        true
    })?;
    assert!(early && hits.is_empty() && stop.load(Ordering::Relaxed));
    Ok(())
}

#[test]
fn rarer_terms_receive_more_weight_before_intersection() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let engine = Engine::build(
        temp.path(),
        ["甲甲乙", "甲乙乙", "甲甲甲", "甲甲丙"].map(Input::plain),
    )?;
    let q = parse("甲 乙", Flags::default()).unwrap();
    let hits = engine.search(&q)?;
    assert_eq!(hits[0].id, 2);
    assert!(hits[0].score > hits[1].score);
    assert_eq!(hits, engine.full_scan(&q)?);
    Ok(())
}

#[test]
fn short_literal_prefixes_match_verified_files_on_random_text() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let mut seed = 4077519u64;
    let mut choose = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed as usize % n
    };
    let alphabet = [
        '设', '置', '兔', '搜', 'Ｓ', 's', 'ſ', 'S', 'E', 'e', 'Ｔ', 't', 'k', 'K', ' ', '\n',
        '😀', '１', '1', '\t',
    ];
    let docs = (0..1100).map(|i| {
        let word: String = (0..40).map(|_| alphabet[choose(alphabet.len())]).collect();
        Input::plain(&format!("{word} {i} 配置 SET"))
    });
    let engine = Engine::build(temp.path(), docs)?;
    let files = files(1100);
    let mut terms = vec!["配置".to_owned(), "set".into(), "设置".into()];
    let symbols = ['s', 'e', 't', '设', '置', '兔', '搜', '1', 'k'];
    for _ in 0..100 {
        let n = 1 + choose(3);
        terms.push((0..n).map(|_| symbols[choose(symbols.len())]).collect());
    }
    let mut fast = 0;
    for text in terms {
        let q = parse(&text, Flags::default()).unwrap();
        let mut ids: Vec<_> = engine
            .full_scan_files(&q, &files)?
            .iter()
            .map(|h| h.id)
            .collect();
        ids.sort_unstable();
        let mut actual = vec![];
        engine.ranked_files(
            &q,
            &files,
            SortOrder::default(),
            rank,
            &AtomicBool::new(false),
            |event| {
                match event {
                    RankProgress::Started { candidates } => assert_eq!(candidates, ids.len()),
                    RankProgress::Ranked {
                        exact_ids: Some(mut values),
                        ..
                    } => {
                        values.sort_unstable();
                        assert_eq!(values, ids);
                        fast += 1;
                    }
                    RankProgress::Batch { hits, .. } => actual.extend(hits.iter().map(|h| h.id)),
                    _ => {}
                }
                true
            },
        )?;
        actual.sort_unstable();
        assert_eq!(actual, ids);
    }
    assert!(fast > 0);
    Ok(())
}
