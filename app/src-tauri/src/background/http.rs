// SPDX-License-Identifier: AGPL-3.0-only
//! 与 MCP 共用索引授权。普通设置和备份导入均保留本机监听状态。
use super::{Background, McpEdit, persist};
use egress::{
    Result,
    loopback::{Reply, Server},
};
use rabsou_cli::tools::Library;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{path::Path, sync::Mutex};
use tauri::{AppHandle, State};

#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub(super) struct Config {
    enabled: bool,
    port: u16,
}

#[derive(Serialize)]
pub(crate) struct Status {
    #[serde(flatten)]
    config: Config,
    #[serde(skip_serializing_if = "Option::is_none")]
    token: Option<String>,
}

fn route(dir: &Path, path: &str, args: Value) -> Result<Reply> {
    let library = Library::open(dir.to_owned(), None);
    let data = match path {
        "/v1/projects" => json!({"projects":library.projects()}),
        "/v1/search" => library.call("rabsou_search", args)?,
        "/v1/page" => return Ok(Reply::Png(library.page(args)?.png)),
        "/v1/read" => library.call("rabsou_read", args)?,
        _ => return Err("未知工具"),
    };
    Ok(Reply::Json(data))
}

fn prepare(dir: &Path, port: u16) -> Result<Server> {
    let dir = dir.to_owned();
    Server::prepare(port, move |path, args| route(&dir, path, args))
}

pub(super) fn restore(dir: &Path, state: &mut Background) {
    let http = &mut state.settings.http;
    if http.enabled {
        match prepare(dir, http.port) {
            Ok(server) => {
                http.port = server.port;
                server.activate();
                state.server = Some(server);
            }
            Err(e) => {
                http.enabled = false;
                state.settings.warning = Some(e)
            }
        }
    }
}

#[tauri::command]
pub(crate) fn http_get(state: State<'_, Mutex<Background>>, reveal: bool) -> Status {
    let state = state.lock().unwrap();
    Status {
        config: state.settings.http,
        token: state
            .server
            .as_ref()
            .filter(|_| reveal)
            .map(Server::copy_token),
    }
}

#[tauri::command]
pub(crate) fn http_set(
    app: AppHandle,
    state: State<'_, Mutex<Background>>,
    enabled: bool,
    port: u16,
    project_ids: Option<Vec<i64>>,
) -> Result<Status> {
    let dir = crate::data_dir(&app)?;
    let mut state = state.lock().unwrap();
    let mut settings = state.settings.clone();
    let next = if enabled && state.server.as_ref().is_none_or(|s| s.port != port) {
        Some(prepare(&dir, port)?)
    } else {
        None
    };
    settings.http = Config {
        enabled,
        port: next.as_ref().map_or(port, |s| s.port),
    };
    persist(
        &dir,
        &state.settings,
        &settings,
        project_ids.map(|project_ids| McpEdit { project_ids }),
    )?;
    if !enabled || next.is_some() {
        state.server = next;
        if let Some(server) = &state.server {
            server.activate()
        }
    }
    state.settings = settings;
    Ok(Status {
        config: state.settings.http,
        token: None,
    })
}

#[tauri::command]
pub(crate) fn http_token_reset(state: State<'_, Mutex<Background>>) -> Result<()> {
    let state = state.lock().unwrap();
    state.server.as_ref().ok_or("本地 HTTP 接口已关闭")?.reset()
}

#[cfg(test)]
mod tests {
    use super::*;
    use store::{
        Input, Writer,
        catalog::{FileMeta, VolumeKind},
        projects::{self, Change, Location},
    };
    #[test]
    fn http_matches_mcp_and_observes_revocation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        drop(Writer::create(path).unwrap());
        projects::change(
            path,
            Change::Save {
                id: None,
                name: "例".into(),
                now: 0,
                folders: vec![Location {
                    uid: "mock".into(),
                    kind: VolumeKind::Internal,
                    mount: "mock-volume".into(),
                    relative: "一".into(),
                }],
            },
        )
        .unwrap();
        Writer::open(path)
            .unwrap()
            .transaction(|tx| {
                let text = tx.put(Input::plain("合成检索正文"))?;
                tx.save_file(
                    &FileMeta {
                        root: 1,
                        relative: "一.txt".into(),
                        size: 16,
                        mtime: 1,
                        ctime: 1,
                    },
                    "一.txt",
                    Ok((text, false)),
                    0,
                )
            })
            .unwrap();
        search::synchronize(path).unwrap();
        projects::set_mcp_projects(path, &[1]).unwrap();
        let call = |url: &str, args: Value| match route(path, url, args).unwrap() {
            Reply::Json(data) => data,
            _ => panic!(),
        };
        assert_eq!(
            call("/v1/projects", Value::Null),
            json!({"projects":["例"]})
        );
        let mcp = Library::open(path.to_owned(), None);
        let args = json!({"query":"检索"});
        let result = call("/v1/search", args.clone());
        assert_eq!(
            result.to_string(),
            mcp.call("rabsou_search", args).unwrap().to_string()
        );
        let read = json!({"sourceId":result["hits"][0]["sourceId"]});
        assert_eq!(
            call("/v1/read", read.clone()),
            mcp.call("rabsou_read", read.clone()).unwrap()
        );
        projects::set_mcp_projects(path, &[]).unwrap();
        assert!(route(path, "/v1/read", read).is_err());
        assert_eq!(call("/v1/projects", Value::Null), json!({"projects":[]}));
    }

    #[test]
    fn http_stays_off_by_default_and_cannot_be_enabled_by_import() {
        let local = super::super::Settings::default();
        assert!(!local.http.enabled);
        let mut from = local.clone();
        from.http = Config {
            enabled: true,
            port: 51111,
        };
        assert_eq!(
            local.patched(from.import_patch(true).unwrap()).http,
            local.http
        );
        assert_eq!(
            from.patched(local.import_patch(true).unwrap()).http,
            from.http
        );
    }
}
