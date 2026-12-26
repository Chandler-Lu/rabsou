// SPDX-License-Identifier: AGPL-3.0-only
//! 用独立的合成文件夹计时，原文和文件名不进入输出。
use std::{fs, path::Path};

const FILES: usize = 100_000;
const BYTES: usize = 10_000;

fn generate(base: &Path) -> Result<(), Box<dyn std::error::Error>> {
    fs::create_dir(base)?;
    let root = base.join("files");
    fs::create_dir(&root)?;
    let paragraphs = [
        "仓库核对收货批次与入库时间，按数量统计每周库存。\n",
        "施工记录包含日期、工期、材料及各部门签字确认的信息。\n",
        "文档检索系统提供表格、演示文稿和纯文本的内容查询。\n",
        "按季度汇总各地区信息，复核工作安排和交付时间。\n",
    ];
    for part in 0..FILES / 1000 {
        fs::create_dir(root.join(part.to_string()))?;
        for i in part * 1000..(part + 1) * 1000 {
            let name = format!("记录-{i:06}.txt");
            let relative = format!("{part}/{name}");
            let mut body = format!("记录编号 {i:06}\n");
            if i % 5 == 0 {
                body += "项目预算和合同执行情况\n";
            }
            let mut seed = i as u32;
            while body.len() < BYTES {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                body.push_str(paragraphs[(seed >> 30) as usize]);
            }
            body.truncate(body.floor_char_boundary(BYTES - 1));
            body.push_str(&"x".repeat(BYTES - body.len()));
            fs::write(root.join(&relative), body.as_bytes())?;
        }
    }
    println!("文件={FILES} 独立正文={FILES} 正文字节={}", FILES * BYTES);
    Ok(())
}

