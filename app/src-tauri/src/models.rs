// SPDX-License-Identifier: AGPL-3.0-only
use crate::{
    backup::{on_main, picker},
    data_dir,
};
use local_models::{CustomModel, Kind, Status, builtin, status};
use ocr::models::{self, Progress, Result, Stream};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tauri::{AppHandle, Manager, State, ipc::Channel};

#[derive(Default)]
pub struct Transfer {
    active: Mutex<Option<Arc<AtomicBool>>>,
    chosen: Mutex<HashSet<PathBuf>>,
}

impl Transfer {
    pub(crate) fn idle(&self) -> Result<()> {
        if self.active.lock().unwrap().is_some() {
            return Err("请先停止当前模型传输");
        }
        Ok(())
    }

    async fn run(
        &self,
        app: &AppHandle,
        action: impl FnOnce(&Path, &AtomicBool) -> Result<()> + Send + 'static,
    ) -> Result<Status> {
        let dir = data_dir(app)?;
        let stop = Arc::new(AtomicBool::new(false));
        {
            let mut active = self.active.lock().unwrap();
            if active.is_some() {
                return Err("正在传输模型");
            }
            *active = Some(stop.clone());
        }
        let result = tauri::async_runtime::spawn_blocking(move || {
            action(&dir, &stop)?;
            status(&dir)
        })
        .await;
        self.active.lock().unwrap().take();
        let result = result.map_err(|_| "模型传输意外停止，请重试")??;
        app.state::<local_models::EmbeddingCache>().clear();
        let _ = crate::control(
            &app.state::<crate::Desktop>(),
            indexer::Control::RefreshVectors,
        );
        Ok(result)
    }
}

#[tauri::command]
pub async fn local_models(app: AppHandle) -> Result<Status> {
    let dir = data_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || status(&dir))
        .await
        .map_err(|_| "无法检查模型")?
}

#[tauri::command]
pub async fn set_local_model(
    app: AppHandle,
    kind: Kind,
    id: Option<String>,
    state: State<'_, Transfer>,
) -> Result<Status> {
    state
        .run(&app, move |dir, _| {
            local_models::select_installed(dir, kind, id.as_deref())
        })
        .await
}

#[tauri::command]
pub fn stop_download(state: State<'_, Transfer>) {
    if let Some(flag) = state.active.lock().unwrap().as_ref() {
        flag.store(true, Ordering::Release);
    }
}

#[tauri::command]
pub async fn download_model(
    app: AppHandle,
    kind: Kind,
    id: String,
    on_event: Channel<Progress>,
    state: State<'_, Transfer>,
) -> Result<Status> {
    state
        .run(&app, move |dir, stop| {
            let entry = builtin(dir, &id)?;
            if kind != entry.kind {
                return Err("未找到指定的本地模型");
            }
            let mut previous = None;
            models::download(
                &entry.dir,
                &entry.assets,
                |asset, offset| {
                    let (offset, body) =
                        egress::download::model(&id, asset.name, offset, asset.size)?;
                    Ok(Stream {
                        offset,
                        body: Box::new(body),
                    })
                },
                |progress| {
                    if stop.load(Ordering::Acquire) {
                        return false;
                    }
                    if progress.done == progress.total
                        || previous
                            .is_none_or(|t: Instant| t.elapsed() >= Duration::from_millis(100))
                    {
                        previous = Some(Instant::now());
                        return on_event.send(progress).is_ok();
                    }
                    true
                },
            )
        })
        .await
}

#[tauri::command]
pub fn open_model_page(kind: Kind, id: String) -> Result<()> {
    if builtin(Path::new(""), &id)?.kind != kind {
        return Err("未找到指定的本地模型");
    }
    super::pages::open(&egress::download::page(&id)?)
}

#[tauri::command]
pub async fn choose_model_file(
    app: AppHandle,
    state: State<'_, Transfer>,
) -> Result<Option<PathBuf>> {
    let selected = on_main(&app, |_| picker::choose(None))?;
    if let Some(path) = &selected {
        state.chosen.lock().unwrap().insert(path.clone());
    }
    Ok(selected)
}

#[tauri::command]
pub async fn add_custom_model(
    app: AppHandle,
    model: CustomModel,
    state: State<'_, Transfer>,
) -> Result<Status> {
    // 网页只能提交本人通过原生文件面板选过的路径。
    {
        let picked = state.chosen.lock().unwrap();
        let paths = match &model {
            CustomModel::Ocr { det, rec, dict, .. } => vec![det, rec, dict],
            CustomModel::Embedding {
                model, tokenizer, ..
            } => vec![model, tokenizer],
        };
        if paths.iter().any(|p| !picked.contains(*p)) {
            return Err("请重新选择模型文件");
        }
    }
    let updated = state
        .run(&app, move |dir, _| {
            local_models::add(dir, model).map(|_| ())
        })
        .await?;
    state.chosen.lock().unwrap().clear();
    Ok(updated)
}

#[tauri::command]
pub async fn remove_model(
    app: AppHandle,
    kind: Kind,
    id: String,
    state: State<'_, Transfer>,
) -> Result<Status> {
    state
        .run(&app, move |dir, _| local_models::remove(dir, kind, &id))
        .await
}
