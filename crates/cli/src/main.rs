// SPDX-License-Identifier: AGPL-3.0-only
//! 命令行入口。参数错误和执行失败都不回显文件路径、查询或正文。
mod bench;
mod catalog;
mod health;
mod lookup;
mod samples;
use catalog::Operation;
use rabsou_cli::selftest;

use std::{ffi::OsString, path::PathBuf, process::ExitCode};

fn main() -> ExitCode {
    if let Some(code) = indexer::run_child() {
        return code;
    }
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args == ["--bench-probe"] {
        return bench::scale::probe();
    }
    if args == ["--version"] {
        println!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    let Some(options) = Options::parse(args) else {
        eprintln!(
            "用法：rabsou-cli [--data <目录>] [--json] (root add <目录> | root list | root remove <编号> | index [--watch] | status | check [--repair <项目列表>] [--confirm-main] [--report <文件>] | search <查询> [--regex] [--word] [--case] [--name-only] [--ext pdf,docx] [--root <编号>] [--since <日期>] [--until <日期>] [--sort default|score|size|mtime|type] [--asc] [--limit 50] | selftest [--queries <正整数>] | extract <文件> [--spans] | samples <目录> | bench <目录> | bench [<公开语料目录>] --scale <文件数>)"
        );
        return ExitCode::from(2);
    };
    let queries = match options.command {
        Command::Check(plan, output) => {
            return match health::run(options.data, options.json, plan, output) {
                Ok(true) => ExitCode::from(2),
                Ok(false) => ExitCode::SUCCESS,
                Err(_) => {
                    eprintln!(
                        "体检或修复未完成，请检查目录权限、写入锁和个人库备份。重建原文库须另加 --confirm-main"
                    );
                    ExitCode::FAILURE
                }
            };
        }
        Command::Catalog(op) => {
            return match catalog::run(op, options.data, options.json) {
                Ok(()) => ExitCode::SUCCESS,
                Err(_) => {
                    eprintln!("操作失败，请检查文件夹、数据目录权限和索引进程状态");
                    ExitCode::FAILURE
                }
            };
        }
        Command::Lookup(lookup) => {
            return lookup.run(options.data, options.json).unwrap_or_else(|_| {
                eprintln!("读取索引失败，请检查数据目录并确认已建立索引");
                ExitCode::FAILURE
            });
        }
        Command::Extract(path, spans) => return extract(path, spans, options.json),
        Command::Scale(root, count) => {
            return bench::scale::run(
                root.as_deref(),
                count,
                options.data.as_deref(),
                options.json,
            );
        }
        Command::Bench(root) => return bench::run(&root, options.data.as_deref(), options.json),
        Command::Samples(root) => return samples::run(&root, options.json),
        Command::Selftest(queries) => queries,
    };
    match selftest::run(queries, options.data.as_deref()) {
        Ok(report) => {
            if options.json {
                println!("{report}");
            } else {
                println!(
                    "文档={} 查询={}（文本 {}，正则 {}） 开关组合={}/16 仅文件名={} 名称与正文均有命中={} 有命中={} 跳过={} 不一致={}",
                    report["documents"],
                    report["queries"],
                    report["literal"],
                    report["regex"],
                    report["combinations"],
                    report["name_only"],
                    report["mixed"],
                    report["matched"],
                    report["skipped"],
                    report["mismatches"]
                );
                if let Some(extra) = report.get("extended") {
                    println!(
                        "近邻={} 合并查询={} 同义词={} 额外对照不一致={}",
                        extra["near"], extra["merged"], extra["synonyms"], extra["mismatches"]
                    );
                }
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

fn extract(path: PathBuf, spans: bool, json: bool) -> ExitCode {
    match indexer::extract_file(path) {
        Ok(file) => {
            let doc = file.document;
            if spans {
                println!("{}", serde_json::to_string(&doc).unwrap());
            } else if json {
                println!(
                    "{}",
                    serde_json::json!({"text": doc.text, "partial": doc.partial})
                );
            } else {
                print!("{}", doc.text);
            }
            ExitCode::SUCCESS
        }
        Err(reason) => {
            eprintln!(
                "提取失败（{}）",
                serde_json::to_value(reason).unwrap().as_str().unwrap()
            );
            ExitCode::FAILURE
        }
    }
}

enum Command {
    Lookup(Box<lookup::Lookup>),
    Extract(PathBuf, bool),
    Selftest(usize),
    Samples(PathBuf),
    Bench(PathBuf),
    Scale(Option<PathBuf>, usize),
    Catalog(Operation),
    Check(indexer::health::Repair, Option<PathBuf>),
}

struct Options {
    data: Option<PathBuf>,
    json: bool,
    command: Command,
}

impl Options {
    fn scale(value: OsString) -> Option<usize> {
        value
            .to_str()?
            .parse::<usize>()
            .ok()
            .filter(|n| (1..=i32::MAX as usize).contains(n))
    }

    fn parse(args: Vec<OsString>) -> Option<Self> {
        let mut args = args.into_iter();
        let (mut data, mut json, mut queries, mut command) = (None, false, None, None);
        while let Some(arg) = args.next() {
            match arg.to_str()? {
                "--data" if data.is_none() => data = Some(PathBuf::from(args.next()?)),
                "--json" if !json => json = true,
                "check" if command.is_none() => {
                    command = Some(Command::Check(Default::default(), None))
                }
                "--report" => {
                    let Some(Command::Check(_, target @ None)) = &mut command else {
                        return None;
                    };
                    *target = Some(PathBuf::from(args.next()?));
                }
                "--repair" => {
                    let Some(Command::Check(plan, _)) = &mut command else {
                        return None;
                    };
                    if !plan.selected.is_empty() {
                        return None;
                    }
                    for item in args.next()?.to_str()?.split(',') {
                        let parsed = serde_json::from_value(serde_json::json!(item)).ok()?;
                        if plan.selected.contains(&parsed) {
                            return None;
                        }
                        plan.selected.push(parsed);
                    }
                }
                "--confirm-main" => {
                    let Some(Command::Check(plan, _)) = &mut command else {
                        return None;
                    };
                    if plan.confirm_main
                        || !plan.selected.contains(&indexer::health::Item::Database)
                    {
                        return None;
                    }
                    plan.confirm_main = true;
                }
                "search" if command.is_none() => {
                    let text = args.next()?.into_string().ok()?;
                    if text.starts_with("--") || text.is_empty() {
                        return None;
                    }
                    let mut lookup = Box::<lookup::Lookup>::default();
                    lookup.text = text;
                    command = Some(Command::Lookup(lookup));
                }
                "root" if command.is_none() => {
                    let op = match args.next()?.to_str()? {
                        "add" => {
                            let path = args.next()?;
                            if path.is_empty() || path.to_string_lossy().starts_with("--") {
                                return None;
                            }
                            Operation::Add(path.into())
                        }
                        "list" => Operation::List,
                        "remove" => Operation::Remove(
                            args.next()?
                                .to_str()?
                                .parse::<i64>()
                                .ok()
                                .filter(|id| *id > 0)?,
                        ),
                        _ => return None,
                    };
                    command = Some(Command::Catalog(op));
                }
                "status" if command.is_none() => {
                    command = Some(Command::Catalog(Operation::Status))
                }
                "index" if command.is_none() => {
                    command = Some(Command::Catalog(Operation::Index(false)))
                }
                "--watch" if matches!(command, Some(Command::Catalog(Operation::Index(false)))) => {
                    command = Some(Command::Catalog(Operation::Index(true)))
                }
                "selftest" if command.is_none() => command = Some(Command::Selftest(2000)),
                "bench" if command.is_none() => {
                    let root = args.next()?;
                    if root == "--scale" {
                        command = Some(Command::Scale(None, Self::scale(args.next()?)?));
                    } else if root.is_empty() || root.to_string_lossy().starts_with("--") {
                        return None;
                    } else {
                        command = Some(Command::Bench(root.into()));
                    }
                }
                "--scale" => {
                    let Some(Command::Bench(root)) = command.take() else {
                        return None;
                    };
                    command = Some(Command::Scale(Some(root), Self::scale(args.next()?)?));
                }
                "samples" | "extract" if command.is_none() => {
                    let path = args.next()?;
                    if path.is_empty() || path.to_string_lossy().starts_with("--") {
                        return None;
                    }
                    command = Some(if arg == "extract" {
                        Command::Extract(path.into(), false)
                    } else {
                        Command::Samples(path.into())
                    });
                }
                "--spans" => {
                    let Some(Command::Extract(_, spans @ false)) = &mut command else {
                        return None;
                    };
                    *spans = true;
                }
                "--queries"
                    if matches!(command, Some(Command::Selftest(_))) && queries.is_none() =>
                {
                    queries = Some(
                        args.next()?
                            .to_str()?
                            .parse::<std::num::NonZeroUsize>()
                            .ok()?
                            .get(),
                    );
                }
                key => {
                    let Some(Command::Lookup(search)) = &mut command else {
                        return None;
                    };
                    search.option(key, &mut args)?;
                }
            }
        }
        Some(Self {
            data,
            json,
            command: queries.map(Command::Selftest).or(command)?,
        })
    }
}
