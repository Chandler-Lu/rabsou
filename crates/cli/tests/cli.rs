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
