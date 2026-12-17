// SPDX-License-Identifier: AGPL-3.0-only
use crate::data_dir;
use ocr::models::{Asset, Model, Preferences, Progress, Result, Stream};
use serde::Serialize;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tauri::{AppHandle, State, ipc::Channel};

#[derive(Default)]
pub struct Transfer(Mutex<Option<Arc<AtomicBool>>>);

impl Transfer {
    pub(crate) fn idle(&self) -> Result<()> {
        if self.0.lock().unwrap().is_some() {
            return Err("请先停止当前模型传输");
        }
        Ok(())
    }
}

#[derive(Serialize)]
pub struct Status {
    preferences: Preferences,
    ready: [bool; 2],
    assets: [[Asset; 3]; 2],
}

fn status(dir: &Path) -> Status {
    let models = [Model::Medium, Model::Small];
    Status {
        preferences: Preferences::load(dir),
        ready: models.map(|m| m.verified(dir).is_some()),
        assets: models.map(Model::assets),
    }
}

#[tauri::command]
pub async fn ocr_models(app: AppHandle) -> Result<Status> {
    let dir = data_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || status(&dir))
        .await
        .map_err(|_| "无法检查模型")
}

#[tauri::command]
pub fn set_ocr_model(
    app: AppHandle,
    preferences: Preferences,
    state: State<'_, Transfer>,
) -> Result<()> {
    let active = state.0.lock().unwrap();
    if active.is_some() {
        return Err("请先停止当前传输");
    }
    preferences.save(&data_dir(&app)?)
}

#[tauri::command]
pub fn stop_model(state: State<'_, Transfer>) {
    if let Some(flag) = state.0.lock().unwrap().as_ref() {
        flag.store(true, Ordering::Release);
    }
}

fn fetch(asset: Asset, offset: u64) -> Result<Stream> {
    let (offset, body) = egress::download::model(asset.name, offset, asset.size)?;
    Ok(Stream {
        offset,
        body: Box::new(body),
    })
}

#[tauri::command]
pub async fn install_model(
    app: AppHandle,
    model: Model,
    source: Option<PathBuf>,
    on_event: Channel<Progress>,
    state: State<'_, Transfer>,
) -> Result<Status> {
    let dir = data_dir(&app)?;
    let stop = Arc::new(AtomicBool::new(false));
    {
        let mut active = state.0.lock().unwrap();
        if active.is_some() {
            return Err("正在传输模型");
        }
        *active = Some(stop.clone());
    }
    let result = tauri::async_runtime::spawn_blocking(move || {
        let mut previous = None;
        model.install(&dir, source.as_deref(), fetch, |progress| {
            if stop.load(Ordering::Acquire) {
                return false;
            }
            if progress.done == progress.total
                || previous.is_none_or(|t: Instant| t.elapsed() >= Duration::from_millis(100))
            {
                previous = Some(Instant::now());
                return on_event.send(progress).is_ok();
            }
            true
        })?;
        Ok(status(&dir))
    })
    .await;
    state.0.lock().unwrap().take();
    result.map_err(|_| "模型传输意外停止，请重试")?
}

/// 只向系统浏览器交付固定的模型发布页，界面不能指定 URL。
#[tauri::command]
pub fn open_model_page() -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        use objc2_app_kit::NSWorkspace;
        use objc2_foundation::{NSString, NSURL};
        let page = NSString::from_str(egress::download::RELEASE_PAGE);
        if NSURL::URLWithString(&page)
            .is_some_and(|url| NSWorkspace::sharedWorkspace().openURL(&url))
        {
            return Ok(());
        }
    }
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
        use windows::core::{PCWSTR, w};
        let page: Vec<u16> = egress::download::RELEASE_PAGE
            .encode_utf16()
            .chain([0])
            .collect();
        // 页地址在调用期间有效，操作和参数均由程序固定。
        let result = unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                PCWSTR(page.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        if result.0 as isize > 32 {
            return Ok(());
        }
    }
    Err("无法打开模型下载页面，请检查默认浏览器")
}
