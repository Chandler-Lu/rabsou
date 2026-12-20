// SPDX-License-Identifier: AGPL-3.0-only
//! 记录前在主进程复核开关、项目与查询。库不可用时保留普通检索。
use crate::{Desktop, background, data_dir};
use rabsou::SearchSpec;
use serde::{Deserialize, Serialize};
use store::user::{Record, User};
use tauri::{AppHandle, Manager};

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Preferences {
    pub history: bool,
    pub approximate: bool,
    pub synonyms: bool,
    pub near_default: usize,
    pub facets: bool,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            history: true,
            approximate: false,
            synonyms: false,
            near_default: 10,
            facets: true,
        }
    }
}

type Result<T> = std::result::Result<T, &'static str>;
pub const FAILED: &str = "无法访问搜索历史和保存的搜索";
pub fn db(app: &AppHandle) -> Result<User> {
    User::open(&data_dir(app)?).map_err(|_| FAILED)
}

#[tauri::command]
pub async fn history_list(
    app: AppHandle,
    limit: usize,
    filter: Option<String>,
) -> Result<Vec<Record>> {
    db(&app)?
        .list(limit, filter.as_deref().unwrap_or_default())
        .map_err(|_| FAILED)
}

fn store(
    app: &AppHandle,
    spec: SearchSpec,
    total: Option<u32>,
    name: Option<&str>,
    generation: Option<u64>,
) -> Result<Record> {
    let current = app.state::<Desktop>().session()?;
    if generation.is_some_and(|g| current.status.generation != g) {
        return Err("查询已更新，请重新搜索");
    }
    spec.compile()?;
    let value = serde_json::to_value(spec).map_err(|_| FAILED)?;
    db(app)?
        .put(
            &value,
            current.status.project_id.unwrap_or(0),
            total.map(i64::from),
            name,
        )
        .map_err(|_| FAILED)
}

#[tauri::command]
pub async fn history_record(
    app: AppHandle,
    spec: SearchSpec,
    total: u32,
    generation: Option<u64>,
) -> Result<()> {
    if background::get_settings(app.state()).search.history {
        store(&app, spec, Some(total), None, generation)?;
    }
    Ok(())
}

#[tauri::command]
pub async fn saved_save(
    app: AppHandle,
    spec: SearchSpec,
    name: String,
    generation: Option<u64>,
) -> Result<Record> {
    store(&app, spec, None, Some(&name), generation)
}
#[tauri::command]
pub async fn saved_rename(app: AppHandle, id: i64, name: String) -> Result<Record> {
    db(&app)?.rename(id, &name).map_err(|_| FAILED)
}
#[tauri::command]
pub async fn saved_delete(app: AppHandle, id: i64) -> Result<()> {
    db(&app)?.delete(id, true).map_err(|_| FAILED)
}
#[tauri::command]
pub async fn history_delete(app: AppHandle, id: i64) -> Result<()> {
    db(&app)?.delete(id, false).map_err(|_| FAILED)
}
#[tauri::command]
pub async fn history_clear(app: AppHandle) -> Result<()> {
    db(&app)?.clear().map_err(|_| FAILED)
}
