// SPDX-License-Identifier: AGPL-3.0-only
//! 备份只在主进程内解密，界面只能拿到导入摘要。
mod crypto;
pub(crate) mod picker;
use crate::{
    background::{self, Settings},
    data_dir, models,
};
use egress::{Result, backup::Services};
use indexer::migration::Paths;
use ocr::models::Preferences;
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Mutex, mpsc},
};
use tauri::{AppHandle, Manager, State};
use zeroize::Zeroizing;

const OS: &str = std::env::consts::OS;
const FAILED: &str = "设置迁移未完成，请重试";
const READ: &str = "无法读取设置备份";
const WRITE: &str = "无法写入设置备份，请检查所选位置";
const INVALID: &str = "备份内容或版本无效";
const SELECT: &str = "请重新选择备份文件";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Backup {
    platform: String,
    desktop: Settings,
    ocr: Preferences,
    services: Services,
    projects: Option<Paths>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    library: Option<store::user::Library>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Preview {
    platform: String,
    same_platform: bool,
    keys: usize,
    global: egress::Mode,
    image: egress::Image,
    embedded: Option<egress::Image>,
    pdf: egress::Pdf,
    trusted: Vec<String>,
    endpoints: Vec<String>,
    projects: Vec<(String, Vec<String>)>,
}

#[derive(Serialize)]
pub(super) struct Applied {
    missing: usize,
    restart: bool,
}

enum Selection {
    File(Vec<u8>),
    Ready(Box<Backup>),
}
#[derive(Default)]
pub(super) struct Pending(Mutex<Option<Selection>>);

fn home(app: &AppHandle) -> Option<PathBuf> {
    app.path().home_dir().ok()?.canonicalize().ok()
}

pub(crate) fn on_main<T: Send + 'static>(
    app: &AppHandle,
    run: impl FnOnce(AppHandle) -> Result<T> + Send + 'static,
) -> Result<T> {
    let (tx, rx) = mpsc::sync_channel(1);
    let handle = app.clone();
    app.run_on_main_thread(move || {
        let _ = tx.send(run(handle));
    })
    .map_err(|_| FAILED)?;
    rx.recv().map_err(|_| FAILED)?
}

impl Backup {
    fn encode(&self, password: &str) -> Result<Vec<u8>> {
        crypto::seal(
            Zeroizing::new(serde_json::to_vec(self).map_err(|_| WRITE)?),
            password,
        )
    }

    fn decode(bytes: &[u8], password: &str) -> Result<Self> {
        let raw = crypto::open(bytes, password)?;
        let mut data: Self = serde_json::from_slice(&raw).map_err(|_| INVALID)?;
        if !matches!(data.platform.as_str(), "windows" | "macos") {
            return Err(INVALID);
        }
        data.desktop.import_patch(data.platform == OS)?;
        data.services.validate()?;
        if let Some(projects) = &data.projects {
            projects.validate().map_err(|_| INVALID)?;
        }
        if let Some(library) = &data.library {
            for saved in &library.saved {
                let spec: rabsou::SearchSpec =
                    serde_json::from_value(saved.spec.clone()).map_err(|_| INVALID)?;
                if saved.name.trim().is_empty() || spec.compile().is_err() {
                    return Err(INVALID);
                }
            }
            if library
                .synonyms
                .iter()
                .any(|group| group.clean_terms().is_err())
            {
                return Err(INVALID);
            }
        }
        Ok(data)
    }

