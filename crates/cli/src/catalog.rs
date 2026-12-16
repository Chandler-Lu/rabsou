// SPDX-License-Identifier: AGPL-3.0-only
use anyhow::Result;
use indexer::{Monitor, Report};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::PathBuf};
use store::Reader;

pub enum Operation {
    Add(PathBuf),
    List,
    Remove(i64),
    Index(bool),
    Status,
}

pub(super) fn default_dir() -> Result<PathBuf> {
    #[cfg(target_os = "macos")]
    let path = std::env::home_dir().map(|h| h.join("Library/Application Support"));
    #[cfg(not(target_os = "macos"))]
    let path = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    Ok(path
        .ok_or_else(|| anyhow::anyhow!("缺少数据目录"))?
        .join("io.github.chandler-lu.rabsou"))
}

fn show(report: &Report, json: bool) {
    if json {
        println!("{}", json!(report));
    } else {
        println!(
            "已索引={} 未索引={} 解析={} 复用={} 移除={} 不可读目录={}",
            report.indexed,
            report.failed,
            report.parsed,
            report.reused,
            report.removed,
            report.offline
        );
    }
}

pub fn run(op: Operation, dir: Option<PathBuf>, json: bool) -> Result<()> {
    let data = match dir {
        Some(p) => p,
        None => default_dir()?,
    };
    match op {
        Operation::Add(path) => {
            let id = indexer::add_root(&data, &path)?;
            if json {
                println!("{}", json!({"id":id}));
            } else {
                println!("文件夹编号={id}");
            }
        }
        Operation::List => {
            let rows: Vec<Value> = indexer::list_roots(&data)?
                .into_iter()
                .map(|root| {
                    let label = root.relative.rsplit('/').next().unwrap_or_default();
                    json!({"id":root.id,"folder":label,"excludes":root.excludes})
                })
                .collect();
            if json {
                println!("{}", json!(rows));
            } else {
                for row in rows {
                    println!("编号={} 文件夹={}", row["id"], row["folder"]);
                }
            }
        }
        Operation::Remove(id) => {
            indexer::remove_root(&data, id)?;
            if json {
                println!("{}", json!({"removed":id}));
            } else {
                println!("已移除文件夹编号={id}");
            }
        }
        Operation::Index(false) => show(&indexer::index(&data)?, json),
        Operation::Index(true) => {
            let mut monitor = Monitor::start(&data)?;
            loop {
                show(&monitor.next_report()?, json);
            }
        }
        Operation::Status => {
            let mut indexed = 0;
            let mut reasons = BTreeMap::<String, usize>::new();
            if data.join("main.db").try_exists()? {
                for file in Reader::open(&data)?.files()? {
                    if file.text_id.is_some() {
                        indexed += 1;
                    } else {
                        *reasons
                            .entry(file.reason.unwrap_or(file.status))
                            .or_default() += 1;
                    }
                }
            }
            let failed: usize = reasons.values().sum();
            if json {
                println!(
                    "{}",
                    json!({"indexed":indexed,"failed":failed,"reasons":reasons})
                );
            } else {
                println!("已索引={indexed} 未索引={failed}");
                for (code, n) in reasons {
                    println!("{code}={n}");
                }
            }
        }
    }
    Ok(())
}
