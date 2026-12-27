// SPDX-License-Identifier: AGPL-3.0-only
//! 仅替代系统挂载表和卷标识。目录枚举、原文库、文件清单和索引同步均走正式实现。
use super::*;
use crate::{Control, scan::Scanner, watch::Gate};
use std::fs;
use store::{Input, Reader};

fn mount(list: &[Volume]) {
    SIMULATED.set(Some(list.to_vec()))
}

#[test]
fn network_identity_ignores_account_and_letter_preserves_nfs_case() -> Result<()> {
    let smb = share("smb", "//example@SERVER/Share")?;
    assert_eq!(smb, share("smb", r"\\server\SHARE\")?);
    assert_eq!(smb, "smb://server/share");
    assert_ne!(
        share("nfs", "server:/Project")?,
        share("nfs", "server:/project")?
    );
    Ok(())
}

#[test]
fn disconnect_remap_and_refresh_preserve_text_and_file_ids() -> Result<()> {
    for kind in [VolumeKind::Removable, VolumeKind::Network] {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path().canonicalize()?;
        let data = dir.join("index");
        let mut writer = Writer::create(&data)?;
        let old = dir.join("old");
        let next = dir.join("new");
        let mut disk = Volume {
            uid: "synthetic".into(),
            mount: old.clone(),
            kind,
        };
        mount(std::slice::from_ref(&disk));
        fs::create_dir_all(old.join("project"))?;
        fs::write(old.join("project/a.txt"), "离线仍可查")?;
        let root = crate::add_root(&data, &old.join("project"))?;
        writer.transaction(|batch| batch.put(Input::plain("离线仍可查")))?;
        let mut scan = Scanner::default();
        let mut run = |jobs: &[Control]| {
            scan.scan(
                &data,
                &mut writer,
                false,
                jobs,
                &Gate::default(),
                |_| Ok(()),
            )
        };
        assert_eq!(run(&[])?.unwrap().indexed, 1);
        let state = || -> Result<_> {
            let db = Reader::open(&data)?;
            let record = db.files()?.remove(0);
            Ok((db.sequence()?, record.id, record.text_id.unwrap()))
        };
        let before = state()?;
        fs::rename(&old, &next)?;
        fs::create_dir_all(old.join("project"))?;
        let other = Volume {
            uid: "different".into(),
            mount: old.clone(),
            kind,
        };
        mount(std::slice::from_ref(&other));
        let report = run(&[])?.unwrap();
        assert_eq!((report.offline, report.removed, report.indexed), (1, 0, 1));
        let db = Reader::open(&data)?;
        assert!(db.roots()?[0].mount.is_none());
        let files = crate::files(&db)?;
        assert!(files[0].offline() && !files[0].available());
        assert_eq!(db.document(before.2)?.text, "离线仍可查");
        drop(db);
        disk.mount = next.clone();
        mount(&[disk.clone(), other]);
        let report = run(&[])?.unwrap();
        assert_eq!((report.offline, report.parsed, report.removed), (0, 0, 0));
        assert_eq!(state()?, before);
        let current = Reader::open(&data)?.roots()?.remove(0);
        assert_eq!(current.path(), Some(next.join("project")));
        assert_eq!(current.id, root);
        fs::write(next.join("project/b.txt"), "离线仍可查")?;
        assert!(run(&[])?.is_none());
        let report = run(&[Control::Rescan(root)])?.unwrap();
        assert_eq!((report.indexed, report.parsed), (2, 0));
        fs::remove_file(next.join("project/b.txt"))?;
        let mut unmounted = false;
        let report = scan
            .scan(
                &data,
                &mut writer,
                false,
                &[Control::Rescan(root)],
                &Gate::default(),
                |_| {
                    if !unmounted {
                        mount(&[]);
                        unmounted = true;
                    }
                    Ok(())
                },
            )?
            .unwrap();
        assert_eq!((report.offline, report.removed, report.indexed), (1, 0, 2));
        mount(&[disk]);
        let report = scan
            .scan(&data, &mut writer, true, &[], &Gate::default(), |_| Ok(()))?
            .unwrap();
        assert_eq!((report.offline, report.removed, report.indexed), (0, 1, 1));
        assert_eq!(state()?, before);
        SIMULATED.set(None);
    }
    Ok(())
}

#[test]
#[cfg(target_os = "macos")]
fn internal_volume_root_skips_protected_folders_and_reports_recovery() -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir()?;
    let disk = Volume {
        uid: "internal".into(),
        mount: temp.path().canonicalize()?.join("disk"),
        kind: VolumeKind::Internal,
    };
    mount(std::slice::from_ref(&disk));
    let locked = disk.mount.join("protected");
    let data = disk.mount.join("cache");
    fs::create_dir_all(&locked)?;
    fs::write(disk.mount.join("a.txt"), "普通资料")?;
    let mut writer = Writer::create(&data)?;
    fs::write(data.join("b.txt"), "缓存目录须排除")?;
    let root = crate::add_root(&data, &disk.mount)?;
    writer.transaction(|batch| batch.put(Input::plain("普通资料")))?;
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000))?;
    let mut scanner = Scanner::default();
    let mut run = |scanner: &mut Scanner| {
        scanner.scan(&data, &mut writer, false, &[], &Gate::default(), |_| Ok(()))
    };
    let report = run(&mut scanner)?.unwrap();
    assert!(scanner.roots[0].relative.is_empty());
    assert_eq!((report.offline, report.indexed), (0, 1));
    assert_eq!(scanner.unreadable.get(&root), Some(&1));
    assert!(run(&mut scanner)?.is_none());
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o700))?;
    assert_eq!(run(&mut scanner)?.unwrap().parsed, 0);
    assert!(scanner.unreadable.is_empty());
    SIMULATED.set(None);
    Ok(())
}

