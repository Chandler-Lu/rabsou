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

pub fn add_root(data: &Path, path: &Path) -> Result<i64> {
    ensure!(path.symlink_metadata()?.is_dir(), "请选择文件夹");
    let path = path.canonicalize()?;
    let (uid, mount) = volume(&path)?;
    if !data.join("main.db").try_exists()? {
        super::initialize(data)?;
    }
    ensure!(
        !path.starts_with(data.canonicalize()?),
        "不能索引应用数据目录"
    );
    let relative = relative_path(&mount, &path)?;
    let now = i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis())?;
    catalog::register(
        data,
        &uid,
        mount
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("卷路径编码无效"))?,
        &relative,
        now,
    )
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
