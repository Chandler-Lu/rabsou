// SPDX-License-Identifier: AGPL-3.0-only
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod adhoc;
mod answers;
mod background;
mod backup;
mod diagnosis;
mod evidence;
mod health;
mod history;
mod login;
mod models;
mod output;
mod pages;
mod privacy;
#[cfg(windows)]
mod single_instance;
use rabsou::{SearchEvent, SearchRequest, Session, Snippet, Status};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
    sync::{Arc, Mutex, OnceLock},
    time::Instant,
};
use tauri::{Manager, State, ipc::Channel};

struct Desktop {
    temporary: Mutex<Option<rabsou::Temporary>>,
    paused: Mutex<(bool, bool)>,
    start: Instant,
    ready: OnceLock<u64>,
    wake: Mutex<Option<Instant>>,
    current: Mutex<Option<Arc<Session>>>,
    updates: Mutex<Option<Channel<Update>>>,
    listening: AtomicBool,
    scan: Mutex<indexer::ScanStatus>,
    unknown: Mutex<std::collections::BTreeMap<i64, Vec<indexer::Unknown>>>,
    controller: Mutex<Option<indexer::Controller>>,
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
fn wake_ready(state: State<'_, Desktop>) -> Option<u64> {
    state
        .wake
        .lock()
        .unwrap()
        .take()
        .map(|start| start.elapsed().as_millis() as u64)
}

#[tauri::command]
fn choose_folders(prompt: Option<String>) -> Result<Vec<PathBuf>, &'static str> {
    #[cfg(not(target_os = "macos"))]
    let _ = prompt;
    #[cfg(target_os = "macos")]
    {
        use objc2::MainThreadMarker;
        use objc2_app_kit::{NSModalResponseOK, NSOpenPanel};
        use objc2_foundation::NSString;
        let main = MainThreadMarker::new().ok_or("无法打开文件夹选择窗口")?;
        let panel = NSOpenPanel::openPanel(main);
        panel.setCanChooseFiles(false);
        panel.setCanChooseDirectories(true);
        panel.setAllowsMultipleSelection(true);
        if let Some(prompt) = prompt {
            panel.setPrompt(Some(&NSString::from_str(&prompt)));
        }
        if panel.runModal() != NSModalResponseOK {
            return Ok(Vec::new());
        }
        panel
            .URLs()
            .to_vec()
            .iter()
            .map(|url| url.to_file_path().ok_or("无法读取所选目录"))
            .collect()
    }
    #[cfg(target_os = "windows")]
    {
        windows_folders().map_err(|_| "无法打开文件夹选择窗口，请直接填写路径")
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    Err("请填写本机文件夹路径")
}

#[cfg(target_os = "windows")]
fn windows_folders() -> windows::core::Result<Vec<PathBuf>> {
    use windows::Win32::{
        Foundation::ERROR_CANCELLED,
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree},
        UI::Shell::{
            FOS_ALLOWMULTISELECT, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog,
            IFileOpenDialog, SIGDN_FILESYSPATH,
        },
    };
    // 同步命令运行在已初始化 COM 的界面线程。取出每个路径后立刻释放系统缓冲区。
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(
            dialog.GetOptions()? | FOS_PICKFOLDERS | FOS_ALLOWMULTISELECT | FOS_FORCEFILESYSTEM,
        )?;
        if let Err(err) = dialog.Show(None) {
            if err.code() == windows::core::HRESULT::from_win32(ERROR_CANCELLED.0) {
                return Ok(Vec::new());
            }
            return Err(err);
        }
        let items = dialog.GetResults()?;
        let mut paths = Vec::new();
        for i in 0..items.GetCount()? {
            let raw = items.GetItemAt(i)?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let path = raw.to_string();
            CoTaskMemFree(Some(raw.0.cast()));
            paths.push(PathBuf::from(path?));
        }
        Ok(paths)
    }
}

