// SPDX-License-Identifier: AGPL-3.0-only
//! 规模基准直接生成规范文本和文件记录，使用正式写入器、三字索引和检索引擎。
use anyhow::{Result, ensure};
use search::{Engine, Flags, Input, Lattice, RankProgress};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
    sync::atomic::AtomicBool,
    time::Instant,
};

const ROUNDS: usize = 5;
const SEED: u64 = 88172645463325252;

fn markdown(dir: &Path, paths: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            markdown(&entry.path(), paths)?;
        } else if kind.is_file() && entry.path().extension().is_some_and(|s| s == "md") {
            paths.push(entry.path());
        }
    }
    Ok(())
}

fn source(root: Option<&Path>) -> Result<Vec<String>> {
    let Some(root) = root else { return Ok(vec![]) };
    let mut paths = vec![];
    markdown(root, &mut paths)?;
    paths.sort();
    ensure!(!paths.is_empty(), "缺少公开语料");
    paths
        .into_iter()
        .map(|p| Ok(fs::read_to_string(p)?.replace(['\r', '\0'], "")))
        .collect()
}

fn random(state: &mut u64, limit: usize) -> usize {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state as usize % limit
}

// 无语料时使用自写片段。关键词密度按种子抽样，重复次数随文档变化。
fn synthetic(i: usize, state: &mut u64) -> String {
    const TOPICS: [&str; 8] = [
        "数据分片",
        "服务发现",
        "任务队列",
        "访问控制",
        "资源监控",
        "接口测试",
        "日志采集",
        "存储卷",
    ];
    let mut body = format!("部署记录 {i:08}\n");
    for (per_mille, term) in [
        (4, "冗余"),
        (38, "负载均衡"),
        (108, "rollout"),
        (550, "节点"),
        (326, "配置"),
        (570, "set"),
        (100, "2026-12-26"),
        (14, "第二步"),
        (12, "NodePort"),
        (140, "pod 调度"),
        (40, "使用 Kubernetes"),
    ] {
        if random(state, 1000) < per_mille {
            for _ in 0..=random(state, 4) {
                body.push_str(term);
                body.push('\n');
            }
        }
    }
    let bytes = 1000 + random(state, 9300);
    while body.len() < bytes {
        let topic = TOPICS[random(state, TOPICS.len())];
        let next = TOPICS[random(state, TOPICS.len())];
        body.push_str(&format!(
            "{topic}检查第{}组实例的状态，记录{next}的延迟和可用容量。\n",
            random(state, 1000)
        ));
    }
    body
}

fn generate(data: &Path, root: Option<&Path>, count: usize) -> Result<u64> {
    let docs = source(root)?;
    let lines: Vec<_> = docs.iter().flat_map(|d| d.lines()).collect();
    ensure!(
        root.is_none() || lines.iter().any(|s| !s.trim().is_empty()),
        "语料为空"
    );
    let lengths: Vec<_> = docs.iter().map(|d| d.lines().count().max(1)).collect();
    let mut writer = store::Writer::create(data)?;
    let folder = store::catalog::register(data, "bench", "/", "合成资料", 1)?;
    let mut state = SEED;
    let mut bytes = 0u64;
    for start in (0..count).step_by(1000) {
        writer.transaction(|batch| {
            for i in start..count.min(start + 1000) {
                let body = if lines.is_empty() {
                    synthetic(i, &mut state)
                } else {
                    // 与参考程序 x10 保持相同的抽样顺序，按五行一组拼接。
                    let n = lengths[i % lengths.len()];
                    let mut s = String::new();
                    for pos in (0..n).step_by(5) {
                        let from = random(&mut state, lines.len());
                        for line in lines[from..].iter().take(5.min(n - pos)) {
                            s.push_str(line);
                            s.push('\n');
                        }
                    }
                    s
                };
                let mut input = Input::plain(&body);
                // 沿用 check_scale 的独立样本编号，保证短文重复时仍有 count 份正文。
                input.hash[..8].copy_from_slice(&(i as u64).to_le_bytes());
                let size = input.document.text.len();
                bytes += size as u64;
                let id = batch.put(input)?;
                let name = format!("项目部署和运行情况记录-{i:08}.md");
                let meta = store::catalog::FileMeta {
                    root: folder,
                    relative: format!("分组{:05}/{name}", i / 100),
                    size: size as i64,
                    mtime: i as i64,
                    ctime: i as i64,
                };
                batch.save_file(&meta, &name, Ok((id, false)), 0)?;
            }
            Ok(())
        })?;
    }
    ensure!(bytes > 0, "生成的语料为空");
    Ok(bytes)
}

