// SPDX-License-Identifier: AGPL-3.0-only
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use rabsou::{Hit, SearchRequest, Session, Status};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
    time::Instant,
};
use tauri::{Manager, State, ipc::Channel};

struct Desktop {
    start: Instant,
    ready: OnceLock<u64>,
    current: Mutex<Option<Arc<Session>>>,
    building: Mutex<()>,
}

impl Desktop {
    fn session(&self) -> Result<Arc<Session>, &'static str> {
        self.current.lock().unwrap().clone().ok_or("请先选择文件夹")
    }
}

#[tauri::command]
fn input_ready(state: State<'_, Desktop>) -> u64 {
    *state.ready.get_or_init(|| {
        let elapsed = state.start.elapsed().as_millis() as u64;
        println!("启动耗时 {elapsed} ms");
        elapsed
    })
}

#[tauri::command]
fn choose_folder() -> Result<Option<PathBuf>, &'static str> {
    #[cfg(target_os = "macos")]
    {
        use objc2::MainThreadMarker;
        use objc2_app_kit::{NSModalResponseOK, NSOpenPanel};
        use objc2_foundation::NSString;
        let main = MainThreadMarker::new().ok_or("无法打开文件夹选择窗口")?;
        let panel = NSOpenPanel::openPanel(main);
        panel.setCanChooseFiles(false);
        panel.setCanChooseDirectories(true);
        panel.setAllowsMultipleSelection(false);
        panel.setPrompt(Some(&NSString::from_str("建立索引")));
        if panel.runModal() != NSModalResponseOK {
            return Ok(None);
        }
        panel
            .URL()
            .and_then(|url| url.to_file_path())
            .map(Some)
            .ok_or("无法读取所选目录")
    }
    #[cfg(not(target_os = "macos"))]
    Err("请填写本机文件夹路径")
}

#[tauri::command]
async fn add_root(app: tauri::AppHandle, path: PathBuf) -> Result<Status, &'static str> {
    tauri::async_runtime::spawn_blocking(move || {
        let desktop = app.state::<Desktop>();
        let _guard = desktop.building.try_lock().map_err(|_| "正在建立索引")?;
        if !path.is_absolute() {
            return Err("请使用完整的文件夹路径");
        }
        let dir = app
            .path()
            .app_local_data_dir()
            .map_err(|_| "无法确定数据目录")?;
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder
            .recursive(true)
            .create(&dir)
            .map_err(|_| "无法创建应用数据目录，请检查权限")?;
        let generation = desktop.session().map_or(1, |s| s.status.generation + 1);
        let next = Session::build(&path, &dir, generation)?;
        let status = next.status.clone();
        let previous = desktop.current.lock().unwrap().replace(Arc::new(next));
        drop(previous);
        Ok(status)
    })
    .await
    .map_err(|_| "索引任务异常退出")?
}

#[derive(serde::Serialize)]
#[serde(
    tag = "event",
    content = "data",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
enum SearchEvent {
    Batch {
        hits: Vec<Hit>,
        verified: usize,
    },
    Done {
        total: usize,
        elapsed_ms: u64,
        order: Vec<usize>,
        scores: Vec<f64>,
    },
}

#[tauri::command]
async fn search(
    state: State<'_, Desktop>,
    req: SearchRequest,
    on_event: Channel<SearchEvent>,
) -> Result<(), &'static str> {
    let session = state.session()?;
    tauri::async_runtime::spawn_blocking(move || {
        let start = Instant::now();
        let hits = session.search(&req)?;
        let total = hits.len();
        let order = hits.iter().map(|hit| hit.file_id).collect();
        let scores = hits.iter().map(|hit| hit.score).collect();
        let mut hits = hits.into_iter();
        loop {
            let batch: Vec<_> = hits.by_ref().take(128).collect();
            if batch.is_empty() {
                break;
            }
            on_event
                .send(SearchEvent::Batch {
                    hits: batch,
                    verified: total - hits.len(),
                })
                .map_err(|_| "搜索已中断")?;
        }
        on_event
            .send(SearchEvent::Done {
                total,
                elapsed_ms: start.elapsed().as_millis() as u64,
                order,
                scores,
            })
            .map_err(|_| "搜索已中断")
    })
    .await
    .map_err(|_| "搜索任务异常退出")?
}

#[tauri::command]
fn open_file(
    state: State<'_, Desktop>,
    generation: u64,
    file_id: usize,
) -> Result<(), &'static str> {
    let session = state.session()?;
    if generation != session.status.generation {
        return Err("文件夹已切换，请重新搜索");
    }
    let path = session.file(file_id).ok_or("原文件已离线或已移动")?;
    #[cfg(target_os = "macos")]
    {
        use objc2_app_kit::NSWorkspace;
        use objc2_foundation::NSURL;
        let url = NSURL::from_file_path(path).ok_or("文件路径无效")?;
        if NSWorkspace::sharedWorkspace().openURL(&url) {
            return Ok(());
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = path;
    Err("无法打开原文件，请检查 PDF 阅读器")
}

fn main() -> std::process::ExitCode {
    let start = Instant::now();
    if let Some(code) = indexer::run_child() {
        return code;
    }
    tauri::Builder::default()
        .manage(Desktop {
            start,
            ready: OnceLock::new(),
            current: Mutex::default(),
            building: Mutex::new(()),
        })
        .invoke_handler(tauri::generate_handler![
            choose_folder,
            add_root,
            search,
            input_ready,
            open_file
        ])
        .build(tauri::generate_context!())
        .expect("应用启动失败")
        .run(|app, event| {
            if matches!(event, tauri::RunEvent::Exit) {
                app.state::<Desktop>().current.lock().unwrap().take();
            }
        });
    std::process::ExitCode::SUCCESS
}
