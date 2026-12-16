// SPDX-License-Identifier: AGPL-3.0-only
//! 主进程只负责收发消息。索引进程调度解析器，解析器逐文件串行调用 PDFium。
mod watch;
pub use watch::{Monitor, ScanStatus, index};
mod scan;
pub use scan::Report;
mod roots;
pub use roots::{add_root, list_roots, remove_root, save_project, update_excludes};
mod folder;
pub use folder::{FileFilter, FileRecord, build_folder, files, find_file, search_files, sort_hits};
mod pool;
mod samples;
use extract::PdfParser;
pub use extract::{Extracted, Failure, Kind};
pub use pool::Pool;
pub use samples::{Sample, samples};
use serde::{Deserialize, Serialize};
use std::{
    io,
    path::PathBuf,
    process::{Child, Command, ExitCode, Stdio},
};

#[derive(Serialize, Deserialize)]
pub struct Outcome {
    pub id: usize,
    pub attempts: u8,
    pub result: Result<Extracted, Failure>,
}

struct Process(Child);

impl Process {
    fn start(role: &str) -> io::Result<Self> {
        let child = Command::new(std::env::current_exe()?)
            .arg(role)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        Ok(Self(child))
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[derive(Serialize, Deserialize)]
enum Request {
    Initialize(PathBuf),
    Samples(PathBuf),
    Extract(PathBuf),
    Recover(PathBuf),
    Index { data: PathBuf, watch: bool },
    WatchProjects(PathBuf),
}

fn run_job<T: serde::de::DeserializeOwned>(request: Request) -> io::Result<T> {
    let mut worker = Process::start("--worker")?;
    ipc::send(worker.0.stdin.as_mut().unwrap(), &request)?;
    drop(worker.0.stdin.take());
    let response = ipc::receive(worker.0.stdout.as_mut().unwrap());
    let status = worker.0.wait()?;
    if !status.success() {
        // 正常报错（如无目录权限）不重试。被信号结束的进程可以在同一库上重启。
        return Err(if status.code().is_none() {
            io::ErrorKind::BrokenPipe.into()
        } else {
            io::Error::other("索引进程无法完成任务")
        });
    }
    response
}

/// 在新索引进程内恢复原文和索引，返回退回队列的文件数和重放条数。
pub fn recover(data: &std::path::Path) -> io::Result<(usize, usize)> {
    run_job(Request::Recover(data.to_owned()))
}

fn restore(data: &std::path::Path) -> io::Result<(store::Writer, usize, usize)> {
    let mut writer = store::Writer::open(data).map_err(io::Error::other)?;
    let pending = writer.reset_interrupted().map_err(io::Error::other)?;
    let replayed = search::synchronize(data).map_err(io::Error::other)?;
    Ok((writer, pending, replayed))
}

fn initialize(data: &std::path::Path) -> io::Result<()> {
    run_job(Request::Initialize(data.to_owned()))
}

/// 单文件提取也走同一组子进程和超时限制，不创建索引库。
pub fn extract_file(path: PathBuf) -> Result<Extracted, Failure> {
    run_job(Request::Extract(path)).map_err(|_| Failure::Io)?
}

fn worker() -> io::Result<()> {
    match ipc::receive(&mut io::stdin().lock())? {
        Request::Initialize(data) => {
            let _writer = store::Writer::create(&data).map_err(io::Error::other)?;
            search::synchronize(&data).map_err(io::Error::other)?;
            ipc::send(&mut io::stdout().lock(), &())
        }
        Request::Recover(data) => {
            let (_writer, pending, replayed) = restore(&data)?;
            ipc::send(&mut io::stdout().lock(), &(pending, replayed))
        }
        Request::Index { data, watch } => {
            let mode = if watch {
                watch::Mode::Watch
            } else {
                watch::Mode::Once
            };
            watch::run(&data, mode).map_err(io::Error::other)
        }
        Request::WatchProjects(data) => {
            watch::run(&data, watch::Mode::Projects).map_err(io::Error::other)
        }
        Request::Extract(path) => Pool::default().run(&[path], |out| {
            ipc::send(&mut io::stdout().lock(), &out.result)
        }),
        Request::Samples(root) => {
            let rows = samples::collect(&root)?;
            ipc::send(&mut io::stdout().lock(), &rows)
        }
    }
}

fn library() -> io::Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let name = if cfg!(target_os = "macos") {
        "libpdfium.dylib"
    } else {
        "pdfium.dll"
    };
    let local = exe.with_file_name(name);
    if local.is_file() {
        return Ok(local);
    }
    #[cfg(target_os = "macos")]
    if let Some(contents) = exe.parent().and_then(std::path::Path::parent) {
        let bundled = contents.join("Resources").join(name);
        if bundled.is_file() {
            return Ok(bundled);
        }
    }
    Err(io::ErrorKind::NotFound.into())
}

fn parser() -> io::Result<()> {
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut pdf = None;
    loop {
        let path: PathBuf = ipc::receive(&mut input)?;
        let result = match Kind::for_path(&path) {
            None => Err(Failure::Unsupported),
            Some(_) if !path.is_file() => Err(Failure::Io),
            Some(Kind::Pdf) => {
                let loaded = pdf.get_or_insert_with(|| {
                    library()
                        .map_err(|_| Failure::Unsupported)
                        .and_then(|lib| PdfParser::load(&lib))
                });
                match loaded {
                    Ok(parser) => parser.extract(&path),
                    Err(reason) => Err(*reason),
                }
            }
            Some(kind) => extract::read_document(&path, kind),
        };
        ipc::send(&mut output, &result)?;
    }
}

#[cfg(target_os = "macos")]
fn watch_parent() {
    // 仅查询本进程的父进程号，无指针参数。即使解析调用阻塞也能处理父进程退出。
    let parent = unsafe { libc::getppid() };
    std::thread::spawn(move || {
        loop {
            if parent == 1 || unsafe { libc::getppid() } != parent {
                std::process::exit(1);
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    });
}

pub fn run_child() -> Option<ExitCode> {
    let mut args = std::env::args_os().skip(1);
    let role = args.next()?;
    if args.next().is_some() || (role != "--worker" && role != "--parser") {
        return None;
    }
    #[cfg(target_os = "macos")]
    watch_parent();
    let result = if role == "--worker" {
        worker()
    } else {
        parser()
    };
    Some(if result.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}
