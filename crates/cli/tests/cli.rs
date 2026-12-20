// SPDX-License-Identifier: AGPL-3.0-only
use std::process::Command;

#[test]
fn reports_package_version() {
    let output = Command::new(env!("CARGO_BIN_EXE_rabsou-cli"))
        .arg("--version")
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(
        output.stdout,
        concat!("rabsou-cli ", env!("CARGO_PKG_VERSION"), "\n").as_bytes()
    );
    assert!(output.stderr.is_empty());
}

#[test]
fn invalid_arguments_return_two_without_echoing_input() {
    let output = Command::new(env!("CARGO_BIN_EXE_rabsou-cli"))
        .arg("unknown-argument")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert!(!String::from_utf8_lossy(&output.stderr).contains("unknown-argument"));
}

#[test]
fn selftest_json_is_isolated_and_reproducible() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.db");
    std::fs::write(&path, b"sentinel").unwrap();
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_rabsou-cli"))
            .arg("--data")
            .arg(dir.path())
            .args(["selftest", "--queries", "16", "--json"])
            .output()
            .unwrap()
    };
    let output = run();
    assert!(output.status.success());
    let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["queries"], 16);
    assert_eq!(result["combinations"], 16);
    assert_eq!(result["name_only"], 8);
    assert_eq!(result["coverage"], serde_json::json!(vec![1; 16]));
    assert!(result["mixed"].as_u64().unwrap() > 0);
    assert_eq!(result["mismatches"], 0);
    assert!(result["matched"].as_u64().unwrap() > 0);
    assert_eq!(output.stdout, run().stdout);
    assert_eq!(std::fs::read(&path).unwrap(), b"sentinel");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn rejects_invalid_sample_sizes() {
    for size in ["0", "-1", "invalid"] {
        let result = Command::new(env!("CARGO_BIN_EXE_rabsou-cli"))
            .args(["selftest", "--queries", size])
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(2));
    }
}

#[test]
fn samples_only_shares_numbers_and_reason_codes() {
    let dir = tempfile::tempdir().unwrap();
    let nested = dir.path().join("private-folder");
    std::fs::create_dir(&nested).unwrap();
    for path in [
        dir.path().join("private-file.PDF"),
        nested.join("private-file.pdf"),
        nested.join("skip.txt"),
    ] {
        std::fs::write(path, b"%PDF-invalid-private-body").unwrap();
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(dir.path(), nested.join("loop")).unwrap();
    for json in [true, false] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_rabsou-cli"));
        if json {
            cmd.arg("--json");
        }
        let result = cmd.arg("samples").arg(dir.path()).output().unwrap();
        assert!(result.status.success());
        assert!(result.stderr.is_empty());
        let output = String::from_utf8(result.stdout).unwrap();
        assert!(!output.contains("private-"));
        assert!(!output.contains(&*dir.path().to_string_lossy()));
        if json {
            let data: serde_json::Value = serde_json::from_str(&output).unwrap();
            assert_eq!(data["total"], 2);
            assert_eq!(data["failed"], 2);
            assert_eq!(data["pages"], 0);
            for (i, row) in data["files"].as_array().unwrap().iter().enumerate() {
                assert_eq!(row["id"], i + 1);
                assert_eq!(row.as_object().unwrap().len(), 6);
                assert!(matches!(
                    row["failure"].as_str(),
                    Some("corrupt" | "unsupported")
                ));
            }
        } else {
            assert!(output.contains("文件=2"));
            assert!(output.contains("失败=2"));
        }
    }
}

#[test]
fn samples_distinguishes_empty_missing_and_invalid_input() {
    let dir = tempfile::tempdir().unwrap();
    let cmd = || Command::new(env!("CARGO_BIN_EXE_rabsou-cli"));
    let empty = cmd()
        .arg("samples")
        .arg(dir.path())
        .arg("--json")
        .output()
        .unwrap();
    assert!(empty.status.success());
    let data: serde_json::Value = serde_json::from_slice(&empty.stdout).unwrap();
    assert_eq!(data["total"], 0);
    let missing = cmd()
        .arg("samples")
        .arg(dir.path().join("private-path"))
        .output()
        .unwrap();
    assert_eq!(missing.status.code(), Some(1));
    assert!(missing.stdout.is_empty());
    assert!(!String::from_utf8_lossy(&missing.stderr).contains("private"));
    for args in [
        vec!["samples"],
        vec!["samples", "--json"],
        vec!["samples", ".", "--queries", "2"],
    ] {
        assert_eq!(cmd().args(args).output().unwrap().status.code(), Some(2));
    }
}

