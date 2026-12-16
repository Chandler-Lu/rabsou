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

fn location(data: &Path, path: &Path) -> Result<store::projects::Location> {
    ensure!(path.symlink_metadata()?.is_dir(), "请选择文件夹");
    let path = path.canonicalize()?;
    let (uid, mount) = volume(&path)?;
    ensure!(
        !path.starts_with(data.canonicalize()?),
        "不能索引应用数据目录"
    );
    let relative = relative_path(&mount, &path)?;
    Ok(store::projects::Location {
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
    catalog::register(data, &folder.uid, &folder.mount, &folder.relative, now)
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

pub fn update_excludes(data: &Path, id: i64, patterns: &[String]) -> Result<()> {
    for pattern in patterns {
        ensure!(
            !pattern.is_empty() && !pattern.starts_with('/'),
            "排除规则应为相对路径"
        );
        glob::Pattern::new(pattern)?;
    }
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
            && volume(&path).is_ok_and(|(uid, _)| uid == root.uid)
    })
}

#[cfg(target_os = "macos")]
fn volume(path: &Path) -> Result<(String, PathBuf)> {
    use std::{
        ffi::{CString, OsStr},
        mem::MaybeUninit,
        os::unix::ffi::OsStrExt,
    };
    let raw = CString::new(path.as_os_str().as_bytes())?;
    let mut stat = MaybeUninit::<libc::statfs>::uninit();
    // 两个系统调用分别填充固定大小的文件系统信息和长度加 UUID 缓冲区。
    ensure!(
        unsafe { libc::statfs(raw.as_ptr(), stat.as_mut_ptr()) } == 0,
        "无法读取卷信息"
    );
    let stat = unsafe { stat.assume_init() };
    let name: Vec<u8> = stat
        .f_mntonname
        .iter()
        .copied()
        .take_while(|&b| b != 0)
        .map(|b| b as u8)
        .collect();
    let mut mount = PathBuf::from(OsStr::from_bytes(&name));
    // APFS 数据卷经系统映射后也可以从根目录访问。
    if !path.starts_with(&mount) && mount == Path::new("/System/Volumes/Data") {
        mount = PathBuf::from("/");
    }
    let mut attrs = libc::attrlist {
        bitmapcount: libc::ATTR_BIT_MAP_COUNT,
        reserved: 0,
        commonattr: 0,
        volattr: libc::ATTR_VOL_INFO | libc::ATTR_VOL_UUID,
        dirattr: 0,
        fileattr: 0,
        forkattr: 0,
    };
    let mut buf = [0u8; 20];
    let code = unsafe {
        libc::getattrlist(
            raw.as_ptr(),
            std::ptr::addr_of_mut!(attrs).cast(),
            buf.as_mut_ptr().cast(),
            buf.len(),
            0,
        )
    };
    ensure!(
        code == 0
            && u32::from_ne_bytes(buf[..4].try_into()?) == 20
            && buf[4..].iter().any(|&b| b != 0),
        "无法读取卷标识"
    );
    let uid = buf[4..]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join("");
    Ok((uid, mount))
}

#[cfg(not(target_os = "macos"))]
fn volume(path: &Path) -> Result<(String, PathBuf)> {
    let mount = path
        .ancestors()
        .last()
        .ok_or_else(|| anyhow::anyhow!("找不到卷根目录"))?;
    Ok((mount.to_string_lossy().into_owned(), mount.to_owned()))
}

/// 重新从当前卷和目录解析路径，拒绝目录穿越、符号链接和掉盘后的同名路径。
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
    ensure!(
        matches!(
            crate::Kind::for_path(&path),
            Some(crate::Kind::Image | crate::Kind::Pdf)
        ),
        "文件类型无效"
    );
    Ok(path)
}
