// SPDX-License-Identifier: AGPL-3.0-only
use crate::data_dir;
use egress::{Confirmations, Notice, Settings};
use tauri::{AppHandle, Manager, State, ipc::Channel};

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
    let saved = tauri::async_runtime::spawn_blocking(move || egress::save(&dir, edit))
        .await
        .map_err(|_| "无法保存外发设置")??;
    let state = app.state::<crate::Desktop>();
    if let Some(sender) = state.controller.lock().unwrap().as_mut() {
        sender
            .send(indexer::Control::Plan(saved.policy.plan()))
            .map_err(|_| "设置已保存，重启后生效")?;
    }
    Ok(saved)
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

#[tauri::command]
pub async fn set_credential(
    policy: egress::Policy,
    slot: egress::api::KeySlot,
    value: Option<egress::Credential>,
) -> egress::Result<()> {
    tauri::async_runtime::spawn_blocking(move || egress::set_credential(policy, slot, value))
        .await
        .map_err(|_| "无法访问系统钥匙串或凭据管理器")?
}

pub fn recognize(
    dir: &std::path::Path,
    prompts: &Confirmations,
    job: &store::egress::Document,
    pixels: Option<ocr::RgbImage>,
) -> egress::Result<indexer::Pages> {
    let path = indexer::document_path(dir, job).map_err(|_| "识别文件已变更或离线")?;
    egress::recognition::recognize(dir, prompts, job, &path, |png_limit| {
        // 手动确认期间可能关闭文件夹的内嵌图片搜索。
        if job.embedded
            && (indexer::document_path(dir, job).ok().as_ref() != Some(&path)
                || !indexer::document_unchanged(&path, job.hash))
        {
            return Err("文档图片识别已停用或文件已变更");
        }
        if job.embedded {
            let (png, width, height) = ocr::rgb_png(pixels.ok_or("缺少文档图片")?, png_limit)?;
            return Ok(egress::recognition::Picture { png, width, height });
        }
        let image = indexer::PageRenderer::default()
            .render(&indexer::PageRequest {
                picture: None,
                target: None,
                path: path.clone(),
                hash: Some(job.hash),
                page: job.page.ok_or("缺少页码")?,
                scale: 200. / 72.,
            })
            .map_err(|_| "无法渲染待识别页面")?;
        let (png, width, height) = ocr::page_png(&image.webp, png_limit)?;
        Ok(egress::recognition::Picture { png, width, height })
    })
}

#[tauri::command]
pub async fn set_api_key(
    kind: egress::api::Kind,
    spec: egress::api::Spec,
    key: Option<String>,
) -> egress::Result<()> {
    tauri::async_runtime::spawn_blocking(move || egress::api::set_key(kind, spec, key))
        .await
        .map_err(|_| "无法访问系统钥匙串或凭据管理器")?
}

#[tauri::command]
pub async fn test_endpoint(
    app: AppHandle,
    kind: egress::api::Kind,
) -> egress::Result<egress::api::Check> {
    let dir = data_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        egress::api::probe(&dir, &app.state::<Confirmations>(), kind)
    })
    .await
    .map_err(|_| "无法测试模型连接")?
}

#[tauri::command]
pub async fn interpret_query(
    app: AppHandle,
    question: String,
    today: String,
    smart: Option<bool>,
) -> egress::Result<semantic::Plan> {
    let dir = data_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let complete = |instructions: &str, text: &str| {
            egress::api::rewrite(&dir, &app.state::<Confirmations>(), instructions, text)
        };
        if smart.unwrap_or_default() {
            semantic::smart_query(&question, &today, complete)
        } else {
            semantic::interpret(&question, &today, complete)
        }
    })
    .await
    .map_err(|_| "无法转换检索条件")?
}

#[tauri::command]
pub async fn expand_term(app: AppHandle, query_id: u64) -> egress::Result<Vec<String>> {
    let dir = data_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let desktop = app.state::<crate::Desktop>();
        let session = desktop.session()?;
        session.expand_term(&dir, &app.state::<Confirmations>(), query_id, || {
            desktop
                .session()
                .is_ok_and(|s| std::sync::Arc::ptr_eq(&s, &session))
        })
    })
    .await
    .map_err(|_| "无法核对缩写")?
}

#[tauri::command]
pub async fn set_embedding(
    app: AppHandle,
    identity: String,
    model: String,
    action: egress::api::VectorAction,
) -> egress::Result<Settings> {
    let dir = data_dir(&app)?;
    let saved = tauri::async_runtime::spawn_blocking(move || {
        egress::api::set_embedding(&dir, &identity, &model, action)
    })
    .await
    .map_err(|_| "无法设置向量化")??;
    crate::control(
        &app.state::<crate::Desktop>(),
        indexer::Control::RefreshVectors,
    )?;
    Ok(saved)
}

#[tauri::command]
pub async fn credential_saved(
    slot: egress::api::KeySlot,
    policy: egress::Policy,
) -> egress::Result<bool> {
    tauri::async_runtime::spawn_blocking(move || egress::api::credential_saved(slot, policy))
        .await
        .map_err(|_| "无法读取密钥状态")?
}

#[tauri::command]
pub async fn list_models(
    app: AppHandle,
    request: egress::api::ModelRequest,
) -> egress::Result<Vec<String>> {
    let dir = data_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || egress::api::list_models(&dir, request))
        .await
        .map_err(|_| "无法获取模型列表")?
}

#[derive(Default)]
pub struct Clearing(
    std::sync::Mutex<std::collections::HashMap<String, std::sync::mpsc::Sender<bool>>>,
);
impl Clearing {
    pub fn finish(&self, model: &str, ok: bool) {
        if let Some(tx) = self.0.lock().unwrap().remove(model) {
            let _ = tx.send(ok);
        }
    }
}

#[tauri::command]
pub async fn vector_storage(app: AppHandle) -> egress::Result<Vec<store::vectors::Usage>> {
    let dir = data_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || store::vectors::usage(&dir))
        .await
        .map_err(|_| "无法读取向量占用")?
        .map_err(|_| "无法读取向量占用")
}

#[tauri::command]
pub async fn clear_vectors(app: AppHandle, model: String) -> egress::Result<()> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<Clearing>();
        let (tx, rx) = std::sync::mpsc::channel();
        {
            let mut pending = state.0.lock().unwrap();
            if pending.contains_key(&model) {
                return Err("正在清理");
            }
            pending.insert(model.clone(), tx);
        }
        let sent = crate::control(
            &app.state::<crate::Desktop>(),
            indexer::Control::ClearVectors(model.clone()),
        );
        let done = sent.is_ok()
            && rx
                .recv_timeout(std::time::Duration::from_secs(60))
                .unwrap_or(false);
        if !done {
            state.finish(&model, false);
            return Err("未能清理向量，请先停用使用该模型的文件夹");
        }
        Ok(())
    })
    .await
    .map_err(|_| "未能清理向量")?
}
