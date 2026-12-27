// SPDX-License-Identifier: AGPL-3.0-only
//! 主进程只负责收发消息。索引进程调度解析器，解析器逐文件串行调用 PDFium。
mod archive;
#[cfg(windows)]
mod child_job;
mod formats;
pub use extract::BUILTINS;
pub use formats::{Formats, Unknown};
mod watch;
pub use watch::{Control, Controller, Monitor, MonitorEvent, ScanStatus, index};
mod external;
mod recognize;
mod scan;
pub use scan::{Report, exclusion, temporary_files, temporary_with_formats};
pub type Pages = Vec<Vec<text::OcrLine>>;
pub mod guide;
pub mod health;
pub mod migration;
mod roots;
mod volumes;
pub use roots::{
    add_root, document_path, document_unchanged, list_roots, remove_root, save_project,
    update_excludes, update_root,
};
pub mod export;
pub mod facets;
mod member;
pub use member::Member;
mod folder;
mod table;
pub use folder::{
    FileFilter, FileRecord, FolderScope, build_folder, files, find_file, search_files, sort_hits,
};
pub use table::{FileRow, FileTable};
mod pictures;
pub use pictures::PictureReader;
mod pool;
mod samples;
use extract::PdfParser;
pub use extract::{Extracted, Failure, GlyphBox, Kind, RenderedPage};
pub use pool::{PageRenderer, Pool};
#[cfg(target_os = "macos")]
pub fn current_rss() -> std::io::Result<u64> {
    pool::resident_bytes(std::process::id())
}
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

struct Process(Child, #[cfg(windows)] child_job::Job);

impl Process {
    fn start(role: &str) -> io::Result<Self> {
        Self::start_with(role, &std::env::current_exe()?)
    }

    fn start_with(role: &str, exe: &std::path::Path) -> io::Result<Self> {
        #[cfg(windows)]
        let job = child_job::Job::new()?;
        let child = Command::new(exe)
            .arg(role)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let process = Self(
            child,
            #[cfg(windows)]
            job,
        );
        // 子进程收到第一条请求才开始工作。绑定失败时由 Process::drop 回收。
        #[cfg(windows)]
        process.1.attach(&process.0)?;
        Ok(process)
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
    Repair(PathBuf, health::Repair),
    Index { data: PathBuf, watch: bool },
    WatchProjects(PathBuf, store::egress::Plan),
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
    let request = ipc::receive(&mut io::stdin().lock())?;
    match request {
        Request::Initialize(data) => {
            let _writer = store::Writer::create(&data).map_err(io::Error::other)?;
            search::synchronize(&data).map_err(io::Error::other)?;
            ipc::send(&mut io::stdout().lock(), &())
        }
        Request::Repair(data, plan) => {
            let repaired = health::apply(&data, &plan).and_then(|scan| {
                if scan {
                    watch::run(&data, watch::Mode::Repair)?;
                }
                Ok(())
            });
            ipc::send(&mut io::stdout().lock(), &repaired.is_ok())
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
        Request::WatchProjects(data, plan) => {
            watch::run(&data, watch::Mode::Projects(plan)).map_err(io::Error::other)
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

#[derive(Serialize, Deserialize)]
pub struct PageRequest {
    pub path: PathBuf,
    pub hash: Option<[u8; 32]>,
    pub page: u32,
    pub scale: f32,
    pub picture: Option<u32>,
    pub target: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ParseRequest {
    Extract(PathBuf),
    WithOptions(PathBuf, Option<String>, bool),
    Render(PageRequest, bool),
    Inspect(PageRequest),
    Pictures(PageRequest, u32, u32),
    Archive(archive::Job),
    Member(member::Request),
}

fn checked_file(request: &PageRequest) -> Result<std::fs::File, Failure> {
    use std::io::Seek;
    let mut file = std::fs::File::open(&request.path).map_err(|_| Failure::Io)?;
    if let Some(expected) = request.hash {
        let mut hash = blake3::Hasher::new();
        hash.update_reader(&mut file).map_err(|_| Failure::Io)?;
        if hash.finalize().as_bytes() != &expected {
            return Err(Failure::Io);
        }
        file.rewind().map_err(|_| Failure::Io)?;
    }
    Ok(file)
}

fn picture(request: &PageRequest) -> Result<std::sync::Arc<[u8]>, Failure> {
    let ext = request
        .target
        .as_deref()
        .or_else(|| request.path.extension()?.to_str())
        .ok_or(Failure::Unsupported)?;
    extract::picture_bytes(
        checked_file(request)?,
        &ext.to_ascii_lowercase(),
        request.picture.ok_or(Failure::Empty)?,
    )
}

fn render(
    parser: Option<&PdfParser>,
    request: PageRequest,
    image: bool,
) -> Result<RenderedPage, Failure> {
    if request.picture.is_some() {
        return extract::render_image(std::io::Cursor::new(picture(&request)?), 0);
    }
    if request
        .target
        .as_deref()
        .and_then(Kind::for_extension)
        .or_else(|| Kind::for_path(&request.path))
        == Some(Kind::Iwork)
    {
        if let Some(hash) = request.hash
            && scan::fingerprint(&request.path).ok() != Some(hash)
        {
            return Err(Failure::Io);
        }
        return extract::iwork::render(&request.path, parser, request.page, request.scale);
    }
    let file = checked_file(&request)?;
    if image {
        if request
            .target
            .as_deref()
            .or_else(|| request.path.extension()?.to_str())
            .is_some_and(extract::heif::matches)
        {
            return extract::heif::render(file, request.page);
        }
        return extract::render_image(file, request.page);
    }
    parser
        .ok_or(Failure::Unsupported)?
        .render(file, request.page, request.scale)
}

fn parser() -> io::Result<()> {
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let pdf = std::cell::OnceCell::new();
    loop {
        let load = || {
            library()
                .map_err(|_| Failure::Unsupported)
                .and_then(|lib| PdfParser::load(&lib))
        };
        let (path, target, collect_pictures) = match ipc::receive(&mut input)? {
            ParseRequest::Inspect(request) => {
                let result = picture(&request).and_then(|bytes| {
                    Ok(extract::useful_picture(&bytes)?.then(|| *blake3::hash(&bytes).as_bytes()))
                });
                ipc::send(&mut output, &result)?;
                continue;
            }
            ParseRequest::Pictures(request, start, end) => {
                pictures::respond(&request, start, end, &mut input, &mut output)?;
                continue;
            }
            ParseRequest::Member(job) => {
                job.respond(&mut output)?;
                continue;
            }
            ParseRequest::Archive(job) => {
                archive::handle(job, &mut input, &mut output, || {
                    pdf.get_or_init(load).as_ref().ok()
                })?;
                continue;
            }
            ParseRequest::Extract(path) => (path, None, true),
            ParseRequest::WithOptions(path, target, pictures) => (path, target, pictures),
            ParseRequest::Render(request, image) => {
                let parser = if image {
                    None
                } else {
                    pdf.get_or_init(load).as_ref().ok()
                };
                let result = render(parser, request, image);
                ipc::send(&mut output, &result)?;
                continue;
            }
        };
        let source = extract::Source::Path(&path);
        let target = target.as_deref();
        let parser = if matches!(source.kind(target), Some(Kind::Pdf | Kind::Iwork)) {
            pdf.get_or_init(load).as_ref().ok()
        } else {
            None
        };
        let result = source.extract_with_pictures(target, parser, collect_pictures);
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
