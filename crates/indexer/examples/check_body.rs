// SPDX-License-Identifier: AGPL-3.0-only
//! 轮换开启与关闭图片识别，计时从通知扫描到收到第一份可查正文。
use indexer::{Monitor, MonitorEvent};
use std::{path::Path, process::ExitCode, time::Instant};

fn measure(root: &Path, term: &str, enabled: bool) -> u128 {
    let base = tempfile::tempdir().unwrap();
    let data = base.path();
    let id = indexer::add_root(data, root).unwrap();
    indexer::update_root(data, id, &[], None, Some(enabled)).unwrap();
    let start = Instant::now();
    let mut monitor = Monitor::start(data).unwrap();
    let _sender = monitor.take_sender().unwrap();
    loop {
        if let MonitorEvent::Snapshot(..) = monitor.next_event().unwrap() {
            let engine = search::Engine::open(data).unwrap();
            let q = search::parse(term, search::Flags::default()).unwrap();
            assert_eq!(engine.search(&q).unwrap().len(), 1);
            assert_eq!(
                store::Reader::open(data)
                    .unwrap()
                    .recognizing()
                    .unwrap()
                    .is_empty(),
                !enabled
            );
            return start.elapsed().as_micros();
        }
    }
}

fn main() -> ExitCode {
    if let Some(code) = indexer::run_child() {
        return code;
    }
    let dir = std::env::args_os().nth(1).unwrap();
    let mut times = [vec![], vec![]];
    for (file, term) in [("slides.pptx", "材料样品"), ("report.docx", "电池材料")] {
        let root = tempfile::tempdir().unwrap();
        std::fs::copy(Path::new(&dir).join(file), root.path().join(file)).unwrap();
        for turn in 0..12 {
            for mode in [turn % 2, 1 - turn % 2] {
                let t = measure(root.path(), term, mode == 1);
                if turn != 0 {
                    times[mode].push(t);
                }
            }
        }
        for row in &mut times {
            row.sort();
        }
        println!(
            "{file} 11次中位数 关闭={}us 开启={}us 变化={:.2}%",
            times[0][5],
            times[1][5],
            100. * times[1][5] as f64 / times[0][5] as f64 - 100.
        );
        assert!(times[1][5] * 10 <= times[0][5] * 11);
        for row in &mut times {
            row.clear();
        }
    }
    ExitCode::SUCCESS
}
