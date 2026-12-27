// SPDX-License-Identifier: AGPL-3.0-only
//! 每路持有自己的识别器，接手像素后立即开始识别。空闲时释放模型。
use std::{path::PathBuf, sync::mpsc, time::Duration};
use text::OcrLine;

pub(crate) fn layout(cores: usize, bytes: u64) -> (usize, usize) {
    let count = if bytes < 8 << 30 || cores < 4 {
        1
    } else if cores < 8 {
        2
    } else {
        3
    };
    (count, (cores.saturating_sub(2) / count).max(1))
}

#[cfg(target_os = "macos")]
fn memory() -> u64 {
    let mut bytes = 0u64;
    let mut len = size_of::<u64>();
    // hw.memsize 写入一个 64 位无符号数，读取失败时按低内存处理。
    unsafe {
        libc::sysctlbyname(
            c"hw.memsize".as_ptr(),
            (&mut bytes as *mut u64).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        );
    }
    bytes
}

#[cfg(windows)]
fn memory() -> u64 {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // 调用前设置结构体长度，系统填写物理内存总量。
    let mut info: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    info.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    unsafe {
        GlobalMemoryStatusEx(&mut info);
    }
    info.ullTotalPhys
}

#[cfg(not(any(windows, target_os = "macos")))]
fn memory() -> u64 {
    std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("MemTotal:"))?
                .split_whitespace()
                .nth(1)?
                .parse::<u64>()
                .ok()
        })
        .unwrap_or_default()
        * 1024
}

struct Work {
    image: ocr::RgbImage,
    engine: String,
    hash: [u8; 32],
}
pub(crate) struct Completed {
    lane: usize,
    pub hash: [u8; 32],
    pub lines: Option<Vec<OcrLine>>,
}

pub(crate) struct Lanes {
    workers: Vec<mpsc::SyncSender<Work>>,
    results: mpsc::Receiver<Completed>,
    available: Vec<usize>,
}

impl Lanes {
    pub fn new(data: PathBuf) -> Self {
        let (count, threads) = layout(
            std::thread::available_parallelism().map_or(1, usize::from),
            memory(),
        );
        let (tx, results) = mpsc::channel();
        let workers = (0..count)
            .map(|lane| {
                let (send, receive) = mpsc::sync_channel::<Work>(0);
                let tx = tx.clone();
                let data = data.clone();
                std::thread::spawn(move || {
                    let mut model = None;
                    loop {
                        let work = match receive.recv_timeout(Duration::from_secs(30)) {
                            Ok(item) => item,
                            Err(mpsc::RecvTimeoutError::Timeout) => {
                                model = None;
                                continue;
                            }
                            Err(_) => return,
                        };
                        let lines = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            if !matches!(&model, Some((id, _)) if id == &work.engine) {
                                model = Some((
                                    work.engine.clone(),
                                    local_models::recognizer_with_threads(
                                        &data,
                                        &work.engine,
                                        Some(threads),
                                    )
                                    .ok(),
                                ));
                            }
                            model.as_ref()?.1.as_ref()?.rgb(work.image).ok()
                        }))
                        .unwrap_or_default();
                        if tx
                            .send(Completed {
                                lane,
                                hash: work.hash,
                                lines,
                            })
                            .is_err()
                        {
                            return;
                        }
                    }
                });
                send
            })
            .collect();
        Self {
            workers,
            results,
            available: (0..count).collect(),
        }
    }

    pub fn full(&self) -> bool {
        self.available.is_empty()
    }
    pub fn submit(
        &mut self,
        hash: [u8; 32],
        engine: String,
        image: ocr::RgbImage,
    ) -> anyhow::Result<()> {
        let lane = self
            .available
            .pop()
            .ok_or_else(|| anyhow::anyhow!("识别任务已满"))?;
        self.workers[lane]
            .send(Work {
                image,
                engine,
                hash,
            })
            .map_err(|_| anyhow::anyhow!("识别任务中断"))
    }
    pub fn receive(&mut self) -> anyhow::Result<Completed> {
        let result = self.results.recv()?;
        self.available.push(result.lane);
        Ok(result)
    }
}

#[test]
fn recognition_budget_leaves_two_cores_when_possible() {
    for (cores, expected) in [
        (2, (1, 1)),
        (3, (1, 1)),
        (4, (2, 1)),
        (7, (2, 2)),
        (8, (3, 2)),
        (16, (3, 4)),
    ] {
        assert_eq!(layout(cores, 8 << 30), expected);
        assert_eq!(layout(cores, (8 << 30) - 1).0, 1);
    }
}
