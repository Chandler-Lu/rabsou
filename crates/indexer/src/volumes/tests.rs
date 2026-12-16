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
fn system_mount_table_is_readable() {
    assert!(system::mounted().is_ok())
}
