// SPDX-License-Identifier: AGPL-3.0-only
//! 体检始终读取本机目录。界面只能选择本次报告中存在的故障项。
use crate::{
    Desktop, Update,
    backup::{on_main, picker},
    data_dir,
};
use indexer::health::{self, Item, Repair, Report, Status};
use std::{
    fs,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};
use tauri::{AppHandle, Manager, State};

const FAILED: &str = "索引体检未完成";
const REPAIR: &str = "修复未完成，请重试";
const MARKER: &str = ".session-active";

#[derive(Default)]
pub struct Health {
    check: Mutex<Option<Arc<AtomicBool>>>,
    report: Mutex<Option<Report>>,
    pending: Mutex<Option<mpsc::Sender<bool>>>,
    light: AtomicBool,
}

impl Health {
    pub fn begin(&self, dir: &Path) {
        let marker = dir.join(MARKER);
        let upgrade = store::user::prepare_release(dir).unwrap_or(true);
        self.light
            .store(upgrade || marker.is_file(), Ordering::Release);
        let _ = fs::File::create_new(marker);
    }

    pub fn finish(&self, ok: bool) {
        if let Some(tx) = self.pending.lock().unwrap().take() {
            let _ = tx.send(ok);
        }
    }

    pub fn light_check(&self, app: &AppHandle, dir: &Path) {
        if self.light.swap(false, Ordering::AcqRel)
            && dir.join("main.db").is_file()
            && search::check_index(dir, false, &AtomicBool::new(false)).is_err()
            && let Some(channel) = app.state::<Desktop>().updates.lock().unwrap().as_ref()
        {
            let _ = channel.send(Update::Health(true));
        }
    }
}

pub fn shutdown(dir: &Path) {
    let _ = fs::remove_file(dir.join(MARKER));
}

#[tauri::command]
pub fn check_stop(state: State<'_, Health>) {
    if let Some(flag) = state.check.lock().unwrap().as_ref() {
        flag.store(true, Ordering::Release);
    }
}

#[tauri::command]
pub async fn check_start(app: AppHandle) -> Result<Report, &'static str> {
    let dir = data_dir(&app)?;
    let state = app.state::<Health>();
    let stop = Arc::new(AtomicBool::new(false));
    {
        let mut current = state.check.lock().unwrap();
        if current.is_some() || state.pending.lock().unwrap().is_some() {
            return Err(FAILED);
        }
        *current = Some(stop.clone());
        state.report.lock().unwrap().take();
    }
    let result = tauri::async_runtime::spawn_blocking(move || health::inspect(&dir, &stop)).await;
    let mut current = state.check.lock().unwrap();
    current.take();
    let report = result.map_err(|_| FAILED)?.map_err(|_| FAILED)?;
    *state.report.lock().unwrap() = Some(report.clone());
    Ok(report)
}

#[tauri::command]
pub async fn check_repair(app: AppHandle, plan: Repair) -> Result<(), &'static str> {
    let dir = data_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let health = app.state::<Health>();
        let state = app.state::<Desktop>();
        if *state.paused.lock().unwrap() != (false, false) {
            return Err(REPAIR);
        }
        {
            let mut last = health.report.lock().unwrap();
            let report = last.as_ref().ok_or(REPAIR)?;
            if plan.selected.is_empty()
                || !plan.selected.iter().all(|item| {
                    report.findings.iter().any(|f| {
                        f.item == *item && matches!(f.status, Status::Cleanup | Status::Repair)
                    })
                })
            {
                return Err(REPAIR);
            }
            if plan.selected.contains(&Item::Database)
                && report.broken.contains(&store::health::Library::Main)
                && !plan.confirm_main
            {
                return Err(REPAIR);
            }
            last.take();
        }
        let mut controller = state.controller.lock().unwrap().clone();
        if let Some(worker) = controller.as_mut() {
            let (tx, rx) = mpsc::channel();
            {
                let mut pending = health.pending.lock().unwrap();
                if pending.is_some() {
                    return Err(REPAIR);
                }
                *pending = Some(tx);
            }
            if worker.send(indexer::Control::Repair(plan)).is_err() {
                health.finish(false);
            }
            if !rx.recv().unwrap_or(false) {
                return Err(REPAIR);
            }
        } else {
            if !health::repair(&dir, plan).unwrap_or(false) {
                return Err(REPAIR);
            }
            let _ = crate::publish(&app, &dir, None);
        }
        Ok(())
    })
    .await
    .map_err(|_| REPAIR)?
}

#[tauri::command]
pub async fn check_export(app: AppHandle) -> Result<bool, &'static str> {
    let payload = serde_json::to_vec_pretty(
        &app.state::<Health>()
            .report
            .lock()
            .unwrap()
            .as_ref()
            .ok_or(FAILED)?,
    )
    .map_err(|_| FAILED)?;
    let Some(path) = on_main(&app, |_| picker::choose(Some("RabSou-check.json")))? else {
        return Ok(false);
    };
    if !path
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("json"))
    {
        return Err(FAILED);
    }
    fs::write(path, payload).map_err(|_| FAILED)?;
    Ok(true)
}
