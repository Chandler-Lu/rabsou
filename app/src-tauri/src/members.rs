// SPDX-License-Identifier: AGPL-3.0-only
//! 只在用户明确打开时创建只读副本。成员在包内的目录名不参与磁盘路径拼接。
use crate::Session;
use std::{
    fs,
    path::{Path, PathBuf},
};

pub fn cleanup_copies(base: &Path) {
    let folder = base.join("rabsou-open");
    if !folder.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return;
    }
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with("copy-")
            && entry.file_type().is_ok_and(|t| t.is_dir())
            && entry
                .path()
                .join(".rabsou")
                .symlink_metadata()
                .is_ok_and(|m| m.is_file())
        {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

impl Session {
    pub fn open_path(&self, id: i64, base: &Path) -> Result<(PathBuf, bool), &'static str> {
        let path = self.file(id).ok_or("原文件已离线或已移动")?;
        let file = indexer::find_file(&self.files, id).ok_or("文件清单已更新")?;
        let Some(member) = &file.member else {
            return Ok((path, false));
        };
        let invalid = "此成员无法打开，请在文件夹中查看压缩包";
        let stale = "原文件已更新，请等待索引完成后重新搜索";
        let hash = match file.text_id {
            Some(text) => self.engine.content_hash(text).map_err(|_| stale)?,
            None => member.hash.ok_or(invalid)?,
        };
        let ext = file
            .path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("txt");
        if !ext.bytes().all(|c| c.is_ascii_alphanumeric())
            || ext.len() > 16
            || ext.is_empty()
            || (indexer::Kind::for_path(&file.path).is_none()
                && self.formats.for_path(&file.path) != Some(indexer::Kind::Plain))
        {
            return Err(invalid);
        }
        let dir = base.join("rabsou-open");
        let io = "无法创建只读副本";
        fs::create_dir_all(&dir).map_err(|_| io)?;
        if !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return Err(io);
        }
        let tmp = tempfile::Builder::new()
            .prefix("copy-")
            .tempdir_in(&dir)
            .map_err(|_| io)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).map_err(|_| io)?;
        }
        fs::File::create_new(tmp.path().join(".rabsou")).map_err(|_| io)?;
        let copy = tmp.path().join(format!("document.{ext}"));
        member.copy_to(hash, &copy).map_err(|_| stale)?;
        let _ = tmp.keep();
        Ok((copy, true))
    }
}