    fn preview(&self) -> Preview {
        let policy = self.services.policy();
        let endpoints = [
            policy.endpoint.as_str(),
            policy.embedded.as_ref().map_or("", |c| c.endpoint.as_str()),
            policy.pdf_endpoint.as_str(),
            policy.chat.endpoint.as_str(),
            policy.embedding.endpoint.as_str(),
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
        Preview {
            platform: self.platform.clone(),
            same_platform: self.platform == OS,
            keys: self.services.count(),
            global: policy.global,
            image: policy.image,
            embedded: policy.embedded.as_ref().map(|c| c.image),
            pdf: policy.pdf,
            trusted: policy.trusted.clone(),
            endpoints,
            projects: self
                .projects
                .iter()
                .flat_map(|p| &p.items)
                .map(|p| {
                    (
                        p.name.clone(),
                        p.folders.iter().map(|f| f.path.clone()).collect(),
                    )
                })
                .collect(),
        }
    }

    fn apply(mut self, app: &AppHandle, include_projects: bool) -> Result<Applied> {
        let dir = data_dir(app)?;
        app.state::<models::Transfer>().idle()?;
        let projects = if include_projects {
            self.projects.take()
        } else {
            None
        };
        let projects = projects
            .map(|p| p.locate(&dir, home(app).as_deref()))
            .transpose()
            .map_err(|_| "无法检查项目路径")?;
        let missing = projects
            .iter()
            .flat_map(|p| &p.items)
            .flat_map(|p| &p.folders)
            .filter(|(_, loc)| loc.is_none())
            .count();
        let old = background::get_settings(app.state());
        let original = local_models::selected_ocr(&dir)?;
        let patch = self.desktop.import_patch(self.platform == OS)?;
        background::set_settings(app.clone(), patch)?;
        // 凭据保存失败时回滚桌面和 OCR。项目路径与外发策略最后在同一个事务中提交。
        let result = local_models::select(
            &dir,
            local_models::Kind::Ocr,
            Some(local_models::ocr_id(self.ocr.model)),
        )
        .and_then(|()| self.services.restore(&dir, projects));
        if let Err(err) = result {
            let desktop = old
                .import_patch(true)
                .and_then(|patch| background::set_settings(app.clone(), patch));
            if local_models::select(&dir, local_models::Kind::Ocr, Some(&original)).is_err()
                || desktop.is_err()
            {
                return Err("导入失败，部分设置未能还原，请检查本机设置");
            }
            return Err(err);
        }
        if let Some(library) = self.library {
            store::user::User::open(&dir)
                .and_then(|mut db| db.restore(&library))
                .map_err(|_| "设置已导入，保存的搜索和同义词导入失败")?;
        }
        let sent = crate::control(
            &app.state(),
            indexer::Control::Plan(self.services.policy().plan()),
        );
        let published = crate::publish(app, &dir, None);
        Ok(Applied {
            missing,
            restart: sent.is_err() || published.is_err(),
        })
    }
}

fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file =
        tempfile::NamedTempFile::new_in(path.parent().ok_or(WRITE)?).map_err(|_| WRITE)?;
    file.write_all(bytes).map_err(|_| WRITE)?;
    file.as_file().sync_all().map_err(|_| WRITE)?;
    file.persist(path).map_err(|_| WRITE)?;
    Ok(())
}

#[tauri::command]
pub(super) async fn export_settings(
    app: AppHandle,
    password: String,
    include_keys: bool,
    include_library: Option<bool>,
    include_projects: bool,
) -> Result<Option<usize>> {
    let password = Zeroizing::new(password);
    if password.trim().chars().count() < 8 {
        return Err("备份密码至少需要 8 个字符");
    }
    tauri::async_runtime::spawn_blocking(move || {
        let Some(mut path) = on_main(&app, |_| picker::choose(Some("RabSou.rabsou")))? else {
            return Ok(None);
        };
        if path.extension().is_none() {
            path.set_extension("rabsou");
            if path.exists() {
                return Err("文件已存在，请重新选择文件名");
            }
        }
        if !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("rabsou"))
        {
            return Err("请使用 .rabsou 扩展名");
        }
        let dir = data_dir(&app)?;
        let backup = Backup {
            platform: OS.into(),
            library: include_library
                .unwrap_or(true)
                .then(|| store::user::User::open(&dir)?.library())
                .transpose()
                .map_err(|_| READ)?,
            desktop: background::get_settings(app.state()).portable(),
            ocr: Preferences {
                model: local_models::ocr_model(&local_models::selected_ocr(&dir)?)
                    .unwrap_or_default(),
            },
            projects: include_projects
                .then(|| Paths::capture(&dir, home(&app).as_deref()))
                .transpose()
                .map_err(|_| "读取项目路径失败")?,
            services: Services::capture(&dir, include_keys)?,
        };
        write(&path, &backup.encode(&password)?)?;
        Ok(Some(backup.services.count()))
    })
    .await
    .map_err(|_| FAILED)?
}

#[tauri::command]
pub(super) async fn select_backup(app: AppHandle) -> Result<bool> {
    tauri::async_runtime::spawn_blocking(move || {
        cancel_backup(app.state());
        let Some(path) = on_main(&app, |_| picker::choose(None))? else {
            return Ok(false);
        };
        if !path.is_file() {
            return Err(READ);
        }
        let mut bytes = Vec::new();
        File::open(path)
            .map_err(|_| READ)?
            .take(crypto::MAX as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| READ)?;
        crypto::check(&bytes)?;
        *app.state::<Pending>().0.lock().unwrap() = Some(Selection::File(bytes));
        Ok(true)
    })
    .await
    .map_err(|_| FAILED)?
}

#[tauri::command]
pub(super) async fn preview_backup(app: AppHandle, password: String) -> Result<Preview> {
    let password = Zeroizing::new(password);
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<Pending>();
        let mut selection = state.0.lock().unwrap();
        let Some(Selection::File(bytes)) = selection.as_ref() else {
            return Err(SELECT);
        };
        let backup = Backup::decode(bytes, &password)?;
        let preview = backup.preview();
        *selection = Some(Selection::Ready(Box::new(backup)));
        Ok(preview)
    })
    .await
    .map_err(|_| FAILED)?
}

