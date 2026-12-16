// SPDX-License-Identifier: AGPL-3.0-only
//! 手写文件级标准答案，同时核对正文次数和名称标记。
use anyhow::Result;
use search::{Engine, FileRef, Flags, Input, Progress, parse};
use std::sync::atomic::AtomicBool;

fn file(id: i64, name: &str, text_id: Option<i64>) -> FileRef<'_> {
    FileRef {
        id,
        name,
        text_id,
        mtime: 0,
    }
}

fn check(
    engine: &Engine,
    files: &[FileRef<'_>],
    text: &str,
    flags: Flags,
    expected: &[(i64, usize, bool)],
) -> Result<()> {
    let q = parse(text, flags).unwrap();
    let indexed = engine.search_files(&q, files)?;
    assert_eq!(indexed, engine.full_scan_files(&q, files)?);
    let mut streamed = engine.stream_files(&q, files, &AtomicBool::new(false), |_| true)?;
    let mut by_id = indexed.clone();
    streamed.sort_by_key(|h| h.id);
    by_id.sort_by_key(|h| h.id);
    assert_eq!(streamed, by_id);
    let mut rows: Vec<_> = indexed
        .into_iter()
        .map(|h| (h.id, h.count, h.name_hit))
        .collect();
    rows.sort_unstable();
    assert_eq!(rows, expected);
    Ok(())
}

#[test]
fn each_group_can_match_either_field_but_never_across_a_boundary() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let engine = Engine::build(
        tmp.path(),
        [
            "上海 上海 终稿",
            "北京 预算",
            "上海 草案",
            "上海\n预算",
            "封面",
        ]
        .into_iter()
        .map(Input::plain),
    )?;
    let files = [
        file(11, "预算.docx", Some(1)),
        file(12, "草案.docx", Some(1)),
        file(13, "预算上海.pdf", Some(2)),
        file(14, "预算.docx", Some(3)),
        file(15, "预算草案.xlsx", Some(4)),
        file(16, "上海预算.txt", None),
        file(17, "上海", Some(5)),
    ];
    let f = Flags::default();
    check(
        &engine,
        &files,
        "预算 上海 -草案",
        f,
        &[(11, 2, true), (13, 1, true), (16, 0, true)],
    )?;
    check(
        &engine,
        &files,
        "预算 上海 OR 北京 -草案",
        f,
        &[(11, 2, true), (13, 2, true), (16, 0, true)],
    )?;
    check(
        &engine,
        &files,
        "上海 -预算",
        f,
        &[(12, 2, false), (17, 0, true)],
    )?;
    check(&engine, &files, "“上海 预算”", f, &[(16, 0, true)])?;
    check(
        &engine,
        &files,
        "预算 -“上海 终稿”",
        f,
        &[(13, 1, true), (14, 0, true), (15, 1, true), (16, 0, true)],
    )?;
    check(&engine, &files, "上海封面", f, &[])?;
    check(
        &engine,
        &files,
        r"上海\s*封面",
        Flags { regex: true, ..f },
        &[],
    )?;
    check(&engine, &files, "上海 or 北京", f, &[])?;
    check(
        &engine,
        &files,
        "上海 -草案",
        Flags {
            name_only: true,
            ..f
        },
        &[(13, 0, true), (16, 0, true), (17, 0, true)],
    )?;
    Ok(())
}

#[test]
fn regex_dot_crosses_lines_only_when_requested_and_never_joins_fields() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let engine = Engine::build(
        tmp.path(),
        ["项目年度预算", "项目\n明细\n预算", "预算\n项目", "预算"]
            .into_iter()
            .map(Input::plain),
    )?;
    let files = [
        file(1, "同段.txt", Some(1)),
        file(2, "分段.docx", Some(2)),
        file(3, "倒序.pdf", Some(3)),
        file(4, "项目.txt", Some(4)),
    ];
    let flags = Flags::default();
    check(
        &engine,
        &files,
        "项目 预算",
        flags,
        &[(1, 2, false), (2, 2, false), (3, 2, false), (4, 1, true)],
    )?;
    let regex = Flags {
        regex: true,
        ..flags
    };
    check(&engine, &files, "项目.*预算", regex, &[(1, 1, false)])?;
    check(
        &engine,
        &files,
        "(?s)项目.*预算",
        regex,
        &[(1, 1, false), (2, 1, false)],
    )?;
    check(
        &engine,
        &files,
        "(?s)项目.*预算|预算.*项目",
        regex,
        &[(1, 1, false), (2, 1, false), (3, 1, false)],
    )
}

