// SPDX-License-Identifier: AGPL-3.0-only
use serde_json::Value;
use std::{fs, process::Command};

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_rabsou-cli"))
}

#[test]
fn rejects_missing_duplicate_and_invalid_scales() {
    for args in [
        vec!["bench", "--scale"],
        vec!["bench", "--scale", "0"],
        vec!["bench", "--scale", "-2"],
        vec!["bench", "--scale", "2.5"],
        vec!["bench", "--scale", "2", "--scale", "4"],
        vec!["bench", "--scale", "2147483648"],
        vec!["status", "--scale", "1"],
    ] {
        let output = cli().args(args).output().unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
    }
}

#[test]
fn scale_is_repeatable_and_isolates_existing_data() {
    let dir = tempfile::tempdir().unwrap();
    let sentinel = dir.path().join("main.db");
    fs::write(&sentinel, b"untouched").unwrap();
    let run = || {
        let output = cli()
            .arg("--data")
            .arg(dir.path())
            .args(["bench", "--scale", "25", "--json"])
            .output()
            .unwrap();
        assert!(output.status.success());
        assert!(output.stderr.is_empty());
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(!text.contains(dir.path().to_str().unwrap()));
        let report: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(report["files"], 25);
        assert_eq!(report["source"], "synthetic");
        for key in [
            "index_bytes",
            "bytes",
            "open_us",
            "ranked_p95_us",
            "memory_bytes",
        ] {
            assert!(report[key].as_u64().unwrap() > 0);
        }
        let rows = report["queries"].as_array().unwrap();
        assert_eq!(rows.len(), 10);
        for r in rows {
            assert_eq!(r["total_us"].as_array().unwrap().len(), 5);
            let first = r["ranked_us"].as_array().unwrap();
            assert_eq!(first.len(), 5);
            for (i, t) in first.iter().enumerate() {
                assert!(t.as_u64().unwrap() <= r["total_us"][i].as_u64().unwrap());
            }
            assert!(r["candidates"].as_u64().unwrap() >= r["matches"].as_u64().unwrap());
        }
        let counts: Vec<_> = rows
            .iter()
            .map(|r| (r["candidates"].clone(), r["matches"].clone()))
            .collect();
        (report["bytes"].clone(), counts)
    };
    assert_eq!(run(), run());
    assert_eq!(fs::read(sentinel).unwrap(), b"untouched");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn markdown_is_sampled_without_exposing_source_or_merging_copies() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("private");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("private.md"), "secret 节点 配置").unwrap();
    let output = cli()
        .arg("bench")
        .arg(dir.path())
        .args(["--scale", "5", "--json"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(!text.contains("private") && !text.contains("secret"));
    let report: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(report["source"], "markdown");
    assert_eq!(report["queries"][3]["matches"], 5);
    assert_eq!(report["queries"][0]["matches"], 0);
}
