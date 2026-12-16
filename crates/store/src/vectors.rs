// SPDX-License-Identifier: AGPL-3.0-only
//! 分块和向量使用独立库。原文内容改变时序号递增，旧向量不参与新一版正文的检索。
use crate::{Reader, writer::connect};
use anyhow::{Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct Source {
    pub root: i64,
    pub file: i64,
    pub text: i64,
    pub seq: i64,
}

impl Source {
    pub fn key(self, model: &str) -> String {
        format!("{model}:{}", self.seq)
    }
    pub fn name(self, reader: &Reader) -> Result<String> {
        Ok(reader.0.query_row(
            "SELECT f.name FROM files f JOIN texts t ON t.id=f.text_id
            WHERE f.root_id=?1 AND f.id=?2 AND t.id=?3 AND t.seq=?4",
            params![self.root, self.file, self.text, self.seq],
            |row| row.get(0),
        )?)
    }
}

impl Reader {
    pub fn sources(&self, root: i64) -> Result<Vec<Source>> {
        let mut stmt = self.0.prepare(
            "SELECT MIN(f.id), t.id, t.seq FROM files f JOIN texts t ON t.id=f.text_id
            WHERE f.root_id=?1 AND f.status IN ('ok','partial') GROUP BY t.id ORDER BY t.id",
        )?;
        let rows = stmt.query_map([root], |r| {
            Ok(Source {
                root,
                file: r.get(0)?,
                text: r.get(1)?,
                seq: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Batch {
    pub identity: String,
    pub model: String,
    pub source: Source,
    pub texts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pub start: u32,
    pub end: u32,
    pub heading: String,
}

impl Chunk {
    pub fn content(&self, text: &str) -> Option<String> {
        let body = text.get(self.start as usize..self.end as usize)?;
        Some(
            if self.heading.is_empty() || body.starts_with(&self.heading) {
                body.to_string()
            } else {
                format!("{}\n{}", self.heading, body)
            },
        )
    }
}

pub struct Index(Connection);
impl Index {
    pub fn open(dir: &Path) -> Result<Self> {
        crate::initialize_vectors(dir)?;
        let conn = connect(&dir.join("vectors.db"), false)?;
        conn.execute(
            "ATTACH DATABASE ?1 AS catalog",
            [dir.join("main.db")
                .to_str()
                .ok_or_else(|| anyhow::anyhow!("索引目录不可用"))?],
        )?;
        conn.execute_batch("DELETE FROM chunks WHERE NOT EXISTS(SELECT 1 FROM catalog.texts WHERE id=chunks.text_id);")?;
        Ok(Self(conn))
    }

    pub fn cached(&self, source: Source, model: &str) -> Result<Option<usize>> {
        let row: (u32, u32) = self
            .0
            .prepare_cached(
                "SELECT COUNT(*),COUNT(v.chunk_id) FROM chunks c
            LEFT JOIN vectors v ON v.chunk_id=c.id AND v.model=?2 WHERE c.text_id=?1",
            )?
            .query_row(params![source.text, source.key(model)], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?;
        Ok((row.0 > 0 && row.0 == row.1).then_some(row.0 as usize))
    }

    /// 先在事务里登记整份正文的分块，完成后才产生首个外发批次。
    pub fn prepare(
        &mut self,
        source: Source,
        model: &str,
        chunks: &[Chunk],
    ) -> Result<Vec<(i64, usize)>> {
        let tx = self.0.transaction()?;
        let key = source.key(model);
        tx.execute(
            "DELETE FROM chunks WHERE text_id=?1 AND ord>=?2",
            params![source.text, chunks.len() as i64],
        )?;
        let mut pending = Vec::new();
        {
            let mut insert=tx.prepare("INSERT INTO chunks(text_id,ord,start,\"end\",heading) VALUES(?1,?2,?3,?4,?5)
                ON CONFLICT(text_id,ord) DO UPDATE SET start=excluded.start,\"end\"=excluded.\"end\",heading=excluded.heading RETURNING id")?;
            let mut cached = tx.prepare("SELECT 1 FROM vectors WHERE chunk_id=?1 AND model=?2")?;
            for (i, chunk) in chunks.iter().enumerate() {
                let id: i64 = insert.query_row(
                    params![source.text, i as i64, chunk.start, chunk.end, chunk.heading],
                    |row| row.get(0),
                )?;
                if cached
                    .query_row(params![id, key], |_| Ok(()))
                    .optional()?
                    .is_none()
                {
                    pending.push((id, i));
                }
            }
        }
        tx.commit()?;
        Ok(pending)
    }

    pub fn save(
        &mut self,
        source: Source,
        model: &str,
        ids: &[(i64, usize)],
        rows: &[Vec<i8>],
    ) -> Result<()> {
        ensure!(ids.len() == rows.len() && !rows.is_empty(), "向量数量异常");
        let key = source.key(model);
        let tx = self.0.transaction()?;
        let dim: Option<u32> = tx
            .query_row(
                "SELECT length(v) FROM chunks c JOIN vectors v ON v.chunk_id=c.id WHERE v.model=?1 AND c.text_id=?2 LIMIT 1",
                params![key,source.text],
                |r| r.get(0),
            )
            .optional()?;
        let dim = dim.map_or(rows[0].len(), |n| n as usize);
        {
            let mut save = tx.prepare("INSERT INTO vectors(chunk_id,model,v) VALUES(?1,?2,?3)")?;
            for (&(id, _), v) in ids.iter().zip(rows) {
                ensure!(dim > 0 && v.len() == dim, "向量维度不一致");
                let bytes: Vec<u8> = v.iter().map(|&n| n as u8).collect();
                save.execute(params![id, key, bytes])?;
            }
        }
        tx.commit()?;
        Ok(())
    }
}
