// SPDX-License-Identifier: AGPL-3.0-only
//! 压缩包行、成员关联和增量比对信息在同一写事务内提交。
use crate::{Batch, Reader, catalog::FileMeta};
use anyhow::Result;
use rusqlite::{OptionalExtension, params};
use std::collections::{BTreeMap, BTreeSet};

impl Reader {
    pub fn member_hashes(&self, outer: i64) -> Result<BTreeMap<i64, [u8; 32]>> {
        #[derive(serde::Deserialize)]
        struct State {
            #[serde(default)]
            hashes: BTreeMap<i64, [u8; 32]>,
        }
        let state: Option<String> = self
            .0
            .query_row(
                "SELECT value FROM meta WHERE key='archive:'||?1",
                [outer],
                |r| r.get(0),
            )
            .optional()?;
        Ok(state
            .filter(|s| !s.is_empty())
            .map(|s| serde_json::from_str::<State>(&s))
            .transpose()?
            .map(|v| v.hashes)
            .unwrap_or_default())
    }

    pub fn archive_roots(&self) -> Result<BTreeSet<i64>> {
        if crate::schema_version(&self.0)? == 1 {
            return Ok(BTreeSet::new());
        }
        Ok(self
            .0
            .prepare("SELECT id FROM roots WHERE archives=1")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }
}

pub enum State<'a> {
    Container(bool),
    Text(i64, bool),
    Failure(&'a str),
}

impl Batch<'_> {
    pub fn archive_state(&self, id: i64) -> Result<Option<String>> {
        Ok(self
            .db
            .query_row(
                "SELECT value FROM meta WHERE key='archive:'||?1",
                [id],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn set_archive_state(&self, id: i64, value: &str) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO meta(key,value) VALUES('archive:'||?1,?2)",
            params![id, value],
        )?;
        Ok(())
    }

    pub fn archive_children(&self, parent: i64) -> Result<BTreeMap<String, i64>> {
        Ok(self
            .db
            .prepare_cached("SELECT rel_path,id FROM files WHERE container_id=?1")?
            .query_map([parent], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn clear_children(&self, id: i64) -> Result<usize> {
        Ok(self
            .db
            .execute("DELETE FROM files WHERE container_id=?1", [id])?)
    }

    pub fn archive_file(
        &self,
        meta: &FileMeta,
        parent: Option<i64>,
        state: State<'_>,
    ) -> Result<i64> {
        let name = meta.relative.rsplit('/').next().unwrap_or_default();
        let ext = name
            .rsplit_once('.')
            .map_or(String::new(), |(_, ext)| ext.to_ascii_lowercase());
        let (text_id, partial, reason) = match state {
            State::Container(partial) => (None, partial, None),
            State::Text(id, partial) => (Some(id), partial, None),
            State::Failure(reason) => (None, false, Some(reason)),
        };
        let status = match reason {
            Some("deferred") => "skipped",
            Some(_) => "failed",
            None if partial => "partial",
            None => "ok",
        };
        let id = self.db.prepare_cached(
            "INSERT INTO files(root_id,rel_path,name,ext,size,mtime,ctime,text_id,status,reason,attempts,container_id)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,0,?11)
             ON CONFLICT(root_id,rel_path) DO UPDATE SET name=excluded.name,ext=excluded.ext,
             size=excluded.size,mtime=excluded.mtime,ctime=excluded.ctime,text_id=excluded.text_id,
             status=excluded.status,reason=excluded.reason,attempts=0,container_id=excluded.container_id
             RETURNING id")?.query_row(params![meta.root,meta.relative,name,ext,meta.size,meta.mtime,meta.ctime,text_id,status,reason,parent],|r|r.get(0))?;
        Ok(id)
    }

    pub fn keep_member(&self, id: i64, ctime: i64) -> Result<()> {
        self.db
            .prepare_cached("UPDATE files SET ctime=?2 WHERE id=?1 AND ctime<>?2")?
            .execute(params![id, ctime])?;
        Ok(())
    }

    // 同路径原来是普通文件，扫描期间可能已经变成新压缩包的成员。
    pub fn unlink_disk_file(&self, id: i64) -> Result<usize> {
        Ok(self
            .db
            .prepare_cached("DELETE FROM files WHERE id=?1 AND container_id IS NULL")?
            .execute([id])?)
    }

    pub fn forget_archive(&self, id: i64) -> Result<()> {
        self.clear_children(id)?;
        self.db
            .execute("DELETE FROM meta WHERE key='archive:'||?1", [id])?;
        Ok(())
    }

    pub fn prune_archive_states(&self) -> Result<()> {
        self.db.execute("DELETE FROM meta WHERE key GLOB 'archive:*' AND NOT EXISTS
            (SELECT 1 FROM files WHERE id=CAST(substr(meta.key,9) AS INTEGER) AND container_id IS NULL AND text_id IS NULL)",[])?;
        Ok(())
    }
}