#[derive(Clone, serde::Serialize)]
#[serde(tag = "event", content = "data", rename_all = "lowercase")]
enum Update {
    Ready(Status),
    Health(bool),
    Model(bool),
    Vectors(semantic::build::Progress),
    Warning(&'static str),
    Current(Vec<(i64, String)>),
    Progress(Vec<(i64, usize, usize)>),
    Upgrade(usize, usize),
    Recognition(usize, usize, Option<u64>, bool),
    SpaceNeeded(u64),
    Paused(bool),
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
    scan: Option<indexer::ScanStatus>,
) -> Result<(), &'static str> {
    let state = app.state::<Desktop>();
    // 项目切换和后台扫描都能发布快照，串行生成版本号，防止旧项目覆盖新选择。
    let mut latest = state.scan.lock().unwrap();
    if let Some(scan) = scan {
        *latest = scan;
    }
    let generation = state.session().map_or(1, |s| s.status.generation + 1);
    let mut session = Session::open(dir, generation, 0)?;
    session.apply_scan(&latest);
    let status = session.status.clone();
    let old = state.current.lock().unwrap().replace(Arc::new(session));
    if let Some(old) = old {
        old.cancel(u64::MAX);
    }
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
            let _ = publish(&app, &data, None);
        }
        app.state::<health::Health>().light_check(&app, &data);
        for _ in 0..2 {
            let plan = egress::load(&data)
                .map(|v| v.policy.plan())
                .unwrap_or_default();
            let Ok(mut monitor) = indexer::Monitor::start_with_plan(&data, plan) else {
                break;
            };
            let state = app.state::<Desktop>();
            *state.controller.lock().unwrap() = monitor.take_sender();
            let _ = state.pause(None, None);
            if let Some(channel) = state.updates.lock().unwrap().as_ref() {
                let _ = channel.send(Update::Paused(false));
            }
            while let Ok(event) = monitor.next_event() {
                match event {
                    indexer::MonitorEvent::Embed(job) => {
                        let Some(mut sender) = state.controller.lock().unwrap().clone() else {
                            break;
                        };
                        let dir = data.clone();
                        let host = app.clone();
                        // 等待用户确认期间，主循环仍接收普通索引进度。回包只写给发起任务的进程。
                        tauri::async_runtime::spawn_blocking(move || {
                            let result = egress::api::embed(
                                &dir,
                                &host.state::<egress::Confirmations>(),
                                &job,
                            );
                            if let Err(message) = &result {
                                let _ = egress::api::set_embedding(
                                    &dir,
                                    &job.identity,
                                    &job.model,
                                    egress::api::VectorAction::Pause,
                                );
                                if let Some(channel) =
                                    host.state::<Desktop>().updates.lock().unwrap().as_ref()
                                {
                                    let _ = channel.send(Update::Warning(message));
                                }
                            }
                            let _ = sender.send(indexer::Control::Embedded(result.ok()));
                        });
                    }
                    indexer::MonitorEvent::VectorProgress(progress) => {
                        if let Some(channel) = state.updates.lock().unwrap().as_ref() {
                            let _ = channel.send(Update::Vectors(progress));
                        }
                    }
                    indexer::MonitorEvent::VectorsCleared(model, ok) => {
                        app.state::<privacy::Clearing>().finish(&model, ok);
                    }
                    indexer::MonitorEvent::VectorError => {
                        if let Some(channel) = state.updates.lock().unwrap().as_ref() {
                            let _ = channel.send(Update::Warning(
                                "向量索引未完成，请检查磁盘空间和模型维度后重试",
                            ));
                        }
                    }
                    indexer::MonitorEvent::Recognize(job, pixels) => {
                        let Some(mut sender) = state.controller.lock().unwrap().clone() else {
                            break;
                        };
                        let dir = data.clone();
                        let host = app.clone();
                        tauri::async_runtime::spawn_blocking(move || {
                            let result = privacy::recognize(
                                &dir,
                                &host.state::<egress::Confirmations>(),
                                &job,
                                pixels,
                            );
                            if let Err(message) = &result
                                && *message != "已禁止外发"
                                && let Some(channel) =
                                    host.state::<Desktop>().updates.lock().unwrap().as_ref()
                            {
                                let _ = channel.send(Update::Warning(message));
                            }
                            let _ = sender.send(indexer::Control::Recognized(result.ok()));
                        });
                    }
                    indexer::MonitorEvent::GuideIndex => {
                        let _ = publish(&app, &data, None);
                    }
                    indexer::MonitorEvent::PicturesReady(needs_model, ..) => {
                        if needs_model && let Some(channel) = state.updates.lock().unwrap().as_ref()
                        {
                            let _ = channel.send(Update::Model(true));
                        }
                        if publish(&app, &data, None).is_err() {
                            break;
                        }
                    }
                    indexer::MonitorEvent::Recognition(done, total, eta, paused) => {
                        if let Some(channel) = state.updates.lock().unwrap().as_ref() {
                            let _ = channel.send(Update::Recognition(done, total, eta, paused));
                        }
                    }
                    indexer::MonitorEvent::Repaired(ok) => app.state::<health::Health>().finish(ok),
                    indexer::MonitorEvent::Upgrade(done, total) => {
                        if total == 0 {
                            let _ = publish(&app, &data, None);
                        }
                        if let Some(channel) = state.updates.lock().unwrap().as_ref() {
                            let _ = channel.send(Update::Upgrade(done, total));
                        }
                    }
                    indexer::MonitorEvent::SpaceNeeded(bytes) => {
                        state.controller.lock().unwrap().take();
                        state.listening.store(false, Ordering::Release);
                        if let Some(channel) = state.updates.lock().unwrap().as_ref() {
                            let _ = channel.send(Update::SpaceNeeded(bytes));
                        }
                        return;
                    }
                    indexer::MonitorEvent::Snapshot(report, scan) => {
                        *state.unknown.lock().unwrap() = report.unknown;
                        if let Some(channel) = state.updates.lock().unwrap().as_ref() {
                            let _ = channel.send(Update::Model(report.needs_model));
                        }
                        if publish(&app, &data, Some(scan)).is_err() {
                            break;
                        }
                    }
                    indexer::MonitorEvent::Paused(paused) => {
                        if let Some(channel) = state.updates.lock().unwrap().as_ref() {
                            let _ = channel.send(Update::Paused(paused));
                        }
                    }
                    indexer::MonitorEvent::Current(files) => {
                        if let Some(channel) = state.updates.lock().unwrap().as_ref() {
                            let _ = channel.send(Update::Current(files));
                        }
                    }
                    indexer::MonitorEvent::Progress(counts) => {
                        if let Some(channel) = state.updates.lock().unwrap().as_ref() {
                            let _ = channel.send(Update::Progress(counts));
                        }
                    }
                }
            }
            app.state::<health::Health>().finish(false);
            state.controller.lock().unwrap().take();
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

#[derive(serde::Deserialize)]
#[serde(tag = "action", rename_all = "camelCase")]
enum ProjectEdit {
    Save {
        id: Option<i64>,
        name: String,
        paths: Vec<PathBuf>,
    },
    Select {
        id: i64,
    },
    Resolve {
        project: i64,
        path: String,
        replacement: Option<PathBuf>,
    },
    Detach {
        project: i64,
        root: i64,
    },
    Delete {
        id: i64,
    },
}

#[tauri::command]
async fn indexed_types(
    state: State<'_, Desktop>,
    generation: u64,
    folders: Vec<indexer::FolderScope>,
    within: Vec<indexer::FileFilter>,
) -> Result<std::collections::BTreeMap<i64, std::collections::BTreeSet<String>>, &'static str> {
    let session = state.display_session()?;
    if generation != session.status.generation {
        return Err("文件清单已更新");
    }
    tauri::async_runtime::spawn_blocking(move || session.indexed_types(folders, &within))
        .await
        .map_err(|_| "读取文件类型失败")
}

