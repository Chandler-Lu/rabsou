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
    let current = app.state::<Desktop>().display_session()?;
    if current.status.project_id.is_none() {
        return Err("请先选择项目");
    }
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

use crate::backup::{on_main, picker};
use store::user::Synonyms;
const BAD_GROUP: &str = "每组请输入 2 到 16 个不同的同义词";
const FILE_ERROR: &str = "无法读写同义词表，请检查文件和访问权限";

#[tauri::command]
pub async fn synonyms_list(app: AppHandle) -> Result<Vec<Synonyms>> {
    db(&app)?.synonyms().map_err(|_| FAILED)
}
#[tauri::command]
pub async fn synonyms_save(app: AppHandle, groups: Vec<Synonyms>) -> Result<Vec<Synonyms>> {
    let mut db = db(&app)?;
    db.save_synonyms(&groups).map_err(|_| BAD_GROUP)?;
    db.synonyms().map_err(|_| FAILED)
}

#[tauri::command]
pub async fn synonyms_import(app: AppHandle) -> Result<Option<usize>> {
    let Some(path) = on_main(&app, |_| picker::choose(None))? else {
        return Ok(None);
    };
    let source = std::fs::read_to_string(path).map_err(|_| FILE_ERROR)?;
    let mut all = db(&app)?.synonyms().map_err(|_| FAILED)?;
    let old = all.len();
    for group in Synonyms::decode(&source).map_err(|_| BAD_GROUP)? {
        if !all.iter().any(|v| v.terms == group.terms) {
            all.push(group);
        }
    }
    db(&app)?.save_synonyms(&all).map_err(|_| FAILED)?;
    Ok(Some(all.len() - old))
}

#[tauri::command]
pub async fn synonyms_export(app: AppHandle) -> Result<Option<usize>> {
    let Some(path) = on_main(&app, |_| picker::choose(Some("RabSou.txt")))? else {
        return Ok(None);
    };
    let groups = db(&app)?.synonyms().map_err(|_| FAILED)?;
    std::fs::write(path, Synonyms::encode(&groups).map_err(|_| BAD_GROUP)?)
        .map_err(|_| FILE_ERROR)?;
    Ok(Some(groups.len()))
}
