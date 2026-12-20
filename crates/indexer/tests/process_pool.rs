// SPDX-License-Identifier: AGPL-3.0-only
//! 只在测试程序中模拟损坏、阻塞和异常退出，不在正式解析器中保留故障开关。
use indexer::{Extracted, Failure, Pool};
use std::{io, path::PathBuf, sync::Mutex, time::Duration};

fn fixture() -> io::Result<()> {
    let mut input = io::stdin().lock();
    loop {
        let path: PathBuf = ipc::receive(&mut input)?;
        let result = match path.to_str().unwrap() {
            "loop" => loop {
                std::hint::spin_loop();
            },
            "crash" => std::process::exit(1),
            "damaged" => Err(Failure::Corrupt),
            "large" => {
                let buf = vec![13u8; 64 * 1024 * 1024];
                std::thread::sleep(Duration::from_secs(3));
                std::hint::black_box(buf);
                unreachable!()
            }
            _ => Ok(Extracted {
                pictures: Vec::new(),
                skipped_pictures: 0,
                document: text::CanonicalText::from_lines("完成"),
                pages: vec![],
                joins: 0,
            }),
        };
        ipc::send(&mut io::stdout().lock(), &result)?;
    }
}

fn main() -> io::Result<()> {
    if std::env::args().nth(1).as_deref() == Some("--parser") {
        return fixture();
    }
    let defaults = Pool::default();
    assert_eq!(defaults.timeout, Duration::from_secs(60));
    assert_eq!(defaults.memory_bytes, 1 << 30);
    assert!((1..=4).contains(&defaults.slots));
    let config = Pool {
        slots: 2,
        timeout: Duration::from_millis(700),
        memory_bytes: 32 * 1024 * 1024,
    };
    let mut files: Vec<PathBuf> = ["normal", "loop", "ok", "crash", "ok2", "damaged", "ok3"]
        .into_iter()
        .map(Into::into)
        .collect();
    if cfg!(target_os = "macos") {
        files.push("large".into());
    }
    files.extend((0..16).map(|i| PathBuf::from(i.to_string())));
    let results = Mutex::new(Vec::new());
    config.run(&files, |out| {
        results.lock().unwrap().push(out);
        Ok(())
    })?;
    let mut results = results.into_inner().unwrap();
    results.sort_by_key(|o| o.id);
    assert_eq!(results.len(), files.len());
    for (i, out) in results.into_iter().enumerate() {
        assert_eq!(i, out.id);
        match files[i].to_str().unwrap() {
            "loop" => assert_eq!(
                (out.result.unwrap_err(), out.attempts),
                (Failure::Timeout, 2)
            ),
            "large" | "crash" => assert_eq!(
                (out.result.unwrap_err(), out.attempts),
                (Failure::Crashed, 2)
            ),
            "damaged" => assert_eq!(
                (out.result.unwrap_err(), out.attempts),
                (Failure::Corrupt, 1)
            ),
            _ => {
                assert_eq!(out.result.unwrap().document.text, "完成");
                assert_eq!(out.attempts, 1);
            }
        }
    }
    println!(
        "正常任务 20/20，死循环、崩溃、损坏文件均已隔离，内存监测={}",
        cfg!(target_os = "macos")
    );
    Ok(())
}
