// SPDX-License-Identifier: AGPL-3.0-only
//! 同一卷换了挂载点只改路径。枚举失败时保留现有记录，扫描仍要重新核对身份。
use anyhow::{Result, ensure};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
use store::{
    Writer,
    catalog::{Root, VolumeKind},
};
use unicode_normalization::UnicodeNormalization;

#[cfg(target_os = "macos")]
#[path = "volumes/macos.rs"]
mod system;
#[cfg(target_os = "windows")]
#[path = "volumes/windows.rs"]
mod system;
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
mod system {
    use super::*;
    pub(super) fn identify(_: &Path) -> Result<Volume> {
        Ok(Volume {
            uid: "/".into(),
            mount: "/".into(),
            kind: VolumeKind::Internal,
        })
    }
    pub(super) fn mounted() -> Result<Vec<Volume>> {
        Ok(Vec::new())
    }
}

#[derive(Clone)]
pub(super) struct Volume {
    pub uid: String,
    pub mount: PathBuf,
    pub kind: VolumeKind,
}

#[cfg(test)]
thread_local! {
    static SIMULATED:std::cell::RefCell<Option<Vec<Volume>>>=const{std::cell::RefCell::new(None)};
}

pub(super) fn identify(path: &Path) -> Result<Volume> {
    #[cfg(test)]
    if let Some(volume) = SIMULATED.with_borrow(|v| {
        v.as_ref()?
            .iter()
            .find(|v| path.starts_with(&v.mount))
            .cloned()
    }) {
        return Ok(volume);
    }
    system::identify(path)
}

#[cfg(any(target_os = "macos", target_os = "windows", test))]
fn share(protocol: &str, source: &str) -> Result<String> {
    let path = source.replace('\\', "/");
    let (host, share) = path
        .trim_start_matches('/')
        .split_once('/')
        .ok_or_else(|| anyhow::anyhow!("缺少共享目录"))?;
    let host = host
        .rsplit('@')
        .next()
        .unwrap_or_default()
        .trim_end_matches(':')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    let share = share.trim_matches('/');
    ensure!(
        !host.is_empty() && !share.is_empty() && !share.contains(['?', '#', '\0']),
        "共享目录无效"
    );
    let mut name = share.nfc().collect::<String>();
    if protocol == "smb" {
        name.make_ascii_lowercase()
    }
    Ok(format!("{protocol}://{host}/{name}"))
}

pub(super) fn mounted() -> Result<Vec<Volume>> {
    system::mounted()
}

pub(super) fn refresh(writer: &mut Writer, roots: &[Root]) -> Result<bool> {
    let mut observed = BTreeSet::new();
    let external: Vec<_> = roots
        .iter()
        .filter(|r| {
            (r.kind != VolumeKind::Internal
                || r.mount.as_ref().is_some_and(|p| p.starts_with("/Volumes")))
                && observed.insert(&r.uid)
        })
        .collect();
    if external.is_empty() {
        return Ok(false);
    }
    #[cfg(test)]
    let mounted = SIMULATED
        .with_borrow(Clone::clone)
        .map(Ok)
        .unwrap_or_else(system::mounted);
    #[cfg(not(test))]
    let mounted = system::mounted();
    let Ok(mounted) = mounted else {
        return Ok(false);
    };
    let mut map = BTreeMap::<_, Vec<_>>::new();
    for volume in mounted {
        map.entry(volume.uid.clone()).or_default().push(volume);
    }
    let mut edits = Vec::new();
    for root in external {
        let choices = map.get(&root.uid).map_or(&[][..], Vec::as_slice);
        let volume = choices
            .iter()
            .find(|v| Some(&v.mount) == root.mount.as_ref())
            .or_else(|| {
                if choices.len() == 1 {
                    choices.first()
                } else {
                    None
                }
            });
        let kind = volume.map_or(
            if root.kind == VolumeKind::Internal {
                VolumeKind::Removable
            } else {
                root.kind
            },
            |v| v.kind,
        );
        let next = volume.map(|v| v.mount.as_path());
        if next != root.mount.as_deref() || root.kind != kind {
            edits.push((root, kind, next));
        }
    }
    if edits.is_empty() {
        return Ok(false);
    }
    writer.transaction(|batch| {
        for (root, kind, next) in edits {
            batch.remount(root, kind, next)?;
        }
        Ok(())
    })?;
    Ok(true)
}

#[cfg(test)]
mod tests;
