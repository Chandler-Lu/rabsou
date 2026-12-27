// SPDX-License-Identifier: AGPL-3.0-only
//! 体检报告仅携带枚举、数量和大小。
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use store::health::Library;

const CLEANUP_BYTES_PER_SECOND: u64 = 50_000_000;

#[derive(Clone, Copy, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Item {
    Database,
    Index,
    Changes,
    Orphans,
    Cache,
    Stuck,
    Temporary,
    Vacuum,
}

#[derive(Clone, Copy, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Normal,
    Cleanup,
    Repair,
    Skipped,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    pub item: Item,
    pub status: Status,
    pub count: u64,
    pub bytes: u64,
    pub seconds: u64,
    pub reread: bool,
}

#[derive(Clone, Serialize, Deserialize, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub findings: Vec<Finding>,
    pub broken: Vec<Library>,
    pub backup: bool,
    pub changes: [u64; 4],
    pub vacuum_space: u64,
}

impl Report {
    fn add(&mut self, item: Item, count: u64, bytes: u64, seconds: u64, reread: bool) {
        let status = if count == 0 {
            Status::Normal
        } else if matches!(
            item,
            Item::Orphans | Item::Cache | Item::Temporary | Item::Vacuum
        ) {
            Status::Cleanup
        } else {
            Status::Repair
        };
        self.findings.push(Finding {
            item,
            status,
            count,
            bytes,
            seconds: if count == 0 { 0 } else { seconds.max(1) },
            reread: count > 0 && reread,
        });
    }
    pub fn issues(&self) -> bool {
        self.findings
            .iter()
            .any(|f| matches!(f.status, Status::Cleanup | Status::Repair))
    }
}

#[derive(Clone, Serialize, Deserialize, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Repair {
    pub selected: Vec<Item>,
    pub confirm_main: bool,
}

fn idle(path: &Path) -> bool {
    if !path.exists() {
        return true;
    }
    path.symlink_metadata().is_ok_and(|m| m.is_file())
        && fs::File::open(path).is_ok_and(|f| f.try_lock().is_ok())
}

fn age_size(path: &Path) -> Option<u64> {
    let meta = path.symlink_metadata().ok()?;
    if meta.is_symlink() || meta.modified().ok()?.elapsed().ok()? < Duration::from_secs(86400) {
        return None;
    }
    if meta.is_file() {
        return idle(path).then_some(meta.len());
    }
    if !meta.is_dir() {
        return None;
    }
    let mut size = 0u64;
    for entry in fs::read_dir(path).ok()? {
        size = size.checked_add(age_size(&entry.ok()?.path())?)?;
    }
    Some(size)
}

fn temporary(data: &Path, include_staging: bool) -> Result<Vec<(PathBuf, u64)>> {
    let mut candidates = Vec::new();
    for item in fs::read_dir(data)? {
        let item = item?;
        if !item.file_type()?.is_dir() {
            continue;
        }
        let path = item.path();
        let name = item.file_name();
        if (include_staging
            && name == "index-next"
            && fs::read(path.join(".rabsou-rebuild")).is_ok_and(|v| v == b"RabSou"))
            || (name.to_string_lossy().starts_with(".rebuild-")
                && path.join("previous/meta.json").is_file())
        {
            candidates.push(path);
        }
    }
    let temp = std::env::temp_dir().join("rabsou-open");
    if temp.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        for item in fs::read_dir(temp)? {
            let item = item?;
            if item.file_name().to_string_lossy().starts_with("copy-")
                && item.file_type()?.is_dir()
                && item
                    .path()
                    .join(".rabsou")
                    .symlink_metadata()
                    .is_ok_and(|m| m.is_file())
            {
                candidates.push(item.path());
            }
        }
    }
    if !data.join("models").is_symlink()
        && !data.join("models/embedding").is_symlink()
        && idle(&data.join(".local-models.lock"))
    {
        for id in ["medium", "small", local_models::BGE, local_models::E5] {
            let model = local_models::builtin(data, id).map_err(anyhow::Error::msg)?;
            if !model.dir.symlink_metadata().is_ok_and(|m| m.is_dir())
                || !idle(&model.dir.join(".install"))
            {
                continue;
            }
            for asset in model.assets {
                let path = asset.partial(&model.dir);
                if !candidates.contains(&path) {
                    candidates.push(path);
                }
            }
        }
    }
    Ok(candidates
        .into_iter()
        .filter_map(|p| Some((p.clone(), age_size(&p)?)))
        .collect())
}