use rabsou::{SearchEvent, SearchRequest, Session};
use std::{
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

fn measure(session: &Session, req: &SearchRequest, expected: usize) -> (Duration, Duration) {
    let (tx, rx) = mpsc::channel();
    let start = Instant::now();
    thread::scope(|scope| {
        let worker = scope.spawn(move || {
            let mut first = None;
            let mut candidates = 0;
            session.stream(req, |message| {
                let _ = serde_json::to_vec(&message).unwrap();
                match message {
                    SearchEvent::Started { candidates: n, .. } => {
                        candidates = n;
                        assert_eq!(n, expected);
                    }
                    SearchEvent::Batch { hits, verified } => {
                        assert!(hits.len() <= 50 && verified <= candidates);
                        if !hits.is_empty() && first.is_none() {
                            assert!(verified < candidates);
                            first = Some(start.elapsed());
                            tx.send(()).unwrap();
                        }
                    }
                    SearchEvent::Facets(_) => {}
                    _ => panic!("取消前查询意外结束"),
                }
                true
            });
            first.unwrap()
        });
        rx.recv().unwrap();
        thread::sleep(Duration::from_millis(5));
        let cancel = Instant::now();
        session.cancel(req.query_id);
        let first = worker.join().unwrap();
        (first, cancel.elapsed())
    })
}

fn main() -> std::process::ExitCode {
    if let Some(code) = indexer::run_child() {
        return code;
    }
    let path = std::path::PathBuf::from(std::env::args_os().nth(1).expect("请指定样本目录"));
    if !path.exists() && generate(&path).is_err() {
        panic!("生成样本失败");
    }
    if std::env::args_os().nth(2).as_deref() == Some(std::ffi::OsStr::new("--files-only")) {
        return std::process::ExitCode::SUCCESS;
    }
    let data = path.join("db");
    if !data.join("main.db").exists() {
        indexer::add_root(&data, &path.join("files")).unwrap();
        let start = Instant::now();
        let report = indexer::index(&data).unwrap();
        println!(
            "首次建索引毫秒={} 已索引={} 未索引={}",
            start.elapsed().as_millis(),
            report.indexed,
            report.failed
        );
    }
    let start = Instant::now();
    let session = Session::open(&data, 1, 0).unwrap();
    println!("打开快照毫秒={}", start.elapsed().as_millis());
    let mut monitor = indexer::Monitor::start(&data).unwrap();
    assert_eq!(monitor.next_report().unwrap().indexed, FILES);
    let idle = || {
        #[cfg(target_os = "macos")]
        {
            thread::sleep(Duration::from_millis(300));
            let [(main, a), (worker, b)] = monitor.memory_bytes().unwrap();
            println!(
                "常驻字节 会话={main} 监听={worker} 合计={} 物理内存 会话={a} 监听={b} 合计={}",
                main + worker,
                a + b
            );
        }
    };
    idle();
    assert_eq!(session.status.indexed, FILES);
    let mut id = 0;
    let mut passed = true;
    for (label, text, regex, expected) in [
        ("普通", "项目预算", false, FILES / 5),
        ("短词", "记录", false, FILES),
        ("正则", r"记录编号 [0-9]+", true, FILES),
        // 候选均以记录编号开头，仅最新一个符合，首批必须由定时器送出。
        ("稀疏正则", r"记录编号 (?:099999|\d{7})", true, FILES),
    ] {
        let mut first = Vec::new();
        let mut stop = Vec::new();
        for _ in 0..5 {
            id += 1;
            let req = SearchRequest {
                query_id: id,
                spec: rabsou::SearchSpec {
                    text: text.to_owned(),
                    regex,
                    ..Default::default()
                },
                ..Default::default()
            };
            let (a, b) = measure(&session, &req, expected);
            first.push(a.as_micros());
            stop.push(b.as_micros());
            passed &= a < Duration::from_millis(200) && b < Duration::from_millis(50);
        }
        println!("{label} 候选={expected} 首批微秒={first:?} 取消至退出微秒={stop:?}");
    }
    assert!(passed, "首批或取消超时");
    // 全程跑完一次，确认事件没有遗漏，批内无分数，完成后才能排序。
    let req = SearchRequest {
        query_id: id + 1,
        spec: rabsou::SearchSpec {
            text: "记录".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    let mut seen = vec![false; FILES];
    let mut batches = 0;
    let mut verified = 0;
    let mut finished = false;
    session.stream(&req,|event|{
        let _=serde_json::to_vec(&event).unwrap();
        match event {
            SearchEvent::Started {candidates,..}=>assert_eq!(candidates,FILES),
            SearchEvent::Batch{hits,verified:n}=>{
                assert!(n>=verified && n<=FILES && hits.len()<=50);
                verified=n;
                batches+=1;
                for hit in hits {
                    assert!(!hit.offline && hit.count>0 && hit.score==0.0);
                    let slot=&mut seen[hit.file_id as usize-1];
                    assert!(!*slot);
                    *slot=true;
                }
            }
            SearchEvent::Done{total,elapsed_ms,order,scores}=>{
                assert_eq!(total,FILES);
                assert!(seen.iter().all(|&found|found));
                assert_eq!(scores.len(),FILES);
                assert_eq!(order.len(),FILES);
                assert!(scores.iter().all(|s|*s>0.0));
                assert!(scores.windows(2).all(|s|s[0]>=s[1]));
                let sample=session.snippets(req.query_id,&order[..6]).unwrap();
                assert!(sample.iter().all(|sn|!sn.marks.is_empty()));
                finished=true;
                println!("累计核对={verified} 批次数={batches} 结果={total} 完成毫秒={elapsed_ms} 抽查摘要={}",sample.len());
            }
            SearchEvent::Approx{..}|SearchEvent::ApproxDone{..}=>panic!("未开启近似"),
            SearchEvent::Ranked{..}|SearchEvent::Counting{..}|SearchEvent::Facets(_)=>{},
            SearchEvent::Failed{..}=>panic!("全程搜索失败")
        }
        true
    });
    assert!(finished && verified == FILES);
    session.cancel(req.query_id);
    idle();
    thread::sleep(Duration::from_secs(10));
    idle();
    std::process::ExitCode::SUCCESS
}
