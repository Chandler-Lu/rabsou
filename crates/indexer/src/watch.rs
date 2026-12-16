// SPDX-License-Identifier: AGPL-3.0-only
//! notify 提醒目录可能有变化。通知丢失时仍以目录比对为准，不依赖事件的到达顺序。
use super::{Process, Report, Request, run_job, scan::Scanner};
use anyhow::Result;
use notify::{RecursiveMode, Watcher};
use std::{
    io,
    path::Path,
    sync::mpsc,
    time::{Duration, Instant},
};

pub fn index(data: &Path) -> io::Result<Report> {
    let start = || {
        run_job(Request::Index {
            data: data.to_owned(),
            watch: false,
        })
    };
    match start() {
        Err(err) if err.kind() == io::ErrorKind::BrokenPipe => start(),
        result => result,
    }
}

pub struct Monitor(Process);

#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct ScanStatus {
    pub scanned: Vec<i64>,
    pub offline: Vec<i64>,
}

impl Monitor {
    pub fn start(data: &Path) -> io::Result<Self> {
        let mut process = Process::start("--worker")?;
        ipc::send(
            process.0.stdin.as_mut().unwrap(),
            &Request::WatchProjects(data.to_owned()),
        )?;
        drop(process.0.stdin.take());
        Ok(Self(process))
    }

    pub fn next_report(&mut self) -> io::Result<Report> {
        Ok(self.next_snapshot()?.0)
    }

    pub fn next_snapshot(&mut self) -> io::Result<(Report, ScanStatus)> {
        ipc::receive(self.0.0.stdout.as_mut().unwrap())
    }
}

fn notify_roots(
    scanner: &Scanner,
    data: &Path,
    tx: mpsc::SyncSender<()>,
) -> Option<notify::RecommendedWatcher> {
    let cache = data.to_owned();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if let Ok(event) = &event
            && !event.need_rescan()
            && (event.kind.is_access()
                || (!event.paths.is_empty() && event.paths.iter().all(|p| p.starts_with(&cache))))
        {
            return;
        }
        // 错误、丢失通知和普通变更都触发一次完整元数据比对，队列中最多放一个提醒。
        let _ = tx.try_send(());
    })
    .ok()?;
    for root in &scanner.roots {
        watcher
            .watch(&root.path()?, RecursiveMode::Recursive)
            .ok()?;
    }
    Some(watcher)
}

pub(crate) enum Mode {
    Once,
    Watch,
    Projects,
}

pub(crate) fn run(data: &Path, mode: Mode) -> Result<()> {
    let watch = !matches!(mode, Mode::Once);
    let mut writer = if data.join("main.db").try_exists()? {
        super::restore(data)?.0
    } else {
        store::Writer::create(data)?
    };
    let data = data.canonicalize()?;
    let mut scanner = Scanner::default();
    let (tx, rx) = mpsc::sync_channel(1);
    let mut watcher = None;
    let mut initial = true;
    loop {
        let previous = scanner.roots.clone();
        let report = scanner.scan(&data, &mut writer, initial)?;
        if watch && (initial || scanner.roots != previous) {
            watcher = notify_roots(&scanner, &data, tx.clone());
        }
        if let Some(mut report) = report {
            report.polling = watch && watcher.is_none();
            if matches!(mode, Mode::Projects) {
                let status = ScanStatus {
                    scanned: scanner.roots.iter().map(|r| r.id).collect(),
                    offline: scanner.offline.iter().copied().collect(),
                };
                ipc::send(&mut io::stdout().lock(), &(report, status))?;
            } else {
                ipc::send(&mut io::stdout().lock(), &report)?;
            }
        }
        if !watch {
            return Ok(());
        }
        initial = false;
        // 即使监听启动成功，定期核对也能发现静默丢事件和根目录配置变化。
        let interval = if watcher.is_none() {
            Duration::from_millis(650)
        } else {
            Duration::from_secs(2)
        };
        let wait = scanner.deadline().map_or(interval, |t| {
            t.saturating_duration_since(Instant::now()).min(interval)
        });
        if rx.recv_timeout(wait).is_ok() {
            std::thread::sleep(Duration::from_millis(60));
            let _ = rx.try_recv();
        }
    }
}
