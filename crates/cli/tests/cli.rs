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
