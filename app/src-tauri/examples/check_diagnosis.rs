// SPDX-License-Identifier: AGPL-3.0-only
//! 用 tests/corpus/locked.swift 生成的加密样本，贯通实际解析进程、诊断、导出和本机外发记录。
use indexer::export::{Format, ZH};
use rabsou::{SearchRequest, SearchSpec, Session};
use std::{fs, process::ExitCode, sync::atomic::AtomicBool};

fn main() -> ExitCode {
    if let Some(code) = indexer::run_child() {
        return code;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("private-folder");
    let data = dir.path().join("data");
    fs::create_dir(&root).unwrap();
    fs::copy(
        std::env::args_os().nth(1).expect("请提供合成的加密样本"),
        root.join("private-test.pdf"),
    )
    .unwrap();
    fs::write(root.join("private-test.docx"), b"PK\x03\x04invalid").unwrap();
    fs::write(root.join("private-test.txt"), "private-body private-query").unwrap();
    fs::write(root.join("private-wrap.txt"), "private-\nquery").unwrap();
    store::Writer::create(&data).unwrap();
    indexer::save_project(
        &data,
        None,
        "private-project".into(),
        std::slice::from_ref(&root),
    )
    .unwrap();
    indexer::index(&data).unwrap();
    let session = Session::open(&data, 1, 0).unwrap();
    let req = SearchRequest {
        query_id: 1,
        spec: SearchSpec {
            text: "private-query".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    assert_eq!(session.search(&req).unwrap().len(), 1);
    for (suffix, code) in [
        ("test.pdf", "failed:password"),
        ("test.docx", "failed:corrupt"),
        ("test.txt", "matched"),
        ("wrap.txt", "line_break"),
    ] {
        let item = root.join(format!("private-{suffix}"));
        let issue = session
            .diagnose(1, &item, &req.spec, 10, &Default::default(), "test".into())
            .unwrap();
        assert_eq!(issue.code, code);
        let report = serde_json::to_string(&issue.report).unwrap();
        assert!(!report.contains("private-") && !report.contains(&*root.to_string_lossy()));
        println!("实际文件诊断={code} 报告无敏感标记");
    }
    let logs = || store::egress::list(&data, None).unwrap().len();
    assert_eq!(logs(), 0);
    for (format, ext) in [(Format::Csv, "csv"), (Format::Xlsx, "xlsx")] {
        let output = dir.path().join(format!("test.{ext}"));
        let total = session
            .export(1, &output, format, &ZH, &AtomicBool::new(false), |_, _| {})
            .unwrap();
        assert_eq!(total, 1);
        assert_eq!(logs(), 0);
    }
    println!("两种格式均已导出，外发记录=0");
    ExitCode::SUCCESS
}
