// SPDX-License-Identifier: AGPL-3.0-only
//! 用公开文档按参考程序的固定种子拼接十倍语料。两个版本复用同一份只读索引。
use anyhow::{Result, ensure};
use search::{Engine, Flags, Input, parse};
use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    time::Instant,
};

fn collect(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let item = entry?;
        if item.file_type()?.is_dir() {
            collect(&item.path(), out)?;
        } else if item.file_type()?.is_file() && item.path().extension().is_some_and(|e| e == "md")
        {
            out.push(item.path());
        }
    }
    Ok(())
}

fn generate(root: &Path, data: &Path) -> Result<()> {
    let mut files = vec![];
    collect(root, &mut files)?;
    files.sort();
    let docs: Vec<_> = files
        .into_iter()
        .filter_map(|p| fs::read_to_string(p).ok())
        .map(|s| s.replace(['\r', '\0'], ""))
        .collect();
    ensure!(docs.len() == 9734, "请使用参考程序指定的公开语料");
    let lines: Vec<_> = docs.iter().flat_map(|s| s.lines()).collect();
    let mut seed = 88172645463325252u64;
    let mut bytes = 0;
    let inputs = docs
        .iter()
        .cycle()
        .take(docs.len() * 10)
        .enumerate()
        .map(|(i, doc)| {
            let length = doc.lines().count().max(1);
            let mut body = String::new();
            for offset in (0..length).step_by(5) {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                for line in lines
                    .iter()
                    .skip(seed as usize % lines.len())
                    .take(5.min(length - offset))
                {
                    body.push_str(line);
                    body.push('\n');
                }
            }
            bytes += body.len();
            let mut input = Input::plain(&body);
            // 即使短文重复也要让每个样本独立计时。
            input.hash[..8].copy_from_slice(&(i as u64).to_le_bytes());
            input
        });
    Engine::build(data, inputs)?;
    println!("文档={} 字节={bytes}", docs.len() * 10);
    Ok(())
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let data = args.next().expect("请指定基准目录");
    if let Some(root) = args.next() {
        return generate(&root, &data);
    }
    let engine = Engine::open(&data)?;
    ensure!(engine.text_ids().count() == 97340, "十倍文档数错误");
    for (i, term) in [
        "冗余",
        "第[一二三四五]步",
        "负载均衡",
        "rollou",
        "NodePort",
        "配置",
        "set",
        r"\d{4}-\d{2}-\d{2}",
        "pod 调度 -节点",
        "\"使用Kubernetes\"",
    ]
    .iter()
    .enumerate()
    {
        let q = parse(
            term,
            Flags {
                case: i == 4,
                word: i == 6,
                regex: i == 1 || i == 7,
                name_only: false,
            },
        )
        .map_err(anyhow::Error::msg)?;
        let candidates = engine.candidates(&q)?.len();
        let warm = engine.search(&q)?;
        // 在计时区间外核对完整结果顺序、文件编号、命中次数和分数。
        let mut digest = DefaultHasher::new();
        for hit in &warm {
            (hit.id, hit.count, hit.name_hit, hit.score.to_bits()).hash(&mut digest);
        }
        eprintln!("{i} {}", digest.finish());
        let mut times = Vec::new();
        for _ in 0..5 {
            let start = Instant::now();
            let hits = engine.search(&q)?;
            times.push(start.elapsed().as_micros());
            ensure!(hits == warm, "同一索引重复检索不一致");
        }
        println!(
            "{i} {candidates} {} {} {}",
            warm.len(),
            warm.iter().map(|h| h.count).sum::<usize>(),
            times
                .iter()
                .map(u128::to_string)
                .collect::<Vec<_>>()
                .join(" ")
        );
    }
    Ok(())
}
