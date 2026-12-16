// SPDX-License-Identifier: AGPL-3.0-only
use crate::data_dir;
use egress::{Confirmations, Notice, Settings};
use tauri::{AppHandle, State, ipc::Channel};

#[tauri::command]
pub async fn get_egress(app: AppHandle) -> egress::Result<Settings> {
    let dir = data_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || egress::load(&dir))
        .await
        .map_err(|_| "无法读取外发设置")?
}

#[tauri::command]
pub async fn set_egress(app: AppHandle, edit: Settings) -> egress::Result<Settings> {
    let dir = data_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || egress::save(&dir, edit))
        .await
        .map_err(|_| "无法保存外发设置")?
}

#[tauri::command]
pub fn watch_egress(state: State<'_, Confirmations>, on_event: Channel<Notice>) {
    state.subscribe(move |notice| on_event.send(notice).is_ok());
}

#[tauri::command]
pub fn confirm_egress(state: State<'_, Confirmations>, request_id: u64, allow: bool) -> bool {
    state.answer(request_id, allow)
}

#[tauri::command]
pub async fn list_egress_log(
    app: AppHandle,
    before: Option<i64>,
) -> egress::Result<Vec<store::egress::Record>> {
    let dir = data_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || store::egress::list(&dir, before))
        .await
        .map_err(|_| "无法读取外发记录")?
        .map_err(|_| "无法读取外发记录")
}
