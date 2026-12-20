// SPDX-License-Identifier: AGPL-3.0-only
use crate::{
    Desktop,
    background::{self, Language},
    backup::{on_main, picker},
};
use indexer::export::{Format, Labels, ZH, now};
use serde::Serialize;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use tauri::{AppHandle, Manager, State, ipc::Channel};

#[derive(Default)]
pub struct Transfer(Mutex<Option<Arc<AtomicBool>>>);
#[derive(Clone, Serialize)]
pub struct Progress {
    done: usize,
    total: usize,
}
#[derive(Serialize)]
pub struct Output {
    path: String,
    rows: usize,
}

fn labels(language: Language) -> (&'static str, Labels) {
    match language {
        Language::En => (
            "RabSou results",
            Labels {
                headers: [
                    "No.",
                    "File name",
                    "Full path",
                    "Relative path",
                    "Type",
                    "Size (bytes)",
                    "Modified",
                    "Score",
                    "Matches",
                    "Match type",
                    "Offline",
                    "First excerpt",
                ],
                sheets: ["Results", "Search criteria"],
                modes: ["Exact", "Approximate"],
                yes_no: ["No", "Yes"],
                info: [
                    "Query",
                    "Options and filters",
                    "Project",
                    "Exported",
                    "Results",
                ],
            },
        ),
        Language::Ja => (
            "RabSou 検索結果",
            Labels {
                headers: [
                    "番号",
                    "ファイル名",
                    "フルパス",
                    "相対パス",
                    "種類",
                    "サイズ（バイト）",
                    "更新日時",
                    "関連度",
                    "一致数",
                    "一致の種類",
                    "オフライン",
                    "最初の抜粋",
                ],
                sheets: ["検索結果", "検索条件"],
                modes: ["完全一致", "あいまい一致"],
                yes_no: ["いいえ", "はい"],
                info: [
                    "検索語",
                    "オプションと絞り込み条件",
                    "プロジェクト",
                    "書き出し日時",
                    "結果件数",
                ],
            },
        ),
        Language::Traditional => (
            "兔搜結果",
            Labels {
                headers: [
                    "編號",
                    "檔名",
                    "完整路徑",
                    "專案相對路徑",
                    "類型",
                    "大小（位元組）",
                    "修改時間",
                    "相關性",
                    "符合次數",
                    "比對方式",
                    "是否離線",
                    "第一段摘錄",
                ],
                sheets: ["搜尋結果", "搜尋條件"],
                modes: ["精確", "近似"],
                yes_no: ["否", "是"],
                info: ["搜尋文字", "選項與篩選條件", "專案", "匯出時間", "結果數"],
            },
        ),
        _ => ("兔搜结果", ZH),
    }
}

#[tauri::command]
pub fn cancel_export(state: State<'_, Transfer>) {
    if let Some(stop) = state.0.lock().unwrap().as_ref() {
        stop.store(true, Ordering::Relaxed);
    }
}

#[tauri::command]
pub async fn export_results(
    app: AppHandle,
    query_id: u64,
    format: Format,
    on_progress: Channel<Progress>,
) -> Result<Option<Output>, &'static str> {
    let session = app.state::<Desktop>().display_session()?;
    let title = session.export_title(query_id, format)?;
    let (prefix, labels) = labels(background::get_settings(app.state()).locale());
    let ext = if format == Format::Csv { "csv" } else { "xlsx" };
    let date = now()
        .chars()
        .take(16)
        .collect::<String>()
        .replace(['-', ':'], "")
        .replace(' ', "-");
    let filename = format!("{prefix}_{title}_{date}.{ext}");
    let Some(mut path) = on_main(&app, move |_| picker::choose(Some(&filename)))? else {
        return Ok(None);
    };
    if path.extension().is_none() {
        path.set_extension(ext);
        if path.exists() {
            return Err("文件已存在，请重新选择文件名");
        }
    }
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(ext))
    {
        return Err("文件扩展名与导出格式不符");
    }
    let stop = Arc::new(AtomicBool::new(false));
    let state = app.state::<Transfer>();
    {
        let mut task = state.0.lock().unwrap();
        if task.is_some() {
            return Err("正在导出结果");
        }
        *task = Some(stop.clone());
    }
    let result = tauri::async_runtime::spawn_blocking(move || {
        let rows = session.export(query_id, &path, format, &labels, &stop, |done, total| {
            if on_progress.send(Progress { done, total }).is_err() {
                stop.store(true, Ordering::Relaxed);
            }
        })?;
        Ok(Some(Output {
            path: path.to_string_lossy().into_owned(),
            rows,
        }))
    })
    .await;
    state.0.lock().unwrap().take();
    result.map_err(|_| "无法导出结果")?
}
