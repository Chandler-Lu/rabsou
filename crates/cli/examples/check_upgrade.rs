// SPDX-License-Identifier: AGPL-3.0-only
//! 只调用正式的恢复入口，不扫描文件。输出待重试数、重放正文数。
use std::process::ExitCode;
fn main() -> ExitCode {
    if let Some(code) = indexer::run_child() {
        return code;
    }
    let Some(dir) = std::env::args_os().nth(1) else {
        return ExitCode::FAILURE;
    };
    match indexer::recover(std::path::Path::new(&dir)) {
        Ok((pending, replayed)) => {
            println!("{pending} {replayed}");
            ExitCode::SUCCESS
        }
        Err(_) => ExitCode::FAILURE,
    }
}
