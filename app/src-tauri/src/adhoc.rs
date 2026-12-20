// SPDX-License-Identifier: AGPL-3.0-only
use crate::{Desktop, control, data_dir};
use rabsou::{ParseProgress, Temporary};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};
use tauri::{AppHandle, Manager, ipc::Channel};

#[derive(serde::Serialize)]
pub struct Opened {
    session: u64,
    files: usize,
    skipped: usize,
    status: rabsou::Status,
}

impl Desktop {
    pub fn display_session(&self) -> Result<std::sync::Arc<rabsou::Session>, &'static str> {
        if let Some(temp) = self.temporary.lock().unwrap().as_ref() {
            return Ok(temp.session.clone());
        }
        self.session()
    }
    // 手动暂停与临时暂停独立，状态变更和发送控制命令串行执行。
    pub fn pause(&self, manual: Option<bool>, temporary: Option<bool>) -> Result<(), &'static str> {
        let mut flags = self.paused.lock().unwrap();
        if let Some(value) = manual {
            flags.0 = value;
        }
        if let Some(value) = temporary {
            flags.1 = value;
        }
        control(self, indexer::Control::Pause(flags.0 || flags.1))
    }
}

#[tauri::command]
pub async fn adhoc_open(
    app: AppHandle,
    path: PathBuf,
    on_event: Channel<ParseProgress>,
) -> Result<Opened, &'static str> {
    static NEXT: AtomicU64 = AtomicU64::new(1 << 48);
    let session = NEXT.fetch_add(1, Ordering::Relaxed);
    let data = data_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let desktop = app.state::<Desktop>();
        let mut slot = desktop.temporary.lock().unwrap();
        if slot.is_some() {
            return Err("请先退出临时搜索");
        }
        let _ = desktop.pause(None, Some(true));
        let handle = app.clone();
        let temp = Temporary::open(
            &path,
            &data,
            session,
            move |p| {
                let _ = on_event.send(p);
            },
            move || {
                let _ = handle.state::<Desktop>().pause(None, Some(false));
            },
        )
        .inspect_err(|_| {
            let _ = desktop.pause(None, Some(false));
        })?;
        let status = temp.session.status.clone();
        let result = Opened {
            session,
            files: status.indexed,
            skipped: temp.skipped,
            status,
        };
        *slot = Some(temp);
        Ok(result)
    })
    .await
    .map_err(|_| "无法读取临时文件夹")?
}

#[tauri::command]
pub async fn adhoc_close(app: AppHandle, session: u64) -> Result<(), &'static str> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<Desktop>();
        let mut slot = state.temporary.lock().unwrap();
        if slot
            .as_ref()
            .is_some_and(|t| t.session.status.generation == session)
        {
            slot.take();
        }
    })
    .await
    .map_err(|_| "临时搜索中断")
}