pub fn inspect(data: &Path, stop: &Arc<AtomicBool>) -> Result<Report> {
    let data = data.canonicalize()?;
    let idle = idle(&data.join(".writer.lock"));
    let storage = store::health::inspect(&data, stop, idle, &local_models::missing_model(&data))?;
    let mut report = Report {
        broken: storage.broken,
        backup: store::health::has_backup(&data),
        vacuum_space: storage.vacuum_space as u64,
        ..Default::default()
    };
    let damaged = report.broken.contains(&Library::Main);
    report.add(
        Item::Database,
        report.broken.len() as u64,
        0,
        if damaged { 60 } else { 1 },
        damaged,
    );
    if !damaged && data.join("main.db").is_file() {
        let db = store::Reader::open(&data)?;
        let invalid = search::check_index(&data, true, stop).is_err();
        ensure!(!stop.load(Ordering::Relaxed), "已停止体检");
        report.add(
            Item::Index,
            invalid as u64,
            0,
            db.text_count()? as u64 / 2000,
            false,
        );
        report.changes = crate::scan::changes(&data, &db, stop)?;
    } else {
        report.add(Item::Index, 0, 0, 0, false);
    }
    let changed: u64 = report.changes[..3].iter().sum();
    report.add(
        Item::Changes,
        changed,
        0,
        changed.div_ceil(5),
        report.changes[0] + report.changes[1] > 0,
    );
    report.add(
        Item::Orphans,
        storage.orphan.0 as u64,
        storage.orphan.1 as u64,
        storage.orphan.0 as u64 / 1000,
        false,
    );
    report.add(
        Item::Cache,
        storage.cache.0 as u64,
        storage.cache.1 as u64,
        // 清理时会重新核对缓存。批量删除按数据量估算，沿用数据库整理的速率。
        storage.cache_scan.as_secs() + (storage.cache.1 as u64).div_ceil(CLEANUP_BYTES_PER_SECOND),
        false,
    );
    report.add(
        Item::Stuck,
        storage.stuck as u64,
        0,
        storage.stuck as u64,
        true,
    );
    let temp = temporary(&data, idle)?;
    report.add(
        Item::Temporary,
        temp.len() as u64,
        temp.iter().map(|(_, n)| n).sum(),
        1,
        false,
    );
    report.add(
        Item::Vacuum,
        storage.free.0 as u64,
        storage.free.1 as u64,
        report.vacuum_space / CLEANUP_BYTES_PER_SECOND,
        false,
    );
    if damaged {
        for item in &mut report.findings {
            if !matches!(item.item, Item::Database | Item::Temporary | Item::Vacuum) {
                item.status = Status::Skipped;
            }
        }
    }
    ensure!(!stop.load(Ordering::Relaxed), "已停止体检");
    Ok(report)
}

pub fn repair(data: &Path, plan: Repair) -> std::io::Result<bool> {
    super::run_job(super::Request::Repair(data.to_owned(), plan))
}

pub(crate) fn apply(data: &Path, plan: &Repair) -> Result<bool> {
    ensure!(!plan.selected.is_empty(), "请选择修复项");
    let selected = |kind| plan.selected.contains(&kind);
    let mut scan = selected(Item::Stuck) || selected(Item::Changes);
    if selected(Item::Database) {
        let state = store::health::inspect(
            data,
            &Arc::default(),
            true,
            &local_models::missing_model(data),
        )?;
        ensure!(
            !state.broken.contains(&Library::Main) || plan.confirm_main,
            "重建原文库需要单独确认"
        );
        ensure!(
            !state.broken.contains(&Library::User) || store::health::has_backup(data),
            "个人库缺少有效备份"
        );
        let main = state.broken.contains(&Library::Main);
        let vectors = data.join("vectors.db").is_file();
        for kind in state.broken {
            if main && kind == Library::Vectors {
                continue;
            }
            store::health::replace_damaged(data, kind, plan.confirm_main)?;
            scan |= kind == Library::Main;
            if kind == Library::Main {
                if vectors {
                    store::initialize_vectors(data)?;
                }
                let _writer = store::Writer::open(data)?;
                search::rebuild_index(data)?;
            }
        }
    }
    let mut writer = store::Writer::open(data)?;
    if selected(Item::Orphans) {
        writer.clean_orphans()?;
    }
    if selected(Item::Cache) {
        writer.clean_cache(data, &local_models::missing_model(data))?;
    }
    if selected(Item::Stuck) {
        writer.reset_stuck()?;
    }
    if selected(Item::Temporary) {
        for (path, _) in temporary(data, true)? {
            if path.symlink_metadata()?.is_dir() {
                fs::remove_dir_all(path)?;
            } else {
                fs::remove_file(path)?;
            }
        }
    }
    if selected(Item::Index) {
        search::rebuild_index(data)?;
    } else if selected(Item::Orphans) {
        search::synchronize(data)?;
    }
    if selected(Item::Vacuum) {
        writer.compact(data)?;
    }
    Ok(scan)
}
