// SPDX-License-Identifier: AGPL-3.0-only
//! 使用真实监听子进程，在修复的暂存目录创建后强制结束，验证旧快照和重启后的查询。
#[path = "../../../tests/release/personal.rs"]
mod personal;
use indexer::{
    Control, Monitor, MonitorEvent,
    health::{Item, Repair},
};
use std::{
    fs,
    process::ExitCode,
    sync::{Arc, atomic::AtomicBool},
    time::Duration,
};
use store as database;

fn main() -> ExitCode {
    if let Some(status) = indexer::run_child() {
        return status;
    }
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    let root = temp.path().join("root");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("test.txt"), "资料检索与正文样本\n".repeat(20_000)).unwrap();
    indexer::add_root(&data, &root).unwrap();
    indexer::index(&data).unwrap();
    let query = search::parse("正文", search::Flags::default()).unwrap();
    let old = search::Engine::open(&data).unwrap();
    let before = old.search(&query).unwrap();
    assert_eq!(before.len(), 1);
    let start = || {
        let mut monitor = Monitor::start(&data).unwrap();
        monitor.next_snapshot().unwrap();
        let mut sender = monitor.take_sender().unwrap();
        sender
            .send(Control::Repair(Repair {
                selected: vec![Item::Index],
                confirm_main: false,
            }))
            .unwrap();
        (monitor, sender)
    };
    let preserved = personal::seed(&data).unwrap();
    for delay in [0, 2, 4, 6, 8] {
        let (monitor, sender) = start();
        for _ in 0..5000 {
            if data.join("index-next/.rabsou-rebuild").is_file() {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(data.join("index-next/.rabsou-rebuild").is_file());
        std::thread::sleep(Duration::from_millis(delay));
        assert!(data.join("index-next/.rabsou-rebuild").is_file());
        drop(monitor);
        drop(sender);
        assert_eq!(personal::snapshot(&data).unwrap(), preserved);
        assert_eq!(before, old.search(&query).unwrap());
        assert_eq!(
            before,
            search::Engine::open(&data).unwrap().search(&query).unwrap()
        );
        let (mut monitor, _sender) = start();
        loop {
            if let MonitorEvent::Repaired(ok) = monitor.next_event().unwrap() {
                assert!(ok);
                break;
            }
        }
        assert_eq!(
            before,
            search::Engine::open(&data).unwrap().search(&query).unwrap()
        );
        assert_eq!(personal::snapshot(&data).unwrap(), preserved);
    }
    assert!(indexer::health::inspect(&data, &Arc::new(AtomicBool::new(true))).is_err());
    assert!(
        !indexer::health::inspect(&data, &Arc::default())
            .unwrap()
            .issues()
    );
    println!("修复中断=5 旧快照可查=5 个人数据差异=0 重启后命中差异=0 重新体检异常=0");
    ExitCode::SUCCESS
}