#[test]
fn wildcard_matches_the_whole_basename_and_never_reads_text() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let engine = Engine::build(tmp.path(), [Input::plain("无关正文")])?;
    // 若访问这个故意不存在的原文编号，核对会报错。
    let files = [
        file(1, "项目😀.DOCX", Some(900)),
        file(2, "项目10.docx", None),
        file(3, "旧项目1.docx", None),
        file(4, "项目１.docx.tmp", None),
        file(5, "项目1.docx", None),
        file(6, "项目[1].docx", None),
    ];
    let f = Flags {
        name_only: true,
        ..Default::default()
    };
    check(
        &engine,
        &files,
        "项目?.docx",
        f,
        &[(1, 0, true), (5, 0, true)],
    )?;
    check(
        &engine,
        &files,
        "项目?.docx",
        Flags { case: true, ..f },
        &[(5, 0, true)],
    )?;
    check(
        &engine,
        &files,
        "*.docx -旧* -项目1* -项目[1]*",
        f,
        &[(1, 0, true)],
    )?;
    check(&engine, &files, "项目[?].docx", f, &[(6, 0, true)])?;
    check(
        &engine,
        &files,
        "旧项 OR 目10",
        f,
        &[(2, 0, true), (3, 0, true)],
    )?;
    check(
        &engine,
        &files,
        r"^项目[0-9]\.docx$",
        Flags {
            regex: true,
            word: true,
            case: true,
            ..f
        },
        &[(5, 0, true)],
    )?;
    assert!(parse("*.docx", Flags { regex: true, ..f }).is_err());
    assert!(parse("-*.docx", f).is_err());
    Ok(())
}

#[test]
fn word_case_width_regex_and_exclusions_use_the_verified_field() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let engine = Engine::build(
        tmp.path(),
        ["reset 使用set命令 set_x", "nodeport", "set?", "foo * bar"]
            .into_iter()
            .map(Input::plain),
    )?;
    let files = [
        file(11, "使用ＳＥＴ命令.pdf", Some(1)),
        file(12, "set_x.docx", Some(2)),
        file(13, "set.txt", Some(2)),
        file(14, "reset.md", Some(3)),
        file(15, "xa a a.log", Some(4)),
    ];
    let word = Flags {
        word: true,
        ..Default::default()
    };
    check(
        &engine,
        &files,
        "set",
        word,
        &[(11, 1, true), (13, 0, true), (14, 1, false)],
    )?;
    check(
        &engine,
        &files,
        "set -NodePort",
        Flags { case: true, ..word },
        &[(11, 1, false), (13, 0, true), (14, 1, false)],
    )?;
    check(
        &engine,
        &files,
        "SET",
        Flags { case: true, ..word },
        &[(11, 0, true)],
    )?;
    check(
        &engine,
        &files,
        "SET",
        Flags {
            case: true,
            regex: true,
            ..word
        },
        &[],
    )?;
    check(&engine, &files, "\"a a\"", word, &[(15, 0, true)])?;
    check(&engine, &files, "*", word, &[(15, 1, false)])?;
    check(&engine, &files, "?", word, &[(14, 1, false)])?;
    check(
        &engine,
        &files,
        r"set OR reset",
        Flags {
            regex: true,
            ..word
        },
        &[],
    )?;
    Ok(())
}

#[test]
fn scores_use_the_filtered_file_population_including_copies_and_empty_records() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let engine = Engine::build(
        tmp.path(),
        ["兔😀", "无关长文", "不在范围内的很长很长的文档"]
            .into_iter()
            .map(Input::plain),
    )?;
    let files = [
        file(1, "普通.txt", Some(1)),
        file(2, "兔兔.md", Some(1)),
        file(3, "无关.txt", Some(2)),
        file(4, "兔.txt", None),
    ];
    let q = parse("兔", Flags::default()).unwrap();
    let hits = engine.search_files(&q, &files)?;
    assert_eq!(hits.iter().map(|h| h.id).collect::<Vec<_>>(), [2, 4, 1]);
    // 平均长度 (2+2+4+0)/4 = 2。文件名即使命中两次也只加一次分。
    let idf = (1.0_f64 + 1.5 / 3.5).ln();
    for (hit, factor) in hits.iter().zip([2.5, 1.5, 1.0]) {
        assert!((hit.score - idf * factor).abs() < 1e-12);
    }
    let names = engine.search_files(&q, &files[3..])?;
    assert_eq!(names.len(), 1);
    assert!((names[0].score - 1.5 * (1.0_f64 + 0.5 / 1.5).ln()).abs() < 1e-12);
    assert!(engine.search_files(&q, &[])?.is_empty());
    Ok(())
}

