// SPDX-License-Identifier: AGPL-3.0-only
pub mod selftest;
pub mod tools;

use std::path::PathBuf;

pub fn default_dir() -> anyhow::Result<PathBuf> {
    #[cfg(target_os = "macos")]
    let path = std::env::home_dir().map(|h| h.join("Library/Application Support"));
    #[cfg(not(target_os = "macos"))]
    let path = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    Ok(path
        .ok_or_else(|| anyhow::anyhow!("缺少数据目录"))?
        .join("io.github.chandler-lu.rabsou"))
}