#[tauri::command]
pub(super) fn cancel_backup(state: State<'_, Pending>) {
    state.0.lock().unwrap().take();
}

#[tauri::command]
pub(super) async fn import_settings(app: AppHandle, include_projects: bool) -> Result<Applied> {
    let Some(Selection::Ready(backup)) = app.state::<Pending>().0.lock().unwrap().take() else {
        return Err(SELECT);
    };
    tauri::async_runtime::spawn_blocking(move || backup.apply(&app, include_projects))
        .await
        .map_err(|_| FAILED)?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_with_optional_paths_keeps_local_rules_and_missing_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("source");
        let target = tmp.path().join("target");
        let folder = tmp.path().join("folder");
        let missing = tmp.path().join("missing");
        for p in [&source, &target] {
            drop(store::Writer::create(p).unwrap());
        }
        for p in [&folder, &missing] {
            std::fs::create_dir(p).unwrap();
        }
        indexer::save_project(
            &source,
            None,
            "临时项目".into(),
            &[folder.clone(), missing.clone()],
        )
        .unwrap();
        indexer::save_project(
            &target,
            None,
            "临时项目".into(),
            std::slice::from_ref(&folder),
        )
        .unwrap();
        let root = indexer::list_roots(&target).unwrap()[0].id;
        indexer::update_excludes(&target, root, &["*.tmp".into()]).unwrap();
        let mut saved = Backup {
            platform: "macos".into(),
            desktop: Default::default(),
            ocr: Default::default(),
            services: Services::capture(&source, false).unwrap(),
            projects: None,
            library: None,
        };
        assert!(saved.preview().projects.is_empty());
        saved.projects = Some(Paths::capture(&source, None).unwrap());
        let password = "临时文件往返测试密码";
        let mut legacy = serde_json::to_value(&saved).unwrap();
        legacy["desktop"].as_object_mut().unwrap().remove("search");
        legacy["desktop"]
            .as_object_mut()
            .unwrap()
            .remove("language");
        let bytes = crypto::legacy(
            Zeroizing::new(serde_json::to_vec(&legacy).unwrap()),
            password,
        )
        .unwrap();
        let old = Backup::decode(&bytes, password).unwrap();
        assert!(old.library.is_none() && old.desktop.search.history);
        let encoded = saved.encode(password).unwrap();
        std::fs::remove_dir(missing).unwrap();
        let mut decoded = Backup::decode(&encoded, password).unwrap();
        let resolved = decoded
            .projects
            .take()
            .unwrap()
            .locate(&target, None)
            .unwrap();
        decoded.services.restore(&target, Some(resolved)).unwrap();
        let db = store::Reader::open(&target).unwrap();
        let items = db.projects().unwrap();
        assert_eq!(items.items.len(), 1);
        let current = items.current().unwrap();
        assert_eq!((current.roots.len(), current.missing.len()), (1, 1));
        assert!(db.roots().unwrap()[0].excludes == ["*.tmp"]);
        indexer::migration::resolve(&target, current.id, current.missing[0].path.clone(), None)
            .unwrap();
        assert!(
            store::Reader::open(&target)
                .unwrap()
                .projects()
                .unwrap()
                .current()
                .unwrap()
                .missing
                .is_empty()
        );
    }

    #[test]
    fn encrypted_file_has_platform_and_preview_never_returns_keys() {
        let backup:Backup=serde_json::from_value(serde_json::json!({
            "platform":"windows",
            "desktop":{"background":true,"shortcut":"Alt+Space"},
            "ocr":{"model":"small","download":false},
            "services":{"policy":{"chat":{"endpoint":"https://sample.test/v1/responses","model":"a"}},"keys":["synthetic-only",null,null,null]},
            "projects":{"active":"示例","items":[{"name":"示例","folders":[]}]}
        })).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("settings.rabsou");
        let password = "合成备份测试用密码";
        write(&file, &backup.encode(password).unwrap()).unwrap();
        let bytes = std::fs::read(file).unwrap();
        let restored = Backup::decode(&bytes, password).unwrap();
        assert_eq!(
            serde_json::to_value(restored.ocr).unwrap(),
            serde_json::json!({"model":"small"})
        );
        let preview = restored.preview();
        assert_eq!(preview.platform, "windows");
        assert_eq!(preview.same_platform, cfg!(windows));
        assert_eq!((preview.projects.len(), preview.keys), (1, 1));
        assert!(
            !serde_json::to_string(&preview)
                .unwrap()
                .contains("synthetic-only")
        );
        assert!(!String::from_utf8_lossy(&bytes).contains("synthetic-only"));
    }
}