#[test]
fn streaming_counts_rejections_and_splits_copies_before_scoring() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let engine = Engine::build(
        tmp.path(),
        [Input::plain("资料 资料"), Input::plain("资料 草案")],
    )?;
    let files = (1..=124)
        .map(|id| file(id, "报告", Some(if id == 1 { 2 } else { 1 })))
        .collect::<Vec<_>>();
    let q = parse("资料 -草案", Flags::default()).unwrap();
    let mut started = false;
    let mut verified = 0;
    let mut ids = Vec::new();
    let mut batches = Vec::new();
    let mut rows = engine.stream_files(&q, &files, &AtomicBool::new(false), |event| {
        match event {
            Progress::Started { candidates } => {
                assert_eq!(candidates, 124);
                assert!(!started);
                started = true;
            }
            Progress::Batch {
                hits,
                verified: count,
            } => {
                assert!(started && count >= verified && count <= 124);
                verified = count;
                batches.push(hits.len());
                for hit in hits {
                    assert!(hit.score == 0.0 && hit.count == 2 && !hit.name_hit);
                    ids.push(hit.id);
                }
            }
        }
        true
    })?;
    assert_eq!(batches, [50, 50, 23]);
    ids.sort_unstable();
    assert_eq!(ids, (2..=124).collect::<Vec<_>>());
    rows.sort_by_key(|h| h.id);
    assert_eq!(rows, engine.full_scan_files(&q, &files)?);
    let mut sent = 0;
    let cancelled = AtomicBool::new(false);
    let partial = engine.stream_files(&q, &files, &cancelled, |event| {
        sent += 1;
        matches!(event, Progress::Started { .. })
    })?;
    assert!(partial.is_empty() && sent == 2);
    assert!(
        engine
            .stream_files(&q, &files, &cancelled, |_| panic!("已取消"))?
            .is_empty()
    );
    Ok(())
}

#[test]
fn snippets_use_utf16_after_clipping_and_match_the_full_document() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let long = format!("{}😀项目{}", "甲".repeat(100), "乙".repeat(120));
    let engine = Engine::build(
        tmp.path(),
        [
            "😀项目\n预算中😀",
            "reset 使用set命令，set_x",
            &long,
            "😀项目预算",
            "开头\n第二段",
        ]
        .into_iter()
        .map(Input::plain),
    )?;
    let flags = Flags::default();
    let regex = Flags {
        regex: true,
        ..flags
    };
    let marked = |id, text: &str, flags| engine.snippet(&parse(text, flags).unwrap(), id).unwrap();
    let item = marked(1, "(?s)项目.*预算", regex);
    assert_eq!(item.text, "😀项目 预算中😀");
    assert_eq!(item.marks, [(2, 7)]);
    assert_eq!(marked(1, "项目.*预算", regex).text, "");
    assert_eq!(
        marked(
            2,
            "set",
            Flags {
                word: true,
                ..flags
            }
        )
        .marks,
        [(8, 11)]
    );
    let item = marked(3, "项目", flags);
    assert!(item.text.starts_with('…') && item.text.ends_with('…'));
    assert_eq!(item.text.chars().count(), 98);
    assert_eq!(item.marks, [(18, 20)]);
    assert_eq!(marked(3, "项目乙+", regex).marks, [(18, 98)]);
    assert_eq!(marked(4, "项目 OR 目预", flags).marks, [(2, 5)]);
    assert_eq!(marked(5, "^第二段$", regex).marks, [(3, 6)]);
    let q = parse(
        "*.txt",
        Flags {
            name_only: true,
            ..flags
        },
    )
    .unwrap();
    assert_eq!(q.name_snippet("😀文件.txt").marks, [(0, 8)]);
    assert!(engine.snippet(&q, 1).is_err());
    Ok(())
}
