// SPDX-License-Identifier: AGPL-3.0-only
use anyhow::{Result, ensure};
use std::{
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use store::{
    Reader,
    catalog::{self, Root},
};

pub fn list_roots(data: &Path) -> Result<Vec<Root>> {
    if !data.join("main.db").try_exists()? {
        return Ok(Vec::new());
    }
    Reader::open(data)?.roots()
}

pub(super) fn location(data: &Path, path: &Path) -> Result<store::projects::Location> {
    ensure!(path.symlink_metadata()?.is_dir(), "请选择文件夹");
    let path = path.canonicalize()?;
    let super::volumes::Volume { uid, mount, kind } = super::volumes::identify(&path)?;
    ensure!(
        !path.starts_with(data.canonicalize()?) || crate::guide::managed(data, &path),
        "不能索引应用数据目录"
    );
    let relative = relative_path(&mount, &path)?;
    Ok(store::projects::Location {
        kind,
        uid,
        mount: mount
            .into_os_string()
            .into_string()
            .map_err(|_| anyhow::anyhow!("卷路径编码无效"))?,
        relative,
    })
}

pub fn add_root(data: &Path, path: &Path) -> Result<i64> {
    ensure!(path.symlink_metadata()?.is_dir(), "请选择文件夹");
    if !data.join("main.db").try_exists()? {
        super::initialize(data)?;
    }
    let folder = location(data, path)?;
    let now = i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis())?;
    catalog::register_volume(
        data,
        &folder.uid,
        &folder.mount,
        &folder.relative,
        now,
        folder.kind,
    )
}

pub fn save_project(
    data: &Path,
    id: Option<i64>,
    name: String,
    paths: &[PathBuf],
) -> Result<(), String> {
    let mut folders = Vec::new();
    for (i, path) in paths.iter().enumerate() {
        if !path.is_absolute() {
            return Err(format!("第 {} 个路径需要填写完整路径", i + 1));
        }
        folders.push(
            location(data, path)
                .map_err(|_| format!("第 {} 个文件夹不可用，请检查路径和读取权限", i + 1))?,
        );
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "系统时间无效")?
        .as_millis() as i64;
    store::projects::change(
        data,
        store::projects::Change::Save {
            id,
            name,
            folders,
            now,
        },
    )
    .map_err(|_| "保存项目失败，请检查名称是否重复或稍后重试".into())
}

pub fn remove_root(data: &Path, id: i64) -> Result<()> {
    catalog::remove(data, id)
}

pub(super) fn validate_excludes(patterns: &[String]) -> Result<()> {
    for pattern in patterns {
        ensure!(
            !pattern.is_empty() && !pattern.starts_with('/'),
            "排除规则应为相对路径"
        );
        glob::Pattern::new(pattern)?;
    }
    Ok(())
}

pub fn update_root(
    data: &Path,
    id: i64,
    patterns: &[String],
    archives: Option<bool>,
    embedded: Option<bool>,
) -> Result<()> {
    validate_excludes(patterns)?;
    catalog::set_options(data, id, patterns, archives, embedded)
}

pub fn update_excludes(data: &Path, id: i64, patterns: &[String]) -> Result<()> {
    validate_excludes(patterns)?;
    catalog::set_excludes(data, id, patterns)
}

pub(crate) fn relative_path(base: &Path, path: &Path) -> Result<String> {
    path.strip_prefix(base)?
        .iter()
        .map(|part| part.to_str().ok_or_else(|| anyhow::anyhow!("路径编码无效")))
        .collect::<Result<Vec<_>>>()
        .map(|v| v.join("/"))
}

pub(crate) fn online(root: &Root) -> bool {
    root.path().is_some_and(|path| {
        path.symlink_metadata().is_ok_and(|m| m.is_dir())
            && super::volumes::identify(&path).is_ok_and(|v| v.uid == root.uid)
    })
}

/// 重新从当前卷和目录解析路径，拒绝目录穿越、符号链接和掉盘后的同名路径。
pub fn document_unchanged(path: &Path, hash: [u8; 32]) -> bool {
    crate::scan::fingerprint(path).ok() == Some(hash)
}

pub fn document_path(data: &Path, job: &store::egress::Document) -> Result<PathBuf> {
    let root = list_roots(data)?
        .into_iter()
        .find(|r| r.id == job.root && online(r))
        .ok_or_else(|| anyhow::anyhow!("目录不可用"))?;
    let base = root.path().unwrap();
    let relative = Path::new(&job.relative);
    ensure!(
        relative
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_))),
        "文件位置无效"
    );
    let path = base.join(relative);
    ensure!(
        path.symlink_metadata()?.is_file() && path.canonicalize()? == path,
        "文件位置已变更"
    );
    let kind = crate::Kind::for_path(&path);
    if job.embedded {
        ensure!(
            matches!(kind, Some(crate::Kind::Office | crate::Kind::Legacy))
                && root.embedded
                && job.page.is_some_and(|ordinal| ordinal < 200)
                && !store::Reader::open(data)?
                    .ocr_disabled()?
                    .contains(&job.root),
            "文档图片识别已停用"
        );
    } else {
        ensure!(
            matches!(kind, Some(crate::Kind::Image | crate::Kind::Pdf)),
            "文件类型无效"
        );
    }
    Ok(path)
}
