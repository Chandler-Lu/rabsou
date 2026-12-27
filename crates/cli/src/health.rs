// SPDX-License-Identifier: AGPL-3.0-only
use anyhow::{Result, ensure};
use indexer::health::{self, Repair, Status};
use std::{path::PathBuf, sync::Arc};

pub fn run(
    data: Option<PathBuf>,
    json: bool,
    plan: Repair,
    output: Option<PathBuf>,
) -> Result<bool> {
    let dir = match data {
        Some(path) => path,
        None => rabsou_cli::default_dir()?,
    };
    let mut report = health::inspect(&dir, &Arc::default())?;
    if !plan.selected.is_empty() {
        ensure!(
            plan.selected
                .iter()
                .all(|item| report.findings.iter().any(
                    |f| f.item == *item && matches!(f.status, Status::Cleanup | Status::Repair)
                )),
            "请只选择本次报告中的问题"
        );
        ensure!(health::repair(&dir, plan)?, "修复未完成");
        report = health::inspect(&dir, &Arc::default())?;
    }
    let issues = report.issues();
    if let Some(file) = output {
        use std::io::Write;
        let bytes = serde_json::to_vec_pretty(&report)?;
        std::fs::File::create_new(file)?.write_all(&bytes)?;
    }
    if json {
        println!("{}", serde_json::to_string(&report)?);
    } else {
        for row in report.findings {
            let group = match row.status {
                Status::Normal => "正常",
                Status::Repair => "需要修复",
                Status::Cleanup => "可清理",
                Status::Skipped => "未检查",
            };
            println!(
                "{} {} 数量={} 可释放={}字节 约{}秒 重读原文件={}",
                group,
                serde_json::to_value(row.item)?.as_str().unwrap_or_default(),
                row.count,
                row.bytes,
                row.seconds,
                if row.reread { "是" } else { "否" }
            );
        }
        let [added, changed, missing, offline] = report.changes;
        println!(
            "新增={added} 修改={changed} 消失={missing} 跳过目录={offline} 整理需要={}字节",
            report.vacuum_space
        );
        if !report.broken.is_empty() {
            println!(
                "异常数据库={} 个人库可恢复={}",
                serde_json::to_string(&report.broken)?,
                report.backup
            );
        }
    }
    Ok(issues)
}