#[tauri::command]
async fn list_files(
    state: State<'_, Desktop>,
    generation: u64,
    failed: bool,
    start: usize,
) -> Result<Vec<rabsou::CatalogItem>, &'static str> {
    let session = state.session()?;
    if generation != session.status.generation {
        return Err("文件清单已更新");
    }
    tauri::async_runtime::spawn_blocking(move || session.catalog(failed, start))
        .await
        .map_err(|_| "读取文件清单失败")
}

#[tauri::command]
async fn retry_file(
    state: State<'_, Desktop>,
    generation: u64,
    file_id: i64,
) -> Result<(), &'static str> {
    let session = state.session()?;
    if generation != session.status.generation
        || !session.status.failed.iter().any(|(id, _)| *id == file_id)
    {
        return Err("文件清单已更新");
    }
    if session.file(file_id).is_none() {
        return Err("原文件不可用");
    }
    control(&state, indexer::Control::Retry(file_id))
}

#[tauri::command]
async fn retry_unindexed(state: State<'_, Desktop>, generation: u64) -> Result<(), &'static str> {
    control(&state, state.session()?.maintenance(generation, false)?)
}

#[tauri::command]
async fn rebuild_project(state: State<'_, Desktop>, generation: u64) -> Result<(), &'static str> {
    control(&state, state.session()?.maintenance(generation, true)?)
}

fn control(state: &Desktop, command: indexer::Control) -> Result<(), &'static str> {
    state
        .controller
        .lock()
        .unwrap()
        .as_mut()
        .ok_or("索引进程未就绪")?
        .send(command)
        .map_err(|_| "无法控制索引进程，请稍后再试")
}

#[tauri::command]
fn index_current(state: State<'_, Desktop>) -> Result<(), &'static str> {
    control(&state, indexer::Control::Current)
}

#[tauri::command]
fn recognition_pause(state: State<'_, Desktop>) -> Result<(), &'static str> {
    control(&state, indexer::Control::RecognitionPause(true))
}

#[tauri::command]
fn recognition_resume(state: State<'_, Desktop>) -> Result<(), &'static str> {
    control(&state, indexer::Control::RecognitionPause(false))
}

#[tauri::command]
fn pause_index(state: State<'_, Desktop>) -> Result<(), &'static str> {
    state.pause(Some(true), None)
}

#[tauri::command]
fn resume_index(state: State<'_, Desktop>) -> Result<(), &'static str> {
    state.pause(Some(false), None)
}

#[tauri::command]
fn deep_parse(
    state: State<'_, Desktop>,
    generation: u64,
    root_ids: Vec<i64>,
) -> Result<(), &'static str> {
    let current = state.session()?;
    if current.status.generation != generation
        || root_ids.is_empty()
        || root_ids.iter().any(|id| {
            !current
                .status
                .roots
                .iter()
                .any(|r| r.id == *id && !r.offline)
        })
    {
        return Err("文件夹已变更或离线，请重新选择");
    }
    control(&state, indexer::Control::Deep(root_ids))
}

#[tauri::command]
fn rescan(state: State<'_, Desktop>, root_id: i64) -> Result<(), &'static str> {
    if !state
        .session()?
        .status
        .roots
        .iter()
        .any(|r| r.id == root_id)
    {
        return Err("文件夹不在当前项目中");
    }
    control(&state, indexer::Control::Rescan(root_id))
}

#[tauri::command]
async fn guide_samples(app: tauri::AppHandle, name: String) -> Result<i64, &'static str> {
    let data = data_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let id = indexer::guide::install(&data, &name)
            .map_err(|_| "无法创建示例资料，请检查目录权限和磁盘空间")?;
        publish(&app, &data, None)?;
        Ok(id)
    })
    .await
    .map_err(|_| "创建示例项目失败")?
}

#[tauri::command]
async fn change_project(app: tauri::AppHandle, edit: ProjectEdit) -> Result<(), String> {
    use store::projects::{Change, change};
    let data = data_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        match edit {
            ProjectEdit::Save { id, name, paths } => {
                indexer::save_project(&data, id, name, &paths)?
            }
            ProjectEdit::Select { id } => {
                change(&data, Change::Select(id)).map_err(|_| "无法切换项目")?
            }
            ProjectEdit::Resolve {
                project,
                path,
                replacement,
            } => indexer::migration::resolve(&data, project, path, replacement.as_deref())
                .map_err(|_| "无法更新路径，请检查文件夹和访问权限")?,
            ProjectEdit::Detach { project, root } => {
                change(&data, Change::Detach { project, root }).map_err(|_| "无法移除文件夹")?;
                indexer::guide::release(&data).map_err(|_| "示例文件清理未完成")?;
            }
            ProjectEdit::Delete { id } => {
                change(&data, Change::Delete(id)).map_err(|_| "无法删除项目")?;
                let cleaned = indexer::guide::release(&data);
                if store::user::User::open(&data)
                    .and_then(|mut db| db.remove_project(id))
                    .is_err()
                {
                    let _ = publish(&app, &data, None);
                    return Err("项目已删除，搜索历史清理失败".to_string());
                }
                cleaned.map_err(|_| "项目已删除，示例文件清理未完成")?;
            }
        }
        // 文件夹数量可能不变（只改名或切换项目），此时监听进程不会主动发送更新。
        publish(&app, &data, None).map_err(|_| "项目已保存，正在等待索引更新".to_string())
    })
    .await
    .map_err(|_| "无法更新项目")?
}

#[tauri::command]
async fn update_root(
    app: tauri::AppHandle,
    id: i64,
    excludes: Vec<String>,
    archives: Option<bool>,
    embedded: Option<bool>,
) -> Result<(), &'static str> {
    let data = data_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        indexer::update_root(&data, id, &excludes, archives, embedded)
            .map_err(|_| "无法保存文件夹设置，请检查排除规则和文件夹状态")?;
        publish(&app, &data, None).map_err(|_| "文件夹设置已保存，正在等待索引更新")
    })
    .await
    .map_err(|_| "无法更新文件夹设置")?
}