#[test]
fn root_commands_keep_the_files_and_do_not_echo_absolute_paths() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("cache");
    let source = temp.path().join("samples");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("ignored.bin"), b"synthetic").unwrap();
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_rabsou-cli"))
            .arg("--data")
            .arg(&data)
            .arg("--json")
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success());
        assert!(output.stderr.is_empty());
        assert!(!String::from_utf8_lossy(&output.stdout).contains(temp.path().to_str().unwrap()));
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()
    };
    assert_eq!(run(&["root", "add", source.to_str().unwrap()])["id"], 1);
    assert_eq!(run(&["root", "list"])[0]["id"], 1);
    assert_eq!(run(&["index"])["parsed"], 0);
    assert_eq!(run(&["status"])["indexed"], 0);
    assert_eq!(run(&["root", "remove", "1"])["removed"], 1);
    assert!(source.join("ignored.bin").is_file());
    assert_eq!(run(&["root", "list"]), serde_json::json!([]));
}

#[test]
fn extract_preserves_original_lines_and_hides_paths_on_errors() {
    let temp = tempfile::tempdir().unwrap();
    let cmd = || Command::new(env!("CARGO_BIN_EXE_rabsou-cli"));
    let source = temp.path().join("sample.TXT");
    std::fs::write(&source, b"\xd6\xd0\xce\xc4\r\n\nnext").unwrap();
    let output = cmd()
        .arg("extract")
        .arg(&source)
        .arg("--spans")
        .output()
        .unwrap();
    assert!(output.status.success() && output.stderr.is_empty());
    let doc: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(doc["text"], "中文\nnext");
    assert_eq!(doc["spans"][2]["loc"]["Line"]["line"], 2);
    assert_eq!(doc["spans"][2]["start"], 7);
    assert_eq!(doc["partial"], false);
    let json = cmd()
        .args(["--json", "extract"])
        .arg(&source)
        .output()
        .unwrap();
    assert!(json.status.success());
    let short: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(short["text"], doc["text"]);
    assert!(short.get("spans").is_none());
    let text = cmd().arg("extract").arg(&source).output().unwrap();
    assert!(text.status.success());
    assert_eq!(text.stdout, "中文\nnext".as_bytes());
    for (ext, expected) in [("exe", "unsupported"), ("docx", "corrupt"), ("rs", "empty")] {
        let path = temp.path().join(format!("private.{ext}"));
        std::fs::write(&path, if ext == "rs" { " " } else { "private-body" }).unwrap();
        let error = cmd().arg("extract").arg(path).output().unwrap();
        assert_eq!(error.status.code(), Some(1));
        assert!(error.stdout.is_empty());
        let message = String::from_utf8_lossy(&error.stderr);
        assert!(message.contains(expected) && !message.contains("private"));
        assert!(!message.contains(temp.path().to_str().unwrap()));
    }
    for args in [
        vec!["extract"],
        vec!["extract", "--spans"],
        vec!["extract", "file", "--spans", "--spans"],
        vec!["status", "--spans"],
    ] {
        assert_eq!(cmd().args(args).output().unwrap().status.code(), Some(2));
    }
}

