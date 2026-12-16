// SPDX-License-Identifier: AGPL-3.0-only
use serde_json::json;
use std::{path::Path, process::ExitCode};

pub fn run(root: &Path, json: bool) -> ExitCode {
    let Ok(rows) = indexer::samples(root) else {
        eprintln!("统计失败，请检查目录是否可读及索引进程是否可用");
        return ExitCode::FAILURE;
    };
    let mut reasons = std::collections::BTreeMap::<String, usize>::new();
    let (mut pages, mut no_text, mut garbled, mut joins, mut failed) = (0, 0, 0, 0, 0);
    for row in &rows {
        pages += row.pages;
        no_text += row.no_text;
        garbled += row.garbled;
        joins += row.joins;
        let reason = match row.failure {
            Some(code) => {
                failed += 1;
                let key = json!(code).as_str().unwrap().to_owned();
                *reasons.entry(key.clone()).or_default() += 1;
                key
            }
            None => "-".into(),
        };
        if !json {
            println!(
                "编号={} 页数={} 无文字页={} 乱码页={} 接回换行={} 失败原因={}",
                row.id, row.pages, row.no_text, row.garbled, row.joins, reason
            );
        }
    }
    if json {
        let report = json!({
            "files": rows, "total": rows.len(), "pages": pages,
            "no_text": no_text, "garbled": garbled, "joins": joins,
            "failed": failed, "reasons": reasons
        });
        println!("{report}");
    } else {
        println!(
            "文件={} 页数={pages} 无文字页={no_text} 乱码页={garbled} 接回换行={joins} 失败={failed}",
            rows.len()
        );
        for (code, count) in reasons {
            println!("{code}={count}");
        }
    }
    ExitCode::SUCCESS
}