#[tauri::command]
async fn search(
    app: tauri::AppHandle,
    state: State<'_, Desktop>,
    req: SearchRequest,
    on_event: Channel<SearchEvent>,
) -> Result<(), &'static str> {
    let session = state.display_session()?;
    if req.adhoc != session.temporary_id() {
        return Err("查询已更新，请重新搜索");
    }
    let distance = background::get_settings(app.state()).search.near_default;
    tauri::async_runtime::spawn_blocking(move || {
        let mut dictionary = search::Dictionary::default();
        if req
            .spec
            .within
            .iter()
            .chain(std::iter::once(&req.spec))
            .any(|layer| layer.synonyms && !layer.regex)
        {
            let groups = if req.adhoc.is_some() {
                store::user::User::read_synonyms(&data_dir(&app)?)
            } else {
                history::db(&app)?.synonyms()
            }
            .map_err(|_| history::FAILED)?;
            dictionary = search::Dictionary::new(
                groups
                    .iter()
                    .filter(|g| g.enabled)
                    .map(|g| g.terms.as_slice()),
            );
        }
        session.stream_configured(&req, distance, &dictionary, |message| {
            on_event.send(message).is_ok()
        });
        Ok::<_, &'static str>(())
    })
    .await
    .map_err(|_| "搜索任务异常退出")??;
    Ok(())
}

