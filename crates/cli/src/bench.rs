// SPDX-License-Identifier: AGPL-3.0-only
//! 性能测试单独建库，只输出计数和时间。真实文件名、目录和正文均不进入报告。
pub mod scale;
use anyhow::{Result, ensure};
use search::{Engine, Flags, Progress};
use serde_json::{Value, json};
use std::{path::Path, process::ExitCode, sync::atomic::AtomicBool, time::Instant};

fn scratch(parent: Option<&Path>) -> Result<tempfile::TempDir> {
    let temp = if let Some(parent) = parent {
        std::fs::create_dir_all(parent)?;
        tempfile::tempdir_in(parent)?
    } else {
        tempfile::tempdir()?
    };
    Ok(temp)
}

fn measure(root: &Path, parent: Option<&Path>) -> Result<Value> {
    ensure!(root.is_dir(), "目录不可读");
    let temp = scratch(parent)?;
    let data = temp.path();
    let start = Instant::now();
    indexer::add_root(data, root)?;
    let report = indexer::index(data)?;
    ensure!(report.offline == 0, "目录不可读");
    let index_ms = start.elapsed().as_millis();
    let open = Instant::now();
    let reader = store::Reader::open(data)?;
    let files = indexer::files(&reader)?;
    let engine = Engine::from_snapshot(data, reader)?;
    let open_us = open.elapsed().as_micros();
    let mut queries = Vec::new();
    for (label, text, regex) in [
        ("phrase", "项目预算", false),
        ("short", "记录", false),
        ("common", "配置", false),
        ("regex", r"(?s)\A.", true),
    ] {
        let start = Instant::now();
        let query = search::parse(
            text,
            Flags {
                regex,
                ..Default::default()
            },
        )
        .map_err(anyhow::Error::msg)?;
        let filter = indexer::FileFilter::default();
        let selected = filter.select(&files);
        let mut first = None;
        let mut candidates = 0;
        let hits = engine.stream_files(&query, &selected, &AtomicBool::new(false), |event| {
            match event {
                Progress::Started { candidates: n } => candidates = n,
                Progress::Batch { hits, .. } if !hits.is_empty() && first.is_none() => {
                    first = Some(start.elapsed().as_micros());
                }
                _ => {}
            }
            true
        })?;
        let sorted = indexer::sort_hits(&files, &hits, Default::default())?;
        let total_us = start.elapsed().as_micros();
        let start = Instant::now();
        let mut facets = indexer::facets::Distribution::default();
        for (file, _) in &sorted {
            facets.add(file);
        }
        let summary = facets.snapshot();
        ensure!(
            summary.types.iter().map(|b| b.count).sum::<usize>() == sorted.len(),
            "分布计数不一致"
        );
        let facets_us = start.elapsed().as_micros();
        let mut exports = serde_json::Map::new();
        if label == "regex" {
            use indexer::export::{Export, Format, Row, ZH};
            let rows: Vec<_> = sorted
                .iter()
                .map(|(file, hit)| Row {
                    file,
                    hit: *hit,
                    offline: file.offline(),
                    approx: false,
                })
                .collect();
            let job = Export {
                rows: &rows,
                project: "测试",
                text,
                spec: "{}",
                labels: &ZH,
            };
            for (ext, format) in [("csv", Format::Csv), ("xlsx", Format::Xlsx)] {
                if format == Format::Xlsx && rows.len() > 1_048_575 {
                    continue;
                }
                let start = Instant::now();
                job.write(
                    &data.join(format!("bench.{ext}")),
                    format,
                    |row| {
                        Ok(if row.hit.count > 0 {
                            engine.snippet(&query, row.file.text_id.unwrap())?.text
                        } else {
                            query.name_snippet(&row.file.name).text
                        })
                    },
                    || false,
                    |_| {},
                )?;
                exports.insert(ext.into(), json!(start.elapsed().as_millis()));
            }
        }
        queries.push(
            json!({"case":label,"candidates":candidates,"matches":sorted.len(),
            "first_us":first,"total_us":total_us,"facets_us":facets_us,"export_ms":exports}),
        );
    }
    let bytes: u64 = files.iter().map(|f| f.size).sum();
    Ok(
        json!({"files": files.len(), "bytes":bytes, "indexed":report.indexed,
        "failed":report.failed, "parsed":report.parsed, "reused":report.reused,
        "index_ms":index_ms, "open_us":open_us, "queries":queries}),
    )
}

pub fn run(root: &Path, data: Option<&Path>, json: bool) -> ExitCode {
    let Ok(report) = measure(root, data) else {
        eprintln!("性能测试失败，请检查目录权限和临时空间");
        return ExitCode::FAILURE;
    };
    if json {
        println!("{report}");
    } else {
        println!(
            "文件={} 字节={} 已索引={} 未索引={} 首次建库毫秒={} 打开快照微秒={}",
            report["files"],
            report["bytes"],
            report["indexed"],
            report["failed"],
            report["index_ms"],
            report["open_us"]
        );
        for row in report["queries"].as_array().unwrap() {
            if let Some(csv) = row["export_ms"]["csv"].as_u64() {
                println!("导出毫秒 CSV={csv} XLSX={}", row["export_ms"]["xlsx"]);
            }
            let first = row["first_us"]
                .as_u64()
                .map_or_else(|| "无命中".to_owned(), |n| n.to_string());
            println!(
                "组别={} 候选={} 命中={} 首批微秒={first} 完成微秒={} 分布微秒={}",
                row["case"], row["candidates"], row["matches"], row["total_us"], row["facets_us"]
            );
        }
    }
    ExitCode::SUCCESS
}
