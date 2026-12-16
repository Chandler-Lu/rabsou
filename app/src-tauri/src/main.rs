// SPDX-License-Identifier: AGPL-3.0-only
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use rabsou::{Hit, SearchRequest, Session, Status};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
    sync::{Arc, Mutex, OnceLock},
    time::Instant,
};
use tauri::{Manager, State, ipc::Channel};

struct Desktop {
    start: Instant,
    ready: OnceLock<u64>,
    current: Mutex<Option<Arc<Session>>>,
    updates: Mutex<Option<Channel<Update>>>,
    listening: AtomicBool,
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

#[derive(Clone, serde::Serialize)]
#[serde(tag = "event", content = "data", rename_all = "lowercase")]
enum Update {
    Ready(Status),
    Failed(&'static str),
}

fn data_dir(app: &tauri::AppHandle) -> Result<PathBuf, &'static str> {
    app.path()
        .app_local_data_dir()
        .map_err(|_| "无法确定数据目录")
}

fn publish(
    app: &tauri::AppHandle,
    dir: &std::path::Path,
    offline: usize,
) -> Result<(), &'static str> {
    let state = app.state::<Desktop>();
    let generation = state.session().map_or(1, |s| s.status.generation + 1);
    let session = Session::open(dir, generation, offline)?;
    let status = session.status.clone();
    let old = state.current.lock().unwrap().replace(Arc::new(session));
    drop(old);
    if let Some(channel) = state.updates.lock().unwrap().as_ref() {
        let _ = channel.send(Update::Ready(status));
    }
    Ok(())
}

#[tauri::command]
fn index_status(app: tauri::AppHandle, on_event: Channel<Update>) -> Result<(), &'static str> {
    let data = data_dir(&app)?;
    let state = app.state::<Desktop>();
    if let Ok(current) = state.session() {
        let _ = on_event.send(Update::Ready(current.status.clone()));
    }
    *state.updates.lock().unwrap() = Some(on_event);
    if state.listening.swap(true, Ordering::AcqRel) {
        return Ok(());
    }
    std::thread::spawn(move || {
        // 先打开上一份可读索引。检查变化和恢复只在子进程执行。
        if data.join("main.db").is_file() {
            let _ = publish(&app, &data, 0);
        }
        for _ in 0..2 {
            let Ok(mut monitor) = indexer::Monitor::start(&data) else {
                break;
            };
            while let Ok(report) = monitor.next_report() {
                if publish(&app, &data, report.offline).is_err() {
                    break;
                }
            }
        }
        let state = app.state::<Desktop>();
        state.listening.store(false, Ordering::Release);
        if let Some(channel) = state.updates.lock().unwrap().as_ref() {
            let _ = channel.send(Update::Failed(
                "索引监听已停止，请检查数据目录权限或关闭其他索引进程后重试",
            ));
        }
    });
    Ok(())
}

#[tauri::command]
async fn add_root(app: tauri::AppHandle, path: PathBuf) -> Result<i64, &'static str> {
    if !path.is_absolute() {
        return Err("请使用完整的文件夹路径");
    }
    let data = data_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        indexer::add_root(&data, &path).map_err(|_| "无法添加文件夹，请检查读取权限")
    })
    .await
    .map_err(|_| "无法添加文件夹")?
}

#[tauri::command]
async fn update_root(
    app: tauri::AppHandle,
    id: i64,
    excludes: Vec<String>,
) -> Result<(), &'static str> {
    let data = data_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        indexer::update_excludes(&data, id, &excludes)
            .map_err(|_| "排除规则无效，请填写相对路径或通配符")
    })
    .await
    .map_err(|_| "无法更新排除规则")?
}

#[tauri::command]
async fn remove_root(app: tauri::AppHandle, id: i64) -> Result<(), &'static str> {
    let data = data_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        indexer::remove_root(&data, id).map_err(|_| "无法移除，请检查索引是否正在更新")
    })
    .await
    .map_err(|_| "无法移除文件夹")?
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
        order: Vec<i64>,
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
        let mut hits = hits.into_iter().map(|mut hit| {
            hit.score = 0.0;
            hit
        });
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
async fn sort_results(
    state: State<'_, Desktop>,
    generation: u64,
    query_id: u64,
    order: search::SortOrder,
) -> Result<Vec<i64>, &'static str> {
    let session = state.session()?;
    if generation != session.status.generation {
        return Err("文件夹已更新，请重新搜索");
    }
    tauri::async_runtime::spawn_blocking(move || session.reorder(query_id, order))
        .await
        .map_err(|_| "排序任务异常退出")?
}

#[tauri::command]
fn open_file(state: State<'_, Desktop>, generation: u64, file_id: i64) -> Result<(), &'static str> {
    let session = state.session()?;
    if generation != session.status.generation {
        return Err("文件夹已切换，请重新搜索");
    }
    let path = session.file(file_id).ok_or("原文件已离线或已移动")?;
    #[cfg(target_os = "macos")]
    {
        use objc2_app_kit::NSWorkspace;
        use objc2_foundation::NSURL;
        if indexer::Kind::for_path(&path) == Some(indexer::Kind::Plain) {
            // 脚本也只交给文本编辑器，绝不通过系统默认关联运行。
            use std::process::{Command, Stdio};
            return Command::new("/usr/bin/open")
                .args(["-a", "TextEdit"])
                .arg(path)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .ok()
                .filter(|s| s.success())
                .map(|_| ())
                .ok_or("无法在文本编辑器中打开原文件");
        }
        let url = NSURL::from_file_path(path).ok_or("文件路径无效")?;
        if NSWorkspace::sharedWorkspace().openURL(&url) {
            return Ok(());
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = path;
    Err("无法打开原文件，请检查默认打开方式")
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
            updates: Mutex::default(),
            listening: AtomicBool::new(false),
        })
        .invoke_handler(tauri::generate_handler![
            choose_folder,
            add_root,
            index_status,
            update_root,
            remove_root,
            search,
            sort_results,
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
