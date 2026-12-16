// SPDX-License-Identifier: AGPL-3.0-only
//! 仅操作程序自建的临时库。在独立索引进程写入时随机结束它，再由正式恢复入口重启。
use anyhow::{Result, ensure};
use rabsou_cli::selftest;
use search::{Engine, Flags, Input, parse};
use std::{
    io::{Read, Write},
    path::Path,
    process::{Command, ExitCode, Stdio},
    time::Duration,
};
use store::{Reader, Writer};

const FILES: usize = 12;
const QUERIES: usize = 1000;

fn source(id: usize) -> String {
    format!("测试文档第{id}号，使用 Kubernetes 查询服务状态 😀 计量 K ſ Ｓ\n第３章 负载均衡")
}

fn signal() -> Result<()> {
    std::io::stdout().write_all(&[1])?;
    std::io::stdout().flush()?;
    Ok(())
}

// 测试进程使用生产代码的事务、压缩、索引更新。通知父进程后继续写，直到被强制结束。
fn mutate(stage: usize, round: usize) -> Result<()> {
    let dir = Path::new(".");
    let mut writer = Writer::open(dir)?;
    let mut signalled = false;
    for cycle in 0..100 {
        let original = Input::plain(&source(0));
        let old = Reader::open(dir)?.text_id(&original.hash, original.parser)?;
        writer.transaction(|batch| {
            ensure!(batch.delete(old)?, "测试原文不存在");
            if stage == 0 && !signalled {
                signal()?;
                signalled = true;
            }
            for id in 0..FILES {
                let mut doc = Input::plain(&source(id));
                doc.version = (round * 100 + cycle + 2) as u32;
                doc.document = text::CanonicalText::from_lines(&format!(
                    "{} 修订{}批{}次 第{id}项",
                    source(id),
                    round,
                    cycle
                ));
                batch.put(doc)?;
            }
            Ok(())
        })?;
        if stage == 1 && !signalled {
            signal()?;
            signalled = true;
        }
        search::synchronize(dir)?;
        if stage == 2 && !signalled {
            signal()?;
            signalled = true;
        }
    }
    anyhow::bail!("测试进程没有收到终止信号")
}

fn run(rounds: usize) -> Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path();
    drop(Engine::build(
        dir,
        (0..FILES).map(|i| Input::plain(&source(i))),
    )?);
    let mut random = 0x721d_24ac_b967_f109_u64;
    let mut replayed = 0;
    let mut checked = 0;
    let mut stages = [0; 3];
    for round in 0..rounds {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        let stage = (random % 3) as usize;
        stages[stage] += 1;
        let mut worker = Command::new(std::env::current_exe()?)
            .arg("--worker")
            .arg(stage.to_string())
            .arg(round.to_string())
            .current_dir(dir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()?;
        let mut ready = [0];
        let started = worker.stdout.take().unwrap().read_exact(&mut ready);
        if started.is_err() {
            let _ = worker.wait();
            anyhow::bail!("故障注入前索引进程已退出");
        }
        let max_delay = [400, 7000, 2500][stage];
        std::thread::sleep(Duration::from_micros((random >> 8) % max_delay));
        worker.kill()?;
        let status = worker.wait()?;
        ensure!(!status.success(), "未能终止写入进程");
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            ensure!(status.signal() == Some(9), "不是强制退出");
        }
        let (_, count) = indexer::recover(dir)?;
        replayed += usize::from(count > 0);
        let db = Reader::open(dir)?;
        let ids: Vec<_> = db.lengths()?.into_iter().map(|(id, _)| id).collect();
        ensure!(ids.len() == FILES, "事务未保持完整");
        let docs = ids
            .iter()
            .map(|&id| db.body(id))
            .collect::<Result<Vec<_>>>()?;
        let engine = Engine::open(dir)?;
        let query = parse(
            ".",
            Flags {
                regex: true,
                ..Default::default()
            },
        )
        .map_err(anyhow::Error::msg)?;
        ensure!(engine.candidates(&query)? == ids, "原文与索引编号不一致");
        let result = selftest::compare(&engine, &docs, QUERIES, random)?;
        ensure!(
            result["mismatches"] == 0 && result["matched"] != 0,
            "恢复后自测不一致"
        );
        checked += QUERIES;
        if (round + 1) % 10 == 0 || round + 1 == rounds {
            println!(
                "强制结束={} 重启自测通过={} 累计查询={checked} 不一致=0 需要补写={replayed}",
                round + 1,
                round + 1
            );
        }
    }
    if rounds >= 100 {
        ensure!(replayed > 0 && replayed < rounds, "需要覆盖回滚与重放");
    }
    println!(
        "随机计时起点 事务中={} 原文提交后={} 索引提交后={}",
        stages[0], stages[1], stages[2]
    );
    Ok(())
}

fn main() -> ExitCode {
    if let Some(code) = indexer::run_child() {
        return code;
    }
    let args: Vec<_> = std::env::args().skip(1).collect();
    let result = match args.as_slice() {
        [role, stage, round] if role == "--worker" => {
            mutate(stage.parse().unwrap(), round.parse().unwrap())
        }
        [] => run(100),
        [flag] if flag == "--quick" => run(3),
        _ => return ExitCode::from(2),
    };
    if result.is_err() {
        eprintln!("故障恢复检查失败");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
