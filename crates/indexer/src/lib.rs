// SPDX-License-Identifier: AGPL-3.0-only
//! 主进程只负责收发消息。索引进程调度解析器，解析器逐文件串行调用 PDFium。
mod folder;
pub use folder::{FileRecord, build_folder};
mod pool;
mod samples;
use extract::PdfParser;
pub use extract::{Extracted, Failure};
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
    Samples(PathBuf),
    Build { root: PathBuf, data: PathBuf },
}

fn run_job<T: serde::de::DeserializeOwned>(request: Request) -> io::Result<T> {
    let mut worker = Process::start("--worker")?;
    ipc::send(worker.0.stdin.as_mut().unwrap(), &request)?;
    drop(worker.0.stdin.take());
    let response = ipc::receive(worker.0.stdout.as_mut().unwrap())?;
    if !worker.0.wait()?.success() {
        return Err(io::ErrorKind::BrokenPipe.into());
    }
    Ok(response)
}

fn worker() -> io::Result<()> {
    match ipc::receive(&mut io::stdin().lock())? {
        Request::Build { root, data } => {
            let files = folder::build(&root, &data)?;
            ipc::send(&mut io::stdout().lock(), &files)
        }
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
        let result = if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
        {
            Err(Failure::Unsupported)
        } else if !path.is_file() {
            Err(Failure::Io)
        } else {
            let loaded = pdf.get_or_insert_with(|| {
                library()
                    .map_err(|_| Failure::Unsupported)
                    .and_then(|lib| PdfParser::load(&lib))
            });
            match loaded {
                Ok(parser) => parser.extract(&path),
                Err(reason) => Err(*reason),
            }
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