#[test]
#[cfg(target_os = "macos")]
fn system_mount_table_is_readable() {
    assert!(system::mounted().is_ok())
}

#[test]
fn format_changes_respect_offline_roots_and_external_scan_intervals() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path().canonicalize()?;
    let data = dir.join("index");
    let mut writer = Writer::create(&data)?;
    let volume = Volume {
        uid: "format-test".into(),
        mount: dir.join("drive"),
        kind: VolumeKind::Removable,
    };
    mount(std::slice::from_ref(&volume));
    let root = volume.mount.join("project");
    fs::create_dir_all(&root)?;
    fs::write(root.join("a.nfo"), "合成样本")?;
    crate::add_root(&data, &root)?;
    writer.transaction(|batch| batch.put(Input::plain("合成样本")))?;
    let settings = data.join("settings.json");
    fs::write(&settings, r#"{"formats":{"nfo":"txt"}}"#)?;
    let mut scanner = Scanner::default();
    let mut run = |jobs: &[Control]| {
        scanner.scan(
            &data,
            &mut writer,
            false,
            jobs,
            &Gate::default(),
            |_| Ok(()),
        )
    };
    assert_eq!(run(&[])?.unwrap().indexed, 1);
    assert!(run(&[])?.is_none());
    fs::write(&settings, r#"{"formats":{"nfo":"invalid"}}"#)?;
    assert!(run(&[Control::FormatsChanged]).is_err());
    assert_eq!(Reader::open(&data)?.files()?.len(), 1);
    mount(&[]);
    fs::write(&settings, r#"{"formats":{"nfo":"ignore"}}"#)?;
    let offline = run(&[Control::FormatsChanged])?.unwrap();
    assert_eq!(
        (offline.offline, offline.removed, offline.indexed),
        (1, 0, 1)
    );
    mount(&[volume]);
    let online = run(&[])?.unwrap();
    assert_eq!((online.offline, online.removed, online.indexed), (0, 1, 0));
    fs::write(&settings, "{}")?;
    let reset = run(&[Control::FormatsChanged])?.unwrap();
    assert_eq!(reset.unknown.values().next().unwrap()[0].count, 1);
    SIMULATED.set(None);
    Ok(())
}