#[tauri::command]
async fn duplicate_groups(
    state: State<'_, Desktop>,
    generation: u64,
    scope: rabsou::DuplicateScope,
    query_id: Option<u64>,
) -> Result<Vec<rabsou::DuplicateGroup>, &'static str> {
    let session = state.session()?;
    tauri::async_runtime::spawn_blocking(move || {
        session.duplicate_groups(generation, scope, query_id)
    })
    .await
    .map_err(|_| "文件清单已更新")?
}

#[tauri::command]
fn cancel_search(state: State<'_, Desktop>, query_id: u64) {
    if let Ok(session) = state.display_session() {
        session.cancel(query_id);
    }
}

#[tauri::command]
async fn snippets(
    state: State<'_, Desktop>,
    query_id: u64,
    file_ids: Vec<i64>,
) -> Result<Vec<Snippet>, &'static str> {
    let session = state.display_session()?;
    tauri::async_runtime::spawn_blocking(move || session.snippets(query_id, &file_ids))
        .await
        .map_err(|_| "读取摘要失败")?
}

#[tauri::command]
async fn preview(
    state: State<'_, Desktop>,
    query_id: u64,
    file_id: i64,
    around: Option<usize>,
    hit_index: Option<usize>,
    direction: Option<search::Direction>,
) -> Result<Option<search::Preview>, &'static str> {
    let session = state.display_session()?;
    let _ = control(
        &state,
        indexer::Control::Preview(session.recognizing_text(file_id)),
    );
    tauri::async_runtime::spawn_blocking(move || {
        session.preview(
            query_id,
            file_id,
            search::PreviewRequest {
                around,
                hit_index,
                direction: direction.unwrap_or_default(),
            },
        )
    })
    .await
    .map_err(|_| "预览任务异常退出")?
}

#[tauri::command]
async fn page_image(
    state: State<'_, Desktop>,
    query_id: Option<u64>,
    file_id: i64,
    page: u32,
    scale: f32,
    webview: tauri::Webview,
    on_count: Option<tauri::ipc::JavaScriptChannelId>,
) -> Result<tauri::ipc::Response, &'static str> {
    let session = state.display_session()?;
    tauri::async_runtime::spawn_blocking(move || {
        let data = session.page_image(query_id, file_id, page, scale)?;
        if let Some(channel) = on_count {
            let _ = channel.channel_on(webview).send(data.count);
        }
        Ok(tauri::ipc::Response::new(data.webp.clone()))
    })
    .await
    .map_err(|_| "页面渲染任务异常退出")?
}

