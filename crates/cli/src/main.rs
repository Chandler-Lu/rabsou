// SPDX-License-Identifier: AGPL-3.0-only
//! 命令行入口。

use std::process::ExitCode;

fn main() -> ExitCode {
    match std::env::args_os().skip(1).collect::<Vec<_>>().as_slice() {
        [arg] if arg == "--version" => {
            println!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("用法：rabsou-cli --version");
            ExitCode::from(2)
        }
    }
}
