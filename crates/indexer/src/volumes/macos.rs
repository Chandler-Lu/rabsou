// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
pub(super) fn identify(path: &Path) -> Result<Volume> {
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
    if stat.f_flags & libc::MNT_LOCAL as u32 == 0 {
        return network(&stat, mount);
    }
    let kind = if mount.starts_with("/Volumes") {
        VolumeKind::Removable
    } else {
        VolumeKind::Internal
    };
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
    Ok(Volume { uid, mount, kind })
}

fn network(stat: &libc::statfs, mount: PathBuf) -> Result<Volume> {
    fn field(data: &[libc::c_char]) -> Result<String> {
        String::from_utf8(
            data.iter()
                .take_while(|v| **v != 0)
                .map(|v| *v as u8)
                .collect(),
        )
        .map_err(Into::into)
    }
    let protocol = match field(&stat.f_fstypename)?.as_str() {
        "smbfs" | "cifs" => "smb",
        "nfs" => "nfs",
        "afpfs" => "afp",
        _ => anyhow::bail!("不支持此共享协议"),
    };
    let source = field(&stat.f_mntfromname)?;
    let source = percent_encoding::percent_decode_str(&source).decode_utf8()?;
    let uid = share(protocol, &source)?;
    Ok(Volume {
        uid,
        mount,
        kind: VolumeKind::Network,
    })
}

pub(super) fn mounted() -> Result<Vec<Volume>> {
    use std::{ffi::OsStr, mem, os::unix::ffi::OsStrExt};
    // NOWAIT 仅读系统挂载表。只为本地外接卷读取 UUID，不探测未连接的网络共享。
    let count = unsafe { libc::getfsstat(std::ptr::null_mut(), 0, libc::MNT_NOWAIT) };
    ensure!((1..65536).contains(&count), "无法获取卷列表");
    let capacity = count as usize + 16;
    let mut table = Vec::<libc::statfs>::with_capacity(capacity);
    let bytes = (capacity * mem::size_of::<libc::statfs>()).try_into()?;
    let len = unsafe { libc::getfsstat(table.as_mut_ptr(), bytes, libc::MNT_NOWAIT) };
    ensure!(len > 0 && (len as usize) < capacity, "卷列表读取不完整");
    // getfsstat 成功后，前 len 项已完整写入。
    unsafe { table.set_len(len as usize) };
    let mut list = Vec::new();
    for stat in table {
        let name: Vec<_> = stat
            .f_mntonname
            .iter()
            .take_while(|v| **v != 0)
            .map(|v| *v as u8)
            .collect();
        let mount = PathBuf::from(OsStr::from_bytes(&name));
        let volume = if stat.f_flags & libc::MNT_LOCAL as u32 == 0 {
            network(&stat, mount)
        } else if mount.starts_with("/Volumes") {
            identify(&mount)
        } else {
            continue;
        };
        if let Ok(v) = volume
            && v.kind != VolumeKind::Internal
        {
            list.push(v)
        }
    }
    Ok(list)
}