#[tauri::command]
async fn page_marks(
    state: State<'_, Desktop>,
    query_id: u64,
    file_id: i64,
    page: u32,
    scale: Option<f32>,
) -> Result<Vec<rabsou::PageMark>, &'static str> {
    let session = state.display_session()?;
    tauri::async_runtime::spawn_blocking(move || {
        session.page_marks(query_id, file_id, page, scale.unwrap_or(2.0))
    })
    .await
    .map_err(|_| "高亮任务异常退出")?
}

#[tauri::command]
async fn sort_results(
    state: State<'_, Desktop>,
    generation: u64,
    query_id: u64,
    order: search::SortOrder,
) -> Result<Vec<i64>, &'static str> {
    let session = state.display_session()?;
    if generation != session.status.generation {
        return Err("文件夹已更新，请重新搜索");
    }
    tauri::async_runtime::spawn_blocking(move || session.reorder(query_id, order))
        .await
        .map_err(|_| "排序任务异常退出")?
}

#[tauri::command]
fn reveal_file(
    state: State<'_, Desktop>,
    generation: u64,
    file_id: i64,
) -> Result<(), &'static str> {
    let session = state.display_session()?;
    if generation != session.status.generation {
        return Err("文件夹已切换，请重新搜索");
    }
    let path = session.file(file_id).ok_or("原文件已离线或已移动")?;
    #[cfg(target_os = "macos")]
    {
        use objc2_app_kit::NSWorkspace;
        use objc2_foundation::{NSArray, NSURL};
        let url = NSURL::from_file_path(path).ok_or("文件路径无效")?;
        NSWorkspace::sharedWorkspace()
            .activateFileViewerSelectingURLs(&NSArray::from_retained_slice(&[url]));
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer.exe")
            .arg("/select,")
            .arg(path)
            .spawn()
            .map(|_| ())
            .map_err(|_| "无法在文件夹中显示")
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = path;
        Err("无法在文件夹中显示")
    }
}