#[cfg(target_os = "macos")]
use indexer::current_rss;

#[cfg(windows)]
fn current_rss() -> std::io::Result<u64> {
    use windows_sys::Win32::System::{
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        Threading::GetCurrentProcess,
    };
    let mut info = PROCESS_MEMORY_COUNTERS::default();
    // 调用只读当前进程，缓冲区与传入长度使用同一结构。
    let size = std::mem::size_of_val(&info) as u32;
    if unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut info, size) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(info.WorkingSetSize as u64)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn current_rss() -> std::io::Result<u64> {
    fs::read_to_string("/proc/self/status")?
        .lines()
        .find_map(|line| {
            line.strip_prefix("VmRSS:")?
                .split_whitespace()
                .next()?
                .parse::<u64>()
                .ok()
        })
        .map(|kb| kb * 1024)
        .ok_or(std::io::ErrorKind::InvalidData.into())
}

fn p95(values: &[u128]) -> u128 {
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    sorted[(sorted.len() * 95).div_ceil(100) - 1]
}

fn query_times(engine: &Engine, files: &[indexer::FileRecord]) -> Result<(Vec<Value>, u128)> {
    let selected = indexer::FileFilter::default().select(files);
    ensure!(
        files.iter().enumerate().all(|(i, f)| f.id == i as i64 + 1),
        "规模库编号不连续"
    );
    let mut rows = vec![];
    let mut ordinary = vec![];
    for (case, term) in [
        ("rare", "冗余"),
        ("balance", "负载均衡"),
        ("prefix", "rollou"),
        ("multi", "节点 配置"),
        ("common", "配置"),
        ("set", "set"),
        ("date", r"\d{4}-\d{2}-\d{2}"),
        ("step", "第[一二三四五]步"),
        ("case", "NodePort"),
        ("exclude", "pod 调度 -节点"),
    ] {
        let flags = Flags {
            regex: matches!(case, "date" | "step"),
            case: case == "case",
            ..Default::default()
        };
        let q = search::parse(term, flags).map_err(anyhow::Error::msg)?;
        let mut candidates = 0;
        let mut times = Vec::new();
        let mut ranked_times = Vec::new();
        let mut verified_when_ranked = 0;
        let mut expected = None;
        for _ in 0..ROUNDS {
            let start = Instant::now();
            let mut first = None;
            let hits = engine.ranked_files(
                &q,
                &selected,
                Default::default(),
                |hit| files[hit.id as usize - 1].rank(hit),
                &AtomicBool::new(false),
                |event| {
                    match event {
                        RankProgress::Started { candidates: n } => candidates = n,
                        RankProgress::Ranked { verified, .. } => {
                            first = Some(start.elapsed().as_micros());
                            verified_when_ranked = verified;
                        }
                        RankProgress::Batch { .. } => {}
                    }
                    true
                },
            )?;
            let total = start.elapsed().as_micros();
            times.push(total);
            if flags.regex {
                verified_when_ranked = candidates;
            }
            ranked_times.push(first.unwrap_or(total));
            if let Some(previous) = &expected {
                ensure!(previous == &hits, "重复查询结果不一致");
            } else {
                expected = Some(hits);
            }
        }
        if !flags.regex && !flags.case {
            ordinary.extend_from_slice(&ranked_times);
        }
        let matches = expected.unwrap().len();
        rows.push(
            json!({"case":case,"query":term,"candidates":candidates,"matches":matches,
            "ranked":matches.min(500),"ranked_p95_us":p95(&ranked_times),"ranked_us":ranked_times,"verified_at_rank":verified_when_ranked,"total_us":times}),
        );
    }
    Ok((rows, p95(&ordinary)))
}

