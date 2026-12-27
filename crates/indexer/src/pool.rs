// SPDX-License-Identifier: AGPL-3.0-only
use super::{Failure, Formats, Kind, Outcome, PageRequest, Process, RenderedPage};
use std::{
    io,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

pub struct Pool {
    pub timeout: Duration,
    pub memory_bytes: u64,
    pub slots: usize,
}

impl Default for Pool {
    fn default() -> Self {
        let cpus = thread::available_parallelism().map_or(1, usize::from);
        Self {
            timeout: Duration::from_secs(60),
            memory_bytes: 1024 * 1024 * 1024,
            slots: cpus.saturating_sub(2).clamp(1, 4),
        }
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn resident_bytes(pid: u32) -> io::Result<u64> {
    use std::mem::{MaybeUninit, size_of};
    let mut info = MaybeUninit::<libc::proc_taskinfo>::uninit();
    let size = size_of::<libc::proc_taskinfo>() as i32;
    // 内核只写入这一个结构体，收到完整长度才读取内容。
    let bytes = unsafe {
        libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDTASKINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if bytes != size {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { info.assume_init() }.pti_resident_size)
}

impl Pool {
    /// 每个调度线程独占一个解析子进程。进程返回前不派发下一个文件。
    pub fn run(
        &self,
        paths: &[PathBuf],
        accept: impl Fn(Outcome) -> io::Result<()> + Sync,
    ) -> io::Result<()> {
        self.run_cancellable(paths, &AtomicBool::new(false), accept)
    }

    pub fn run_cancellable(
        &self,
        paths: &[PathBuf],
        stop: &AtomicBool,
        accept: impl Fn(Outcome) -> io::Result<()> + Sync,
    ) -> io::Result<()> {
        self.run_with_formats(paths, &Formats::default(), stop, accept)
    }

    pub fn run_with_formats(
        &self,
        paths: &[PathBuf],
        formats: &Formats,
        stop: &AtomicBool,
        accept: impl Fn(Outcome) -> io::Result<()> + Sync,
    ) -> io::Result<()> {
        self.run_tracked(paths, formats, stop, |_| true, |_| (), accept)
    }

    pub(crate) fn run_tracked<G>(
        &self,
        paths: &[PathBuf],
        formats: &Formats,
        stop: &AtomicBool,
        collect_pictures: impl Fn(usize) -> bool + Sync,
        start: impl Fn(usize) -> G + Sync,
        accept: impl Fn(Outcome) -> io::Result<()> + Sync,
    ) -> io::Result<()> {
        let next = AtomicUsize::new(0);
        thread::scope(|scope| {
            let mut handles = Vec::new();
            for _ in 0..self.slots.clamp(1, 4).min(paths.len()) {
                handles.push(scope.spawn(|| {
                    let mut child = None;
                    while !stop.load(Ordering::Relaxed) {
                        let id = next.fetch_add(1, Ordering::Relaxed);
                        let Some(path) = paths.get(id) else {
                            break;
                        };
                        let _current = start(id);
                        let mut attempts = 0;
                        let result = loop {
                            attempts += 1;
                            if child.is_none() {
                                child = Some(Process::start("--parser")?);
                            }
                            let process = child.as_mut().unwrap();
                            let result = match formats.target(path) {
                                Some("ignore") => Err(Failure::Unsupported),
                                None if collect_pictures(id) => self.exchange(process, path, stop),
                                target => self.exchange(
                                    process,
                                    &(path, target, collect_pictures(id)),
                                    stop,
                                ),
                            };
                            if stop.load(Ordering::Relaxed) {
                                return Ok(());
                            }
                            if matches!(result, Err(Failure::Timeout | Failure::Crashed)) {
                                child = None;
                                if attempts < 2 {
                                    continue;
                                }
                            }
                            break result;
                        };
                        accept(Outcome {
                            id,
                            attempts,
                            result,
                        })?;
                    }
                    Ok::<_, io::Error>(())
                }));
            }
            for handle in handles {
                handle.join().map_err(|_| io::Error::other("调度失败"))??;
            }
            Ok(())
        })
    }

    pub(super) fn exchange<I: serde::Serialize + Sync, O: serde::de::DeserializeOwned + Send>(
        &self,
        child: &mut Process,
        request: &I,
        stop: &AtomicBool,
    ) -> Result<O, Failure> {
        self.exchange_stream(child, Some(request), stop)
    }

    pub(super) fn exchange_stream<
        I: serde::Serialize + Sync + ?Sized,
        O: serde::de::DeserializeOwned + Send,
    >(
        &self,
        child: &mut Process,
        request: Option<&I>,
        stop: &AtomicBool,
    ) -> Result<O, Failure> {
        self.supervise(child, stop, |input, output| {
            if let Some(request) = request {
                ipc::send(input, &request)?;
            }
            ipc::receive(output)
        })
    }

    pub(super) fn supervise<O: Send>(
        &self,
        child: &mut Process,
        stop: &AtomicBool,
        exchange: impl FnOnce(
            &mut std::process::ChildStdin,
            &mut std::process::ChildStdout,
        ) -> io::Result<Result<O, Failure>>
        + Send,
    ) -> Result<O, Failure> {
        let mut input = child.0.stdin.take().unwrap();
        let mut output = child.0.stdout.take().unwrap();
        let start = Instant::now();
        // 监督线程不能阻塞在管道读写上。超时后先结束进程，读写端随即收到 EOF。
        let (tx, rx) = mpsc::sync_channel(1);
        let result = thread::scope(|scope| {
            scope.spawn(|| {
                let reply = exchange(&mut input, &mut output);
                let _ = tx.send(reply);
            });
            loop {
                let remaining = self.timeout.saturating_sub(start.elapsed());
                if stop.load(Ordering::Relaxed) || remaining.is_zero() {
                    let _ = child.0.kill();
                    return Err(Failure::Timeout);
                }
                #[cfg(target_os = "macos")]
                if !matches!(resident_bytes(child.0.id()), Ok(bytes) if bytes <= self.memory_bytes)
                {
                    let _ = child.0.kill();
                    return Err(Failure::Crashed);
                }
                match rx.recv_timeout(remaining.min(Duration::from_millis(10))) {
                    Ok(Ok(reply)) => return reply,
                    Ok(Err(_)) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                        return Err(Failure::Crashed);
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
            }
        });
        child.0.stdin = Some(input);
        child.0.stdout = Some(output);
        result
    }
}

/// 页面请求串行复用独立解析器，与索引共用超时、内存监督和崩溃重试。
#[derive(Default)]
pub struct PageRenderer(Option<Process>, Option<PathBuf>);

impl PageRenderer {
    pub fn with_program(path: PathBuf) -> Self {
        Self(None, Some(path))
    }

    pub fn render(&mut self, request: &PageRequest) -> Result<RenderedPage, Failure> {
        self.render_as(request, Kind::for_path(&request.path).unwrap_or(Kind::Pdf))
    }

    pub fn render_as(
        &mut self,
        request: &PageRequest,
        kind: Kind,
    ) -> Result<RenderedPage, Failure> {
        if request.picture.is_none() && !matches!(kind, Kind::Image | Kind::Pdf | Kind::Iwork) {
            return Err(Failure::Unsupported);
        }
        self.request(&(request, kind == Kind::Image || request.picture.is_some()))
    }

    pub fn inspect(&mut self, request: &PageRequest) -> Result<Option<[u8; 32]>, Failure> {
        self.request(request)
    }

    fn request<I: serde::Serialize + Sync, O: serde::de::DeserializeOwned + Send>(
        &mut self,
        request: &I,
    ) -> Result<O, Failure> {
        let pool = Pool::default();
        for attempt in 0..2 {
            if self.0.is_none() {
                self.0 = Some(
                    match &self.1 {
                        Some(path) => Process::start_with("--parser", path),
                        None => Process::start("--parser"),
                    }
                    .map_err(|_| Failure::Io)?,
                );
            }
            let result = pool.exchange(self.0.as_mut().unwrap(), request, &AtomicBool::new(false));
            if matches!(result, Err(Failure::Crashed | Failure::Timeout)) {
                self.0 = None;
                if attempt == 0 {
                    continue;
                }
            }
            return result;
        }
        unreachable!()
    }
}
