// SPDX-License-Identifier: AGPL-3.0-only
//! 通过合成索引状态逐项检查报告字段，路径和原文只出现在临时目录中。
use rabsou::{SearchSpec, Session};
use std::{fs, time::UNIX_EPOCH};

#[test]
fn diagnostic_steps_and_report_are_private() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    let root = temp.path().join("private-root");
    fs::create_dir(&root).unwrap();
    drop(store::Writer::create(&data).unwrap());
    indexer::save_project(
        &data,
        None,
        "private-project".into(),
        std::slice::from_ref(&root),
    )
    .unwrap();
    let id = indexer::list_roots(&data).unwrap()[0].id;
    indexer::update_excludes(&data, id, &["ignore/**".into()]).unwrap();
    let mut cases = vec![];
    let mut writer = store::Writer::open(&data).unwrap();
    writer
        .transaction(|tx| {
            for (i, reason) in [
                "password",
                "corrupt",
                "imagelimit",
                "ocr",
                "timeout",
                "crashed",
                "unsupported",
                "empty",
                "io",
                "deferred",
                "truncated",
                "pending_ocr",
                "garbled",
                "low_confidence",
                "matched",
            ]
            .into_iter()
            .enumerate()
            {
                let extension = match i {
                    0 => "pdf",
                    1 => "docx",
                    _ => "txt",
                };
                let name = format!("private-file-{i}.{extension}");
                let path = root.join(&name);
                let raw = format!("private-body-{i} private-query");
                fs::write(&path, &raw)?;
                let stat = path.metadata()?;
                let meta = store::catalog::FileMeta {
                    root: id,
                    relative: name.clone(),
                    size: stat.len() as i64,
                    mtime: stat.modified()?.duration_since(UNIX_EPOCH)?.as_millis() as i64,
                    ctime: 0,
                };
                let result = if i < 10 {
                    Err(reason)
                } else {
                    let bits = if i == 14 { 0 } else { 1 << (i - 10) };
                    let mut input = store::Input::plain(&raw);
                    input.document.partial = bits == 1;
                    Ok((tx.put_with_flags(input, bits)?, bits != 0))
                };
                tx.save_file(&meta, &name, result, 1)?;
                cases.push((
                    path,
                    if i < 9 {
                        format!("failed:{reason}")
                    } else {
                        reason.into()
                    },
                ));
            }
            Ok(())
        })
        .unwrap();
    drop(writer);
    search::synchronize(&data).unwrap();
    let session = Session::open(&data, 1, 0).unwrap();
    let mut spec = SearchSpec {
        text: "private-query".into(),
        ..Default::default()
    };
    let check = |path: &std::path::Path, code: &str, spec: &SearchSpec| {
        let d = session
            .diagnose(1, path, spec, 10, &Default::default(), "test".into())
            .unwrap();
        assert_eq!(d.code, code);
        let json = serde_json::to_string(&d.report).unwrap();
        assert!(
            !json.contains("private-")
                && !json.contains("ignore")
                && !json.contains(&*temp.path().to_string_lossy())
        );
    };
    for (path, code) in &cases {
        check(path, code, &spec);
    }
    check(&temp.path().join("other.txt"), "outside_project", &spec);
    for (item, code) in [
        (".hidden/test.txt", "excluded_builtin"),
        ("ignore/test.txt", "excluded_rule"),
        ("x.zzz", "unsupported_format"),
        ("x.txt", "not_scanned"),
    ] {
        check(&root.join(item), code, &spec);
    }
    let path = &cases.last().unwrap().0;
    spec.filter.exts = vec!["pdf".into()];
    check(path, "filtered_out", &spec);
    fs::write(path, "changed").unwrap();
    check(path, "stale", &spec);
}
