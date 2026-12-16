// SPDX-License-Identifier: AGPL-3.0-only
//! Windows 使用系统卷 GUID 识别本地盘，映射盘按共享地址识别。
use super::*;
use std::os::windows::ffi::OsStrExt;
use windows_sys::Win32::{
    NetworkManagement::WNet::WNetGetConnectionW,
    Storage::FileSystem::{
        GetDriveTypeW, GetLogicalDrives, GetVolumeNameForVolumeMountPointW, GetVolumePathNameW,
    },
};

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

fn decoded(buffer: &[u16]) -> Result<String> {
    Ok(String::from_utf16(
        buffer.split(|c| *c == 0).next().unwrap_or_default(),
    )?)
}

pub(super) fn identify(path: &Path) -> Result<Volume> {
    let first = path
        .ancestors()
        .last()
        .ok_or_else(|| anyhow::anyhow!("找不到卷根目录"))?;
    let mut name = first.to_string_lossy().to_string();
    if let Some(unc) = name.strip_prefix(r"\\?\UNC\") {
        name = format!(r"\\{unc}");
    } else if let Some(drive) = name.strip_prefix(r"\\?\") {
        name = drive.to_string();
    }
    if name.starts_with(r"\\") {
        return Ok(Volume {
            uid: share("smb", &name)?,
            mount: first.into(),
            kind: VolumeKind::Network,
        });
    }
    // DRIVE_REMOTE 的设备名不带反斜杠。仅查询操作系统已有的连接。
    let drive = unsafe { GetDriveTypeW(wide(Path::new(&name)).as_ptr()) };
    if drive == 4 {
        let mut buf = vec![0u16; 32768];
        let mut len = buf.len() as u32;
        let local = wide(Path::new(name.trim_end_matches('\\')));
        ensure!(
            unsafe { WNetGetConnectionW(local.as_ptr(), buf.as_mut_ptr(), &mut len) } == 0,
            "无法读取映射盘"
        );
        return Ok(Volume {
            uid: share("smb", &decoded(&buf)?)?,
            mount: first.into(),
            kind: VolumeKind::Network,
        });
    }
    let mut root = vec![0u16; 32768];
    ensure!(
        unsafe { GetVolumePathNameW(wide(path).as_ptr(), root.as_mut_ptr(), root.len() as u32) }
            != 0,
        "无法读取挂载点"
    );
    let mut guid = [0u16; 64];
    ensure!(
        unsafe { GetVolumeNameForVolumeMountPointW(root.as_ptr(), guid.as_mut_ptr(), 64) } != 0,
        "无法读取卷标识"
    );
    let uid = decoded(&guid)?.to_ascii_lowercase();
    // 外置 SSD 也可能报告为固定磁盘。系统盘以外按移动卷的保守策略核对。
    let internal = drive == 3
        && std::env::var("SystemDrive")
            .is_ok_and(|d| name.trim_end_matches('\\').eq_ignore_ascii_case(&d));
    let kind = if internal {
        VolumeKind::Internal
    } else {
        VolumeKind::Removable
    };
    Ok(Volume {
        uid,
        mount: PathBuf::from(decoded(&root)?),
        kind,
    })
}

pub(super) fn mounted() -> Result<Vec<Volume>> {
    let mask = unsafe { GetLogicalDrives() };
    ensure!(mask != 0, "无法获取盘符");
    let mut list = Vec::new();
    for n in 0u8..26 {
        if mask & (1u32 << n) == 0 {
            continue;
        }
        let path = PathBuf::from(format!(r"\\?\{}:\", char::from(b'A' + n)));
        if let Ok(volume) = identify(&path) {
            list.push(volume)
        }
    }
    connected(&mut list);
    Ok(list)
}

/// 只枚举系统已经连接的共享，补上没有分配盘符的 UNC 目录。
fn connected(list: &mut Vec<Volume>) {
    use windows_sys::Win32::NetworkManagement::WNet::{
        NETRESOURCEW, RESOURCE_CONNECTED, RESOURCETYPE_DISK, WNetCloseEnum, WNetEnumResourceW,
        WNetOpenEnumW,
    };
    let mut handle = std::ptr::null_mut();
    if unsafe {
        WNetOpenEnumW(
            RESOURCE_CONNECTED,
            RESOURCETYPE_DISK,
            0,
            std::ptr::null(),
            &mut handle,
        )
    } != 0
    {
        return;
    }
    let mut buffer = vec![0usize; 8192];
    loop {
        let mut count = u32::MAX;
        let mut bytes = std::mem::size_of_val(buffer.as_slice()) as u32;
        if unsafe { WNetEnumResourceW(handle, &mut count, buffer.as_mut_ptr().cast(), &mut bytes) }
            != 0
            || count == 0
        {
            break;
        }
        // 缓冲区按指针宽度对齐，系统返回 count 项。字符串只在本次枚举结果有效时读取。
        let resources = unsafe {
            std::slice::from_raw_parts(buffer.as_ptr().cast::<NETRESOURCEW>(), count as usize)
        };
        for resource in resources {
            let ptr = resource.lpRemoteName;
            if ptr.is_null() || !resource.lpLocalName.is_null() {
                continue;
            }
            let mut len = 0;
            while unsafe { *ptr.add(len) } != 0 {
                len += 1
            }
            let Ok(remote) = String::from_utf16(unsafe { std::slice::from_raw_parts(ptr, len) })
            else {
                continue;
            };
            if let Some(remote) = remote.strip_prefix(r"\\") {
                let path = PathBuf::from(format!(r"\\?\UNC\{remote}\"));
                if let Ok(volume) = identify(&path)
                    && !list.iter().any(|v| v.uid == volume.uid)
                {
                    list.push(volume)
                }
            }
        }
    }
    unsafe { WNetCloseEnum(handle) };
}
