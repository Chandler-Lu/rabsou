// SPDX-License-Identifier: AGPL-3.0-only
use anyhow::Result;
use search::{Engine, Flags, Input, parse};

#[test]
fn persistent_index_matches_scan_and_expected_ids() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let docs = [
        "使用 Kubernetes 部署第３章",
        "第3章（草案）",
        "水\n务",
        "水 务",
        "中文set命令 reset set_x",
        "xa a a",
        "foo\tbar",
        "2026年 第一步😀",
        "école Ｓ K ſ",
        "第3章（草案）",
        "",
    ];
    drop(Engine::build(
        dir.path(),
        docs.into_iter().map(Input::plain),
    )?);
    let engine = Engine::open(dir.path())?;
    let plain = Flags::default();
    let regex = Flags {
        regex: true,
        ..plain
    };
    let word = Flags {
        word: true,
        ..plain
    };
    for (input, flags, expected) in [
        ("使用Kubernetes", plain, vec![1]),
        ("第3章 -草案", plain, vec![1]),
        ("部署 第2章 OR 第3章", plain, vec![1]),
        ("水务", plain, vec![4]),
        ("水", plain, vec![3, 4]),
        ("务", plain, vec![3, 4]),
        ("😀", plain, vec![8]),
        ("步😀", plain, vec![8]),
        ("set", word, vec![5]),
        ("\"a a\"", word, vec![6]),
        ("“foo bar”", plain, vec![7]),
        ("e\u{301}cole", plain, vec![9]),
        ("Ｓ", word, vec![9]),
        (r"第[一二三]步", regex, vec![8]),
        (r"\d{4}年", regex, vec![8]),
        (r"(?:不存在|水\s+务)", regex, vec![3, 4]),
        (r"水[ ]务", regex, vec![4]),
        (r"水\n务", regex, vec![3]),
        (r"第(?:3|３)章", regex, vec![1, 2]),
        (r"(?-i:Kube)rnetes", regex, vec![1]),
    ] {
        let query = parse(input, flags).unwrap();
        let hits = engine.search(&query)?;
        assert_eq!(hits, engine.full_scan(&query)?);
        let mut ids: Vec<_> = hits.iter().map(|h| h.id).collect();
        ids.sort_unstable();
        assert_eq!(ids, expected);
    }
    let q = parse("set", word).unwrap();
    assert_eq!(engine.search(&q)?[0].count, 1);
    Ok(())
}

#[test]
fn exclusions_use_original_text_and_case() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let engine = Engine::build(
        dir.path(),
        ["兔 NodePort", "兔 nodeport", "兔 Nodeport"]
            .into_iter()
            .map(Input::plain),
    )?;
    let q = parse(
        "兔 -NodePort",
        Flags {
            case: true,
            ..Flags::default()
        },
    )
    .unwrap();
    assert_eq!(engine.candidates(&q)?, [1, 2, 3]);
    let ids: Vec<_> = engine.search(&q)?.iter().map(|h| h.id).collect();
    assert_eq!(ids, [2, 3]);
    Ok(())
}

#[test]
fn bm25_uses_verified_counts_and_unicode_lengths() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let engine = Engine::build(
        dir.path(),
        ["兔兔", "兔搜", "😀图"].into_iter().map(Input::plain),
    )?;
    let hits = engine.search(&parse("兔", Flags::default()).unwrap())?;
    assert_eq!(hits.len(), 2);
    assert_eq!((hits[0].id, hits[0].count), (1, 2));
    let idf = (1.0_f64 + 1.5 / 2.5).ln();
    assert!((hits[0].score - idf * 4.4 / 3.2).abs() < 1e-10);
    assert!((hits[1].score - idf).abs() < 1e-10);
    Ok(())
}

#[test]
fn rejects_zero_width_and_unsupported_regex() {
    for pattern in ["a*", r"\b", "^", "(?=a)", r"(.)\1", "("] {
        assert!(
            parse(
                pattern,
                Flags {
                    regex: true,
                    ..Flags::default()
                }
            )
            .is_err()
        );
    }
}
