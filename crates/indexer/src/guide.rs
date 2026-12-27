// SPDX-License-Identifier: AGPL-3.0-only
//! 首次引导使用的自写文件随程序编译，只有选择示例时才落盘。
use anyhow::{Result, ensure};
use std::{fs, io::Write, path::Path, sync::Mutex};
use store::projects::{Change, change};

const MARKER: &str = ".rabsou-guide";
const SIGN: &[u8] = b"RabSou samples v1\n";
static LOCK: Mutex<()> = Mutex::new(());

macro_rules! sample {
    ($name:literal) => {
        (
            $name,
            include_bytes!(concat!("../../../assets/guide/", $name)),
        )
    };
}

const FILES: [(&str, &[u8]); 6] = [
    sample!("01 试验日志.md"),
    sample!("02 交接便签.txt"),
    sample!("03 复核报告.pdf"),
    sample!("04 例会纪要.docx"),
    sample!("05 样品清单.xlsx"),
    sample!("06 材料组周报.pptx"),
];

fn identical(path: &Path, bytes: &[u8]) -> bool {
    path.symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() == bytes.len() as u64)
        && fs::read(path).is_ok_and(|data| data == bytes)
}

pub(crate) fn active(data: &Path) -> bool {
    fs::read(data.join("settings.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .is_some_and(|settings| settings["guide"]["finished"] == false)
}

pub fn managed(data: &Path, path: &Path) -> bool {
    path.file_name().is_some_and(|n| n == "samples")
        && data.canonicalize().is_ok_and(|d| d.join("samples") == path)
        && path.symlink_metadata().is_ok_and(|m| m.is_dir())
        && identical(&path.join(MARKER), SIGN)
}

pub fn install(data: &Path, name: &str) -> Result<i64> {
    let _lock = LOCK.lock().unwrap();
    if !data.join("main.db").try_exists()? {
        super::initialize(data)?;
    }
    let root = data.canonicalize()?.join("samples");
    match fs::create_dir(&root) {
        Ok(()) => fs::File::create_new(root.join(MARKER))?.write_all(SIGN)?,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            ensure!(managed(data, &root), "示例目录已被占用")
        }
        Err(e) => return Err(e.into()),
    }
    for (name, bytes) in FILES {
        let path = root.join(name);
        match path.symlink_metadata() {
            Ok(meta) => ensure!(meta.is_file(), "示例文件位置已改变"),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let mut temp = tempfile::NamedTempFile::new_in(data)?;
                temp.write_all(bytes)?;
                temp.persist_noclobber(&path)?;
            }
            Err(e) => return Err(e.into()),
        }
    }
    let db = store::Reader::open(data)?;
    let projects = db.projects()?;
    if let Some(folder) = db
        .roots()?
        .iter()
        .find(|r| r.path().as_ref() == Some(&root))
        && let Some(project) = projects.items.iter().find(|p| p.roots.contains(&folder.id))
    {
        change(data, Change::Select(project.id))?;
        return Ok(project.id);
    }
    let mut candidate = name.to_owned();
    let mut n = 1;
    while projects.items.iter().any(|p| p.name == candidate) {
        n += 1;
        candidate = format!("{name} {n}");
    }
    drop(db);
    super::save_project(data, None, candidate, &[root]).map_err(anyhow::Error::msg)?;
    store::Reader::open(data)?
        .projects()?
        .active
        .ok_or_else(|| anyhow::anyhow!("示例项目未创建"))
}

/// 最后一份项目引用消失后，仅回收与随包文件完全相同的副本。
pub fn release(data: &Path) -> Result<()> {
    let _lock = LOCK.lock().unwrap();
    let root = data.canonicalize()?.join("samples");
    if !managed(data, &root)
        || super::list_roots(data)?
            .iter()
            .any(|r| r.path().as_ref() == Some(&root))
    {
        return Ok(());
    }
    for (name, bytes) in FILES {
        let path = root.join(name);
        if identical(&path, bytes) {
            fs::remove_file(path)?;
        }
    }
    if fs::read_dir(&root)?.count() == 1 {
        fs::remove_file(root.join(MARKER))?;
        fs::remove_dir(&root)?;
    }
    Ok(())
}

#[test]
fn sample_assets_are_small_and_unique() {
    let size: usize = FILES.iter().map(|(_, b)| b.len()).sum();
    assert!(size <= 1_000_000);
    assert_eq!(
        FILES
            .iter()
            .map(|(name, _)| Path::new(name).extension().unwrap())
            .collect::<std::collections::HashSet<_>>()
            .len(),
        6
    );
}