#[tauri::command]
async fn open_file(
    state: State<'_, Desktop>,
    generation: u64,
    file_id: i64,
) -> Result<bool, &'static str> {
    let session = state.display_session()?;
    if generation != session.status.generation {
        return Err("文件夹已切换，请重新搜索");
    }
    let worker = session.clone();
    let (path, temporary) = tauri::async_runtime::spawn_blocking(move || {
        worker.open_path(file_id, &std::env::temp_dir())
    })
    .await
    .map_err(|_| "无法打开原文件")??;
    #[cfg(target_os = "macos")]
    {
        use objc2_app_kit::NSWorkspace;
        use objc2_foundation::NSURL;
        let original = indexer::Kind::for_path(&path);
        if original == Some(indexer::Kind::Plain)
            || session.formats.for_path(&path) == Some(indexer::Kind::Plain)
        {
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
                .map(|_| temporary)
                .ok_or("无法在文本编辑器中打开原文件");
        }
        if original.is_none() {
            return Err("自定义扩展名请在文件夹中选择打开方式");
        }
        let url = NSURL::from_file_path(path).ok_or("文件路径无效")?;
        if NSWorkspace::sharedWorkspace().openURL(&url) {
            return Ok(temporary);
        }
    }
    #[cfg(target_os = "windows")]
    {
        let original = indexer::Kind::for_path(&path);
        let program = if original == Some(indexer::Kind::Plain)
            || session.formats.for_path(&path) == Some(indexer::Kind::Plain)
        {
            "notepad.exe"
        } else if original.is_some() {
            "explorer.exe"
        } else {
            return Err("自定义扩展名请在文件夹中选择打开方式");
        };
        if std::process::Command::new(program)
            .arg(path)
            .spawn()
            .is_ok()
        {
            return Ok(temporary);
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let _ = (path, temporary);
    Err("无法打开原文件，请检查默认打开方式")
}

fn main() -> std::process::ExitCode {
    let start = Instant::now();
    if let Some(code) = indexer::run_child() {
        return code;
    }
    #[cfg(windows)]
    let instance = match single_instance::acquire() {
        Ok(Some(event)) => event,
        Ok(None) => return std::process::ExitCode::SUCCESS,
        Err(_) => return std::process::ExitCode::FAILURE,
    };
    rabsou::cleanup_copies(&std::env::temp_dir());
    let builder = tauri::Builder::default();
    #[cfg(target_os = "macos")]
    let builder = builder.activate_ignoring_other_apps(false);
    builder
        .manage(privacy::Clearing::default())
        .manage(answers::Active::default())
        .manage(local_models::EmbeddingCache::default())
        .manage(egress::Confirmations::default())
        .manage(models::Transfer::default())
        .manage(backup::Pending::default())
        .manage(output::Transfer::default())
        .manage(diagnosis::Reports::default())
        .manage(health::Health::default())
        .manage(Desktop {
            temporary: Default::default(),
            paused: Default::default(),
            start,
            ready: OnceLock::new(),
            wake: Mutex::default(),
            current: Mutex::default(),
            updates: Mutex::default(),
            listening: AtomicBool::new(false),
            scan: Mutex::default(),
            unknown: Mutex::default(),
            controller: Mutex::default(),
        })
        .setup(move |app| {
            if let Ok(dir) = data_dir(app.handle()) {
                app.state::<health::Health>().begin(&dir);
                tauri::async_runtime::spawn_blocking(move || local_models::initialize(&dir));
            }
            background::setup(app)?;
            #[cfg(windows)]
            single_instance::listen(instance, app.handle().clone())?;
            Ok(())
        })
        .on_window_event(background::window_event)
        .invoke_handler(tauri::generate_handler![
            health::check_start,
            health::check_stop,
            health::check_repair,
            health::check_export,
            adhoc::adhoc_open,
            adhoc::adhoc_close,
            output::export_results,
            output::cancel_export,
            duplicate_groups,
            diagnosis::diagnose,
            diagnosis::extracted_text,
            diagnosis::diagnosis_save,
            history::synonyms_list,
            history::synonyms_save,
            history::synonyms_import,
            history::synonyms_export,
            history::history_list,
            history::history_record,
            history::history_delete,
            history::history_clear,
            history::saved_save,
            history::saved_rename,
            history::saved_delete,
            pages::open_project_page,
            background::check_update,
            models::open_model_page,
            models::local_models,
            models::set_local_model,
            models::download_model,
            models::stop_download,
            models::choose_model_file,
            models::add_custom_model,
            models::remove_model,
            privacy::set_api_key,
            privacy::credential_saved,
            privacy::list_models,
            privacy::test_endpoint,
            privacy::interpret_query,
            privacy::expand_term,
            evidence::evidence_add,
            evidence::evidence_list,
            evidence::evidence_update,
            evidence::evidence_delete,
            evidence::evidence_clear,
            evidence::evidence_export,
            evidence::evidence_context,
            answers::summary::document_outline,
            answers::summary::summarize_file,
            answers::summary::compare_files,
            answers::ask,
            answers::stop_answer,
            answers::close_conversation,
            privacy::set_embedding,
            privacy::clear_vectors,
            privacy::vector_storage,
            privacy::get_egress,
            privacy::set_credential,
            privacy::set_egress,
            privacy::watch_egress,
            privacy::confirm_egress,
            privacy::list_egress_log,
            backup::export_settings,
            backup::select_backup,
            backup::preview_backup,
            backup::cancel_backup,
            backup::import_settings,
            background::get_settings,
            background::preview_color_mode,
            login::get_login_status,
            background::formats_get,
            background::formats_set,
            background::set_system_language,
            background::get_mcp_settings,
            background::http::http_get,
            background::http::http_set,
            background::http::http_token_reset,
            background::set_settings,
            choose_folders,
            guide_samples,
            change_project,
            index_status,
            indexed_types,
            list_files,
            retry_file,
            retry_unindexed,
            rebuild_project,
            index_current,
            recognition_pause,
            recognition_resume,
            pause_index,
            resume_index,
            rescan,
            deep_parse,
            update_root,
            search,
            cancel_search,
            snippets,
            preview,
            page_image,
            page_marks,
            reveal_file,
            sort_results,
            input_ready,
            wake_ready,
            open_file
        ])
        .build(tauri::generate_context!())
        .expect("应用启动失败")
        .run(|app, event| {
            #[cfg(all(dev, target_os = "macos"))]
            if matches!(event, tauri::RunEvent::Ready) {
                background::restore_dev_icon(app);
            }
            #[cfg(target_os = "macos")]
            if matches!(event, tauri::RunEvent::Reopen { .. }) {
                background::show(app);
            }
            if matches!(event, tauri::RunEvent::Exit) {
                background::shutdown(app);
                if let Ok(dir) = data_dir(app) {
                    health::shutdown(&dir);
                }
                rabsou::cleanup_copies(&std::env::temp_dir());
                app.state::<Desktop>().current.lock().unwrap().take();
            }
        });
    std::process::ExitCode::SUCCESS
}