fn measure(data: &Path) -> Result<Value> {
    let base = current_rss()?;
    let start = Instant::now();
    let engine = Engine::open(data)?;
    let open_us = start.elapsed().as_micros();
    let opened = current_rss()?;
    let files = indexer::files(&store::Reader::open(data)?)?;
    ensure!(
        engine.text_ids().count() == files.len(),
        "文件清单与原文数量不一致"
    );
    let loaded = current_rss()?;
    let lattice = Lattice::build(
        files.iter().map(|f| f.name.as_str()),
        &AtomicBool::new(false),
    )
    .ok_or_else(|| anyhow::anyhow!("拼音建表中断"))?;
    let resident = current_rss()?;
    std::hint::black_box((&files, &lattice));
    let (queries, ranked_p95_us) = query_times(&engine, &files)?;
    Ok(
        json!({"files":files.len(),"open_us":open_us,"memory_bytes":resident,
        "rss_bytes":{"base":base,"engine":opened,"files":loaded,"pinyin":resident},
        "queries":queries,"ranked_p95_us":ranked_p95_us}),
    )
}

// 用独立只读进程隔离建库时的临时缓冲区，退出后由父进程清理整个临时库。
pub fn probe() -> ExitCode {
    match measure(Path::new(".")) {
        Ok(v) => {
            println!("{v}");
            ExitCode::SUCCESS
        }
        Err(_) => ExitCode::FAILURE,
    }
}

fn benchmark(root: Option<&Path>, count: usize, parent: Option<&Path>) -> Result<Value> {
    let temp = super::scratch(parent)?;
    let data = temp.path();
    let start = Instant::now();
    let bytes = generate(data, root, count)?;
    let store_ms = start.elapsed().as_millis();
    let index = Instant::now();
    ensure!(search::synchronize(data)? == count, "索引条数不一致");
    let index_ms = index.elapsed().as_millis();
    let build_ms = start.elapsed().as_millis();
    let mut index_bytes = 0u64;
    for entry in fs::read_dir(data.join("index"))? {
        let meta = entry?.metadata()?;
        if meta.is_file() {
            index_bytes += meta.len();
        }
    }
    let child = Command::new(std::env::current_exe()?)
        .current_dir(data)
        .arg("--bench-probe")
        .output()?;
    ensure!(child.status.success(), "测量失败");
    let mut report: Value = serde_json::from_slice(&child.stdout)?;
    ensure!(report["files"] == count, "样本数不一致");
    report["source"] = json!(if root.is_some() {
        "markdown"
    } else {
        "synthetic"
    });
    report["bytes"] = json!(bytes);
    report["index_bytes"] = json!(index_bytes);
    report["index_ratio"] = json!(index_bytes as f64 / bytes as f64);
    report["store_ms"] = json!(store_ms);
    report["index_ms"] = json!(index_ms);
    report["build_ms"] = json!(build_ms);
    Ok(report)
}

pub fn run(root: Option<&Path>, count: usize, parent: Option<&Path>, json: bool) -> ExitCode {
    let Ok(report) = benchmark(root, count, parent) else {
        eprintln!("规模测试失败，请检查公开语料、临时空间和内存");
        return ExitCode::FAILURE;
    };
    if json {
        println!("{report}");
    } else {
        println!(
            "文件={} 正文字节={} 原文库毫秒={} 索引毫秒={} 建库毫秒={} 引擎打开微秒={}",
            report["files"],
            report["bytes"],
            report["store_ms"],
            report["index_ms"],
            report["build_ms"],
            report["open_us"]
        );
        println!(
            "索引字节={} 索引与正文之比={} 常驻字节={} 普通查询前500名P95微秒={}",
            report["index_bytes"],
            report["index_ratio"],
            report["memory_bytes"],
            report["ranked_p95_us"]
        );
        for row in report["queries"].as_array().unwrap() {
            println!(
                "查询={} 候选={} 命中={} 前500名P95微秒={} 五轮完成微秒={}",
                row["query"],
                row["candidates"],
                row["matches"],
                row["ranked_p95_us"],
                row["total_us"]
            );
        }
    }
    ExitCode::SUCCESS
}
