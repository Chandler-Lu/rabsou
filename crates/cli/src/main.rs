// SPDX-License-Identifier: AGPL-3.0-only
//! 命令行入口。参数错误和执行失败都不回显文件路径、查询或正文。
mod selftest;

use std::{ffi::OsString, path::PathBuf, process::ExitCode};

fn main() -> ExitCode {
    if let Some(code) = indexer::run_child() {
        return code;
    }
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args == ["--version"] {
        println!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    let Some(options) = Options::parse(args) else {
        eprintln!("用法：rabsou-cli [--data <目录>] [--json] selftest [--queries <正整数>]");
        return ExitCode::from(2);
    };
    match selftest::run(options.queries, options.data.as_deref()) {
        Ok(report) => {
            if options.json {
                println!("{report}");
            } else {
                println!(
                    "文档={} 查询={}（文本 {}，正则 {}） 有命中={} 跳过={} 不一致={}",
                    report["documents"],
                    report["queries"],
                    report["literal"],
                    report["regex"],
                    report["matched"],
                    report["skipped"],
                    report["mismatches"]
                );
            }
            if report["mismatches"] == 0 {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(_) => {
            eprintln!("自测失败，请检查数据目录和可用空间");
            ExitCode::FAILURE
        }
    }
}

struct Options {
    data: Option<PathBuf>,
    json: bool,
    queries: usize,
}

impl Options {
    fn parse(args: Vec<OsString>) -> Option<Self> {
        let mut args = args.into_iter();
        let (mut data, mut json, mut queries, mut command) = (None, false, None, false);
        while let Some(arg) = args.next() {
            match arg.to_str()? {
                "--data" if data.is_none() => data = Some(PathBuf::from(args.next()?)),
                "--json" if !json => json = true,
                "selftest" if !command => command = true,
                "--queries" if command && queries.is_none() => {
                    queries = Some(
                        args.next()?
                            .to_str()?
                            .parse::<std::num::NonZeroUsize>()
                            .ok()?
                            .get(),
                    );
                }
                _ => return None,
            }
        }
        command.then_some(Self {
            data,
            json,
            queries: queries.unwrap_or(1000),
        })
    }
}
