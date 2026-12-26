// SPDX-License-Identifier: AGPL-3.0-only
//! 本地诊断只保存最近一次已脱敏的报告，导出路径由系统面板选择。
use crate::{
    Desktop, background,
    backup::{on_main, picker},
    history,
};
use rabsou::{Diagnosis, SearchSpec};
use std::{path::PathBuf, sync::Mutex};
use tauri::{AppHandle, Manager};

#[derive(Default)]
pub struct Reports(Mutex<(u64, Vec<u8>)>);

fn version() -> String {
    #[cfg(target_os = "macos")]
    let output = std::process::Command::new("/usr/bin/sw_vers")
        .arg("-productVersion")
        .output();
    #[cfg(windows)]
    let output = std::process::Command::new("cmd.exe")
        .args(["/d", "/c", "ver"])
        .output();
    #[cfg(not(any(windows, target_os = "macos")))]
    let output = std::process::Command::new("uname").arg("-r").output();
    let version = output
        .ok()
        .map(|v| {
            String::from_utf8_lossy(&v.stdout)
                .chars()
                .filter(|c| c.is_ascii_digit() || *c == '.')
                .take(32)
                .collect::<String>()
        })
        .unwrap_or_default();
    format!("{} {version}", std::env::consts::OS)
}

#[tauri::command]
pub async fn diagnose(
    app: AppHandle,
    generation: u64,
    path: Option<PathBuf>,
    spec: SearchSpec,
) -> Result<Option<Diagnosis>, &'static str> {
    let session = app.state::<Desktop>().session()?;
    let Some(path) = (match path {
        Some(path) => Some(path),
        None => on_main(&app, |_| picker::choose(None))?,
    }) else {
        return Ok(None);
    };
    let distance = background::get_settings(app.state()).search.near_default;
    tauri::async_runtime::spawn_blocking(move || {
        let dict = if spec
            .within
            .iter()
            .chain(std::iter::once(&spec))
            .any(|s| s.synonyms && !s.regex)
        {
            let groups = history::db(&app)?.synonyms().map_err(|_| history::FAILED)?;
            search::Dictionary::new(
                groups
                    .iter()
                    .filter(|g| g.enabled)
                    .map(|g| g.terms.as_slice()),
            )
        } else {
            search::Dictionary::default()
        };
        let mut result = session.diagnose(generation, &path, &spec, distance, &dict, version())?;
        if let Ok(status) = crate::data_dir(&app).and_then(|dir| local_models::status(&dir)) {
            result.include_models(status);
        }
        let data = app.state::<Reports>();
        let mut report = data.0.lock().unwrap();
        report.0 += 1;
        report.1 = serde_json::to_vec_pretty(&result.report).map_err(|_| "无法导出结果")?;
        result.id = report.0;
        Ok(Some(result))
    })
    .await
    .map_err(|_| "无法读取预览")?
}

#[tauri::command]
pub async fn diagnosis_save(app: AppHandle, id: u64) -> Result<Option<String>, &'static str> {
    let bytes = {
        let reports = app.state::<Reports>();
        let report = reports.0.lock().unwrap();
        if report.0 != id || report.1.is_empty() {
            return Err("查询已更新");
        }
        report.1.clone()
    };
    let Some(path) = on_main(&app, |_| picker::choose(Some("RabSou-diagnosis.json")))? else {
        return Ok(None);
    };
    if !path
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("json"))
    {
        return Err("文件扩展名与导出格式不符");
    }
    std::fs::write(&path, bytes).map_err(|_| "无法导出结果")?;
    Ok(Some(path.to_string_lossy().into_owned()))
}

#[tauri::command]
pub async fn extracted_text(
    app: AppHandle,
    generation: u64,
    file_id: i64,
    offset: usize,
) -> Result<(String, Option<usize>), &'static str> {
    let session = app.state::<Desktop>().session()?;
    tauri::async_runtime::spawn_blocking(move || session.extracted(generation, file_id, offset))
        .await
        .map_err(|_| "无法读取预览")?
}