#[test]
fn mixed_index_shares_only_matching_parsers_and_cleans_up() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let source = dir.path().join("source");
    std::fs::create_dir(&source).unwrap();
    for ext in [
        "txt", "md", "csv", "json", "xml", "log", "rs", "docx", "doc", "bin",
    ] {
        std::fs::write(source.join(format!("sample.{ext}")), "合成数据").unwrap();
    }
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_rabsou-cli"))
            .arg("--data")
            .arg(&data)
            .arg("--json")
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success() && out.stderr.is_empty());
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    };
    run(&["root", "add", source.to_str().unwrap()]);
    let result = run(&["index"]);
    assert_eq!(result["indexed"], 7);
    assert_eq!(result["parsed"], 3);
    assert_eq!(result["reused"], 6);
    assert_eq!(run(&["status"])["reasons"]["corrupt"], 2);
    assert_eq!(run(&["index"])["parsed"], 0);
    std::fs::rename(source.join("sample.md"), source.join("sample.xlsx")).unwrap();
    let result = run(&["index"]);
    assert_eq!(result["indexed"], 6);
    assert_eq!(result["failed"], 3);
    assert_eq!(result["parsed"], 1);
    run(&["root", "remove", "1"]);
    run(&["index"]);
    assert!(
        store::Reader::open(&data)
            .unwrap()
            .lengths()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn search_combines_files_with_shared_bodies_and_filters() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("cache");
    let root = temp.path().join("synthetic");
    let nested = root.join("仅目录含此词");
    std::fs::create_dir_all(&nested).unwrap();
    for name in ["项目一.txt", "项目二.MD", "草案.txt"] {
        std::fs::write(nested.join(name), "上海 上海 中文set命令").unwrap();
    }
    std::fs::write(nested.join("未解析.docx"), b"invalid").unwrap();
    let cmd = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_rabsou-cli"))
            .arg("--data")
            .arg(&data)
            .arg("--json")
            .args(args)
            .output()
            .unwrap()
    };
    let run = |args: &[&str]| {
        let output = cmd(args);
        assert!(output.status.success() && output.stderr.is_empty());
        assert!(!String::from_utf8_lossy(&output.stdout).contains(temp.path().to_str().unwrap()));
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()
    };
    assert_eq!(run(&["root", "add", root.to_str().unwrap()])["id"], 1);
    assert_eq!(run(&["index"])["indexed"], 3);
    assert_eq!(run(&["search", "上海 NEAR/2 set"])["total"], 3);
    assert_eq!(run(&["search", "上海 NEAR/1 set"])["total"], 0);
    let q = run(&["search", "项目 上海 -草案", "--limit", "1"]);
    assert_eq!(q["total"], 2);
    assert_eq!(q["hits"].as_array().unwrap().len(), 1);
    assert_eq!(q["hits"][0]["count"], 2);
    assert_eq!(q["hits"][0]["nameHit"], true);
    let q = run(&[
        "search",
        "项目 上海",
        "--root",
        "1",
        "--ext",
        "md",
        "--since",
        "2000-02-29",
        "--until",
        "2099-12-31",
    ]);
    assert_eq!(q["total"], 1);
    assert_eq!(q["hits"][0]["name"], "项目二.MD");
    assert_eq!(
        run(&["search", "项目", "--until", "2000-01-01"])["total"],
        0
    );
    assert_eq!(run(&["search", "项目", "--root", "2"])["total"], 0);
    assert_eq!(run(&["search", "仅目录含此词"])["total"], 0);
    assert_eq!(run(&["search", "上海", "--name-only"])["total"], 0);
    assert_eq!(
        run(&["search", "项目?.txt", "--name-only", "--case", "--word"])["total"],
        1
    );
    assert_eq!(
        run(&[
            "search",
            r"^项目.\.MD$",
            "--name-only",
            "--word",
            "--case",
            "--regex"
        ])["total"],
        1
    );
    assert_eq!(run(&["search", "set", "--word", "--case"])["total"], 3);
    assert_eq!(run(&["search", "上海 -项目"])["total"], 1);
    assert_eq!(run(&["search", "项目 -上海"])["total"], 0);
    assert_eq!(run(&["search", "项目 -上海", "--name-only"])["total"], 2);
    let q = run(&["search", "*.docx", "--name-only"]);
    assert_eq!(q["total"], 1);
    assert_eq!(q["hits"][0]["count"], 0);
    assert_eq!(q["hits"][0]["nameHit"], true);

    for args in [
        vec!["search"],
        vec!["search", "--case"],
        vec!["search", "-private"],
        vec!["search", "private(", "--regex"],
        vec!["search", "private", "--word", "--word"],
        vec!["search", "private", "--root", "0"],
        vec!["search", "private", "--since", "2026-02-29"],
        vec![
            "search",
            "private",
            "--until",
            "2026-01-01",
            "--since",
            "2026-02-01",
        ],
        vec!["search", "private", "--limit", "0"],
        vec!["search", "private", "--ext", "md,"],
        vec!["search", "private", "--sort", "unknown"],
        vec!["search", "private", "--sort"],
        vec!["search", "private", "--sort", "type", "--sort", "score"],
        vec!["search", "private", "--asc", "--asc"],
        vec!["index", "--sort", "score"],
        vec!["index", "--name-only"],
    ] {
        let output = cmd(&args);
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(!error.contains("private") && !error.contains(temp.path().to_str().unwrap()));
    }
}

#[test]
fn bench_uses_fresh_data_and_prints_only_counters() {
    let dir = tempfile::tempdir().unwrap();
    let input = tempfile::tempdir().unwrap();
    let sentinel = dir.path().join("main.db");
    std::fs::write(&sentinel, b"untouched").unwrap();
    for name in ["private-a.txt", "private-b.txt"] {
        std::fs::write(input.path().join(name), "项目预算记录 secret").unwrap();
    }
    let output = Command::new(env!("CARGO_BIN_EXE_rabsou-cli"))
        .arg("bench")
        .arg(input.path())
        .arg("--data")
        .arg(dir.path())
        .arg("--json")
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(
        !text.contains("private")
            && !text.contains("secret")
            && !text.contains(input.path().to_str().unwrap())
    );
    let result: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(result["indexed"], 2);
    assert_eq!(result["parsed"], 1);
    assert_eq!(result["reused"], 1);
    assert_eq!(result["queries"][0]["matches"], 2);
    assert!(result["queries"][0]["first_us"].is_number());
    assert!(result["queries"][2]["first_us"].is_null());
    assert_eq!(std::fs::read(&sentinel).unwrap(), b"untouched");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}
