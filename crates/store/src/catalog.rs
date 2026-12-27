// SPDX-License-Identifier: AGPL-3.0-only
//! 主进程维护卷和根目录。索引进程在原文事务中更新文件关联。
use crate::{Batch, Reader, writer::connect};
use anyhow::{Result, ensure};
use rusqlite::{OptionalExtension, params};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum VolumeKind {
    Internal,
    Removable,
    Network,
}

impl VolumeKind {
    fn code(self) -> &'static str {
        match self {
            Self::Internal => "internal",
            Self::Removable => "removable",
            Self::Network => "network",
        }
    }
    fn label(self, mount: &str) -> &str {
        if self == Self::Internal {
            return "本机";
        }
        Path::new(mount)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(if self == Self::Network {
                "网络盘"
            } else {
                "移动硬盘"
            })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Root {
    pub archives: bool,
    pub embedded: bool,
    pub id: i64,
    pub uid: String,
    pub volume_id: i64,
    pub kind: VolumeKind,
    pub label: String,
    pub mount: Option<PathBuf>,
    pub relative: String,
    pub excludes: Vec<String>,
}

impl Root {
    pub fn display_path(&self) -> PathBuf {
        self.path().unwrap_or_else(|| {
            PathBuf::from(format!("【{} · {}】", self.label, self.volume_id)).join(&self.relative)
        })
    }
    pub fn path(&self) -> Option<PathBuf> {
        self.mount.as_ref().map(|mount| mount.join(&self.relative))
    }
}

pub fn register(dir: &Path, uid: &str, mount: &str, relative: &str, now: i64) -> Result<i64> {
    register_volume(dir, uid, mount, relative, now, VolumeKind::Internal)
}

pub fn register_volume(
    dir: &Path,
    uid: &str,
    mount: &str,
    relative: &str,
    now: i64,
    kind: VolumeKind,
) -> Result<i64> {
    let mut db = connect(&dir.join("main.db"), false)?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let id = register_in(&tx, uid, mount, relative, now, kind)?;
    crate::projects::include_new_root(&tx, id)?;
    tx.commit()?;
    Ok(id)
}

pub(crate) fn register_in(
    tx: &rusqlite::Transaction<'_>,
    uid: &str,
    mount: &str,
    relative: &str,
    now: i64,
    kind: VolumeKind,
) -> Result<i64> {
    let volume: i64 = tx.query_row(
        "INSERT INTO volumes(uid,kind,label,mount_path,last_seen) VALUES(?1,?4,?5,?2,?3)
         ON CONFLICT(uid) DO UPDATE SET mount_path=excluded.mount_path,last_seen=excluded.last_seen,kind=excluded.kind,label=excluded.label
         RETURNING id", params![uid,mount,now,kind.code(),kind.label(mount)], |r| r.get(0))?;
    tx.execute(
        "INSERT INTO roots(volume_id,rel_path,added_at) VALUES(?1,?2,?3)
         ON CONFLICT(volume_id,rel_path) DO NOTHING",
        params![volume, relative, now],
    )?;
    let id = tx.query_row(
        "SELECT id FROM roots WHERE volume_id=?1 AND rel_path=?2",
        params![volume, relative],
        |r| r.get(0),
    )?;
    Ok(id)
}

pub fn set_excludes(dir: &Path, id: i64, patterns: &[String]) -> Result<()> {
    set_options(dir, id, patterns, None, None)
}

pub fn set_options(
    dir: &Path,
    id: i64,
    patterns: &[String],
    archives: Option<bool>,
    embedded: Option<bool>,
) -> Result<()> {
    let mut db = connect(&dir.join("main.db"), false)?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    ensure!(
        tx.execute(
            "UPDATE roots SET excludes=?1,archives=coalesce(?3,archives) WHERE id=?2",
            params![serde_json::to_string(patterns)?, id, archives]
        )? == 1,
        "找不到文件夹"
    );
    // 图片开关和排除规则一起提交。首次开启时也需要重试此前只有插图、没有正文的文件。
    if let Some(enabled) = embedded {
        if enabled {
            tx.execute(
                "INSERT OR IGNORE INTO meta(key,value) VALUES('embedded:'||?1,'pending')",
                [id],
            )?;
        } else {
            tx.execute("DELETE FROM meta WHERE key='embedded:'||?1", [id])?;
        }
    }
    if archives == Some(false) {
        tx.execute(
            "DELETE FROM files WHERE root_id=?1 AND container_id IS NOT NULL",
            [id],
        )?;
        tx.execute("UPDATE meta SET value='' WHERE key IN (SELECT 'archive:'||id FROM files WHERE root_id=?1)",[id])?;
    }
    tx.commit()?;
    Ok(())
}

pub(crate) fn delete_root(tx: &rusqlite::Transaction<'_>, id: i64) -> Result<usize> {
    tx.execute("DELETE FROM meta WHERE key='embedded:'||?1", [id])?;
    Ok(tx.execute("DELETE FROM roots WHERE id=?1", [id])?)
}

pub fn remove(dir: &Path, id: i64) -> Result<()> {
    let mut db = connect(&dir.join("main.db"), false)?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    crate::projects::forget_root(&tx, id)?;
    ensure!(delete_root(&tx, id)? == 1, "找不到文件夹");
    tx.commit()?;
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileMeta {
    pub root: i64,
    pub relative: String,
    pub size: i64,
    pub mtime: i64,
    pub ctime: i64,
}

pub struct StoredFile {
    pub container_id: Option<i64>,
    pub name: String,
    pub ext: String,
    pub id: i64,
    pub meta: FileMeta,
    pub text_id: Option<i64>,
    pub version: Option<u32>,
    pub status: String,
    pub reason: Option<String>,
    pub attempts: u8,
}

pub struct ScanFile {
    pub archive: Option<bool>,
    pub id: i64,
    pub size: i64,
    pub mtime: i64,
    pub ctime: i64,
    pub version: Option<u32>,
    pub parser: Option<String>,
    pub failed: bool,
    pub partial: bool,
    pub pending_ocr: bool,
}

impl Reader {
    /// 失败行没有正文关联，重启后按各根目录上次完成扫描的规则判定是否重试。
    pub fn scanned_formats(&self) -> Result<Option<String>> {
        Ok(self
            .0
            .query_row(
                "SELECT value FROM meta WHERE key='scanned_formats'",
                [],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// 周期扫描只需文件时间和解析状态，避免加载全部显示名称、扩展名与失败原因。
    pub fn scan_files(&self) -> Result<std::collections::BTreeMap<(i64, String), ScanFile>> {
        let disk_only = if crate::schema_version(&self.0)? == 1 {
            ""
        } else {
            "WHERE f.container_id IS NULL"
        };
        let mut stmt = self.0.prepare(&format!(
            "SELECT f.root_id,f.rel_path,f.id,f.size,f.mtime,f.ctime,t.parser_version,f.status IN ('failed','skipped'),
             COALESCE(t.flags & 2 != 0,f.reason='unsupported' AND f.attempts=0,0),
             t.parser, f.status='partial', m.value <> ''
             FROM files f LEFT JOIN texts t ON t.id=f.text_id
             LEFT JOIN meta m ON m.key='archive:'||f.id
             {disk_only} ORDER BY f.root_id,f.rel_path"))?;
        let rows = stmt.query_map([], |r| {
            Ok((
                (r.get(0)?, r.get(1)?),
                ScanFile {
                    id: r.get(2)?,
                    size: r.get(3)?,
                    mtime: r.get(4)?,
                    ctime: r.get(5)?,
                    version: r.get(6)?,
                    failed: r.get(7)?,
                    pending_ocr: r.get(8)?,
                    parser: r.get(9)?,
                    partial: r.get(10)?,
                    archive: r.get(11)?,
                },
            ))
        })?;
        let mut files = std::collections::BTreeMap::new();
        for row in rows {
            let (key, file) = row?;
            files.insert(key, file);
        }
        Ok(files)
    }

    /// 只有首轮主动跳过的文件进入提示。已请求深度解析但缺模型的文件由模型提示接管。
    pub fn deferred(&self) -> Result<std::collections::BTreeMap<i64, (usize, usize)>> {
        self.deferred_by(|ext| ext == "pdf")
    }

    pub fn deferred_by(
        &self,
        is_pdf: impl Fn(&str) -> bool,
    ) -> Result<std::collections::BTreeMap<i64, (usize, usize)>> {
        // 从正文的摘要和解析器联合索引取待识别编号，顺序扫文件即可，跳过大正文页。
        let mut stmt = self.0.prepare(
            "SELECT root_id,ext,count(*) FROM files NOT INDEXED
             WHERE status='skipped' OR text_id IN (SELECT id FROM texts WHERE parser='pdf@deferred')
             GROUP BY root_id,ext",
        )?;
        let mut rows = stmt.query([])?;
        let mut counts = std::collections::BTreeMap::<i64, (usize, usize)>::new();
        while let Some(row) = rows.next()? {
            let (images, scans) = counts.entry(row.get(0)?).or_default();
            let n = usize::try_from(row.get::<_, i64>(2)?)?;
            if is_pdf(&row.get::<_, String>(1)?) {
                *scans += n;
            } else {
                *images += n;
            }
        }
        Ok(counts)
    }

    pub fn index_counts(&self) -> Result<(usize, usize)> {
        Ok(self.0.query_row(
            "SELECT count(*) FILTER(WHERE status IN ('ok','partial')),
             count(*) FILTER(WHERE status NOT IN ('ok','partial')) FROM files",
            [],
            |r| Ok((r.get::<_, i64>(0)? as usize, r.get::<_, i64>(1)? as usize)),
        )?)
    }

    /// 本机日历日的毫秒范围，包含起止两端。先加一天再换算，以适应夏令时。
    pub fn local_day(&self, date: &str) -> Result<Option<(i64, i64)>> {
        Ok(self
            .0
            .query_row(
                "SELECT unixepoch(?1,'utc')*1000, unixepoch(?1,'+1 day','utc')*1000-1
             WHERE length(?1)=10 AND date(?1,'+0 days')=?1",
                [date],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    pub fn pending_embedded(&self) -> Result<std::collections::BTreeSet<i64>> {
        Ok(self.0.prepare("SELECT r.id FROM roots r JOIN meta m ON m.key='embedded:'||r.id WHERE m.value='pending'")?
            .query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }

    pub fn roots(&self) -> Result<Vec<Root>> {
        let archives = self.archive_roots()?;
        let mut stmt = self.0.prepare(
            "SELECT r.id,v.uid,v.mount_path,r.rel_path,r.excludes,v.kind,v.label,v.id,
             EXISTS(SELECT 1 FROM meta WHERE key='embedded:'||r.id) FROM roots r
             JOIN volumes v ON r.volume_id=v.id ORDER BY r.id",
        )?;
        let mut rows = stmt.query([])?;
        let mut result = Vec::new();
        while let Some(row) = rows.next()? {
            result.push(Root {
                archives: archives.contains(&row.get(0)?),
                embedded: row.get(8)?,
                id: row.get(0)?,
                uid: row.get(1)?,
                volume_id: row.get(7)?,
                kind: match row.get::<_, String>(5)?.as_str() {
                    "internal" => VolumeKind::Internal,
                    "removable" => VolumeKind::Removable,
                    "network" => VolumeKind::Network,
                    _ => anyhow::bail!("卷类型无效"),
                },
                label: row.get(6)?,
                mount: row.get::<_, Option<String>>(2)?.map(PathBuf::from),
                relative: row.get(3)?,
                excludes: serde_json::from_str(&row.get::<_, String>(4)?)?,
            });
        }
        Ok(result)
    }

    pub fn files(&self) -> Result<Vec<StoredFile>> {
        let mut files = Vec::new();
        self.visit_files(|file| {
            files.push(file);
            Ok(())
        })?;
        Ok(files)
    }

    /// 只取压缩包及其成员，供按父编号还原虚拟路径。
    pub fn archive_files(&self) -> Result<Vec<StoredFile>> {
        let mut files = Vec::new();
        if crate::schema_version(&self.0)? > 1 {
            self.visit_file_rows(
                "WHERE f.container_id IS NOT NULL OR f.id IN
                (SELECT container_id FROM files WHERE container_id IS NOT NULL)",
                true,
                |file| {
                    files.push(file);
                    Ok(())
                },
            )?;
        }
        Ok(files)
    }

    pub fn pending_names(&self) -> Result<std::collections::HashSet<i64>> {
        Ok(self
            .0
            .prepare(
                "SELECT id FROM files WHERE status IN ('pending','parsing') AND text_id IS NULL",
            )?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn visit_files(&self, visit: impl FnMut(StoredFile) -> Result<()>) -> Result<()> {
        self.visit_file_rows("", true, visit)
    }

    /// 检索清单无需解析器版本。省去逐行关联正文，版本字段固定为 None。
    pub fn visit_listing(&self, visit: impl FnMut(StoredFile) -> Result<()>) -> Result<()> {
        self.visit_file_rows("", false, visit)
    }

    fn visit_file_rows(
        &self,
        clause: &str,
        include_version: bool,
        mut visit: impl FnMut(StoredFile) -> Result<()>,
    ) -> Result<()> {
        let parent = if crate::schema_version(&self.0)? == 1 {
            "NULL"
        } else {
            "f.container_id"
        };
        let (version, join) = if include_version {
            ("t.parser_version", "LEFT JOIN texts t ON t.id=f.text_id")
        } else {
            ("NULL", "")
        };
        let mut stmt = self.0.prepare(&format!(
            "SELECT f.id,f.root_id,f.rel_path,f.size,f.mtime,f.ctime,f.text_id,
                    {version},f.status,f.reason,f.attempts,f.name,f.ext,{parent}
             FROM files f {join} {clause} ORDER BY f.id"
        ))?;
        let rows = stmt.query_map([], |r| {
            Ok(StoredFile {
                container_id: r.get(13)?,
                id: r.get(0)?,
                meta: FileMeta {
                    root: r.get(1)?,
                    relative: r.get(2)?,
                    size: r.get(3)?,
                    mtime: r.get(4)?,
                    ctime: r.get(5)?,
                },
                text_id: r.get(6)?,
                version: r.get(7)?,
                status: r.get(8)?,
                reason: r.get(9)?,
                attempts: r.get(10)?,
                name: r.get(11)?,
                ext: r.get(12)?,
            })
        })?;
        for row in rows {
            visit(row?)?;
        }
        Ok(())
    }

    pub fn cached(
        &self,
        hash: &[u8; 32],
        parser: &str,
        version: u32,
    ) -> Result<Option<(i64, bool)>> {
        Ok(self.0.prepare_cached(
            "SELECT id,flags & 1 FROM texts WHERE content_hash=?1 AND parser=?2 AND parser_version>=?3 AND flags & 2=0")?
            .query_row(params![hash.as_slice(),parser,version], |r| Ok((r.get(0)?, r.get(1)?))).optional()?)
    }
}

impl Batch<'_> {
    /// 不改变根目录身份、文件关联或索引序号。离线时保留上次卷名和出现时间。
    pub fn remount(&self, root: &Root, kind: VolumeKind, next: Option<&Path>) -> Result<bool> {
        let next = next
            .map(|p| p.to_str().ok_or_else(|| anyhow::anyhow!("卷路径编码无效")))
            .transpose()?;
        Ok(self.db.execute(
            "UPDATE volumes SET kind=?1,mount_path=?2,label=coalesce(?3,label),
                last_seen=CASE WHEN ?2 IS NULL THEN last_seen ELSE CAST(unixepoch('subsec')*1000 AS INTEGER) END
             WHERE uid=?4 AND mount_path IS ?5",
            params![kind.code(),next,next.map(|s|kind.label(s)),root.uid,root.mount.as_deref().and_then(Path::to_str)]
        )?==1)
    }

    pub fn root_matches(&self, roots: &[Root], id: i64) -> Result<bool> {
        let Some(root) = roots.iter().find(|r| r.id == id) else {
            return Ok(false);
        };
        Ok(self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM roots r JOIN volumes v ON v.id=r.volume_id
            WHERE r.id=?1 AND v.uid=?2 AND r.rel_path=?3 AND r.excludes=?4 AND r.archives=?5
            AND EXISTS(SELECT 1 FROM meta WHERE key='embedded:'||r.id)=?6)",
            params![
                id,
                root.uid,
                root.relative,
                serde_json::to_string(&root.excludes)?,
                root.archives,
                root.embedded
            ],
            |r| r.get(0),
        )?)
    }

    pub fn finish_embedded(&self, id: i64) -> Result<()> {
        self.db.execute(
            "UPDATE meta SET value='1' WHERE key='embedded:'||?1 AND value='pending'",
            [id],
        )?;
        Ok(())
    }

    pub fn save_scanned_formats(&self, value: &str) -> Result<()> {
        self.db.execute(
            "INSERT INTO meta(key,value) VALUES('scanned_formats',?1)
            ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            [value],
        )?;
        Ok(())
    }

    /// 初次引导先登记新文件名，已有文件继续保留可检索的上一版。
    pub fn stage_name(&self, meta: &FileMeta) -> Result<()> {
        let name = meta.relative.rsplit('/').next().unwrap_or_default();
        let ext = name
            .rsplit_once('.')
            .map_or(String::new(), |(_, s)| s.to_ascii_lowercase());
        self.db
            .prepare_cached(
                "INSERT INTO files(root_id,rel_path,name,ext,size,mtime,ctime,status)
            VALUES(?1,?2,?3,?4,?5,?6,?7,'pending') ON CONFLICT(root_id,rel_path) DO NOTHING",
            )?
            .execute(params![
                meta.root,
                meta.relative,
                name,
                ext,
                meta.size,
                meta.mtime,
                meta.ctime
            ])?;
        Ok(())
    }

    pub fn save_file(
        &self,
        meta: &FileMeta,
        name: &str,
        result: Result<(i64, bool), &str>,
        attempts: u8,
    ) -> Result<()> {
        let (text_id, status, reason) = match result {
            Ok((id, partial)) => (Some(id), if partial { "partial" } else { "ok" }, None),
            Err("deferred") => (None, "skipped", Some("deferred")),
            Err(reason) => (None, "failed", Some(reason)),
        };
        let ext = name
            .rsplit_once('.')
            .map_or(String::new(), |(_, ext)| ext.to_ascii_lowercase());
        self.db.prepare_cached(
            "INSERT INTO files(root_id,rel_path,name,ext,size,mtime,ctime,text_id,status,reason,attempts)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)
             ON CONFLICT(root_id,rel_path) DO UPDATE SET name=excluded.name,ext=excluded.ext,
             size=excluded.size,mtime=excluded.mtime,ctime=excluded.ctime,text_id=excluded.text_id,
             status=excluded.status,reason=excluded.reason,attempts=excluded.attempts,container_id=NULL"
        )?.execute(params![meta.root,meta.relative,name,ext,meta.size,meta.mtime,meta.ctime,text_id,status,reason,attempts])?;
        Ok(())
    }

    pub fn unlink_file(&self, id: i64) -> Result<()> {
        self.db
            .prepare_cached("DELETE FROM files WHERE id=?1")?
            .execute([id])?;
        Ok(())
    }

    /// 等所有新路径都已关联后才清理。改名或移动不会先丢掉唯一的内容副本。
    pub fn collect_unreferenced(&mut self, parser: &str) -> Result<usize> {
        let ids = self.db.prepare(
            "SELECT t.id FROM texts t WHERE (parser=?1 OR substr(parser,1,length(?1)+1)=?1||'@') AND NOT EXISTS (SELECT 1 FROM files f WHERE f.text_id=t.id)"
        )?.query_map([parser],|r|r.get(0))?.collect::<rusqlite::Result<Vec<i64>>>()?;
        for &id in &ids {
            self.delete(id)?;
        }
        Ok(ids.len())
    }
}

/// 同一文件被重新解析后，原文编号可能不变，用原文的提交序号识别新版本。
pub struct Source {
    pub root: i64,
    pub relative: String,
    pub text_id: i64,
    pub revision: i64,
    pub partial: bool,
}

impl Reader {
    pub fn source(&self, file_id: i64) -> Result<Option<Source>> {
        Ok(self
            .0
            .query_row(
                "SELECT f.root_id,f.rel_path,t.id,t.seq,f.status='partial'
             FROM files f JOIN texts t ON f.text_id=t.id
             WHERE f.id=?1 AND f.status IN ('ok','partial')",
                [file_id],
                |row| {
                    Ok(Source {
                        root: row.get(0)?,
                        relative: row.get(1)?,
                        text_id: row.get(2)?,
                        revision: row.get(3)?,
                        partial: row.get(4)?,
                    })
                },
            )
            .optional()?)
    }
}

#[test]
fn listing_keeps_links_and_counts_deferred_files_by_root() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let data = temp.path();
    let mut writer = crate::Writer::create(data)?;
    let a = register(data, "test", "/sample", "one", 1)?;
    let b = register(data, "test", "/sample", "two", 1)?;
    writer.transaction(|batch| {
        let pdf = batch.put(crate::Input {
            parser: "pdf@deferred",
            version: 7,
            ..crate::Input::plain("待识别")
        })?;
        let plain = batch.put(crate::Input::plain("已有正文"))?;
        for (root, name, result) in [
            (a, "a.pdf", Ok((pdf, true))),
            (a, "b.png", Err("deferred")),
            (a, "c.pdf", Ok((plain, false))),
            (b, "d.scan", Ok((pdf, true))),
            (b, "e.pdf", Err("deferred")),
            (b, "f.pdf", Err("io")),
        ] {
            let meta = FileMeta {
                root,
                relative: name.into(),
                size: 1,
                mtime: 1,
                ctime: 1,
            };
            batch.save_file(&meta, name, result, 1)?;
        }
        Ok(())
    })?;
    let db = Reader::open(data)?;
    let counts = db.deferred_by(|ext| matches!(ext, "pdf" | "scan"))?;
    assert_eq!(counts[&a], (1, 1));
    assert_eq!(counts[&b], (0, 2));
    let full = db.files()?;
    assert_eq!(full[0].version, Some(7));
    let mut rows = full.iter();
    db.visit_listing(|row| {
        let original = rows.next().unwrap();
        assert_eq!(row.version, None);
        assert_eq!(row.id, original.id);
        assert_eq!(row.meta, original.meta);
        assert_eq!(row.status, original.status);
        assert_eq!(row.text_id, original.text_id);
        Ok(())
    })?;
    assert!(rows.next().is_none());
    Ok(())
}

#[test]
fn embedded_images_are_opt_in_and_scoped_to_the_folder() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let data = temp.path();
    let mut writer = crate::Writer::create(data)?;
    let id = register(data, "test", "/sample", "one", 1)?;
    let other = register(data, "test", "/sample", "two", 1)?;
    let initial = Reader::open(data)?.roots()?;
    assert!(initial.iter().all(|r| !r.embedded));
    set_options(data, id, &[], Some(false), Some(true))?;
    let roots = Reader::open(data)?.roots()?;
    assert!(roots[0].embedded && !roots[0].archives);
    assert!(!roots[1].embedded);
    assert!(writer.embedded_enabled(id)? && !writer.embedded_enabled(other)?);
    assert!(Reader::open(data)?.pending_embedded()?.contains(&id));
    writer.transaction(|batch| {
        assert!(!batch.root_matches(&initial, id)?);
        assert!(batch.root_matches(&roots, id)?);
        batch.finish_embedded(id)
    })?;
    set_excludes(data, id, &["tmp/*".into()])?;
    assert!(Reader::open(data)?.pending_embedded()?.is_empty());
    assert!(writer.embedded_enabled(id)?);
    set_options(data, id, &[], Some(true), Some(false))?;
    let roots = Reader::open(data)?.roots()?;
    assert!(roots[0].archives && !roots[0].embedded);
    assert!(!writer.embedded_enabled(id)?);
    set_options(data, other, &[], None, Some(true))?;
    remove(data, other)?;
    let new = register(data, "test", "/sample", "three", 2)?;
    assert!(!writer.embedded_enabled(new)?);
    Ok(())
}
