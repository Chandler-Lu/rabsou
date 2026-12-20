// SPDX-License-Identifier: AGPL-3.0-only
//! 模拟桌面退出时，索引监听线程还阻塞在读取消息的情况。
use std::{
    path::Path,
    process::{Command, ExitCode},
    time::{Duration, Instant},
};

fn main() -> ExitCode {
    if let Some(code) = indexer::run_child() {
        return code;
    }
    if !cfg!(any(windows, target_os = "macos")) {
        return ExitCode::SUCCESS;
    }
    if let Some(data) = std::env::var_os("RABSOU_TEST_PARENT_DATA") {
        let data = Path::new(&data);
        let mut monitor = indexer::Monitor::start(data).unwrap();
        monitor.next_report().unwrap();
        assert!(store::Writer::open(data).is_err());
        // 跳过 Monitor 的析构，覆盖主进程直接退出的路径。
        std::process::exit(0);
    }

    let data = tempfile::tempdir().unwrap();
    let status = Command::new(std::env::current_exe().unwrap())
        .env("RABSOU_TEST_PARENT_DATA", data.path())
        .status()
        .unwrap();
    assert!(status.success());
    let start = Instant::now();
    while store::Writer::open(data.path()).is_err() {
        assert!(start.elapsed() < Duration::from_secs(5), "索引写锁仍被占用");
        std::thread::sleep(Duration::from_millis(50));
    }
    println!("主进程退出后，索引写锁已释放");
    ExitCode::SUCCESS
}
