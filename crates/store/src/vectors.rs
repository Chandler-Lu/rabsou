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

/// 与当前桌面项目的可见文件求交后才用于召回。
impl Reader {
    /// 从已完成的检索中取少量候选时，不枚举其他文件及其他项目。
    pub fn file_source(&self, file: i64) -> Result<Source> {
        Ok(self
            .0
            .prepare_cached(
                "SELECT f.root_id, t.id, t.seq FROM files f JOIN texts t ON t.id=f.text_id
             WHERE f.id=?1 AND f.status IN ('ok','partial')",
            )?
            .query_row([file], |row| {
                Ok(Source {
                    file,
                    root: row.get(0)?,
                    text: row.get(1)?,
                    seq: row.get(2)?,
                })
            })?)
    }

    pub fn file_sources(&self) -> Result<std::collections::HashMap<i64, Source>> {
        let mut stmt=self.0.prepare("SELECT f.root_id,f.id,t.id,t.seq FROM files f JOIN texts t ON t.id=f.text_id WHERE f.status IN ('ok','partial')")?;
        let rows = stmt.query_map([], |r| {
            let file = r.get(1)?;
            Ok((
                file,
                Source {
                    root: r.get(0)?,
                    file,
                    text: r.get(2)?,
                    seq: r.get(3)?,
                },
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

pub struct Vector {
    pub text: i64,
    pub seq: i64,
    pub ord: u32,
    pub data: Vec<u8>,
}

/// 单个查询会话按需载入一个模型。其他连接写入后，下次查询重新载入。
#[derive(Default)]
pub struct Cache {
    db: Option<Connection>,
    key: Option<(String, i64)>,
    rows: Vec<Vector>,
}

impl Cache {
    pub fn load(&mut self, dir: &Path, model: &str) -> Result<&[Vector]> {
        let path = dir.join("vectors.db");
        if !path.is_file() {
            return Ok(&[]);
        }
        if self.db.is_none() {
            self.db = Some(Connection::open_with_flags(
                path,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )?);
        }
        let db = self.db.as_mut().unwrap();
        let version: i64 = db.query_row("PRAGMA data_version", [], |r| r.get(0))?;
        let key = (model.to_owned(), version);
        if self.key.as_ref() != Some(&key) {
            self.key = None;
            self.rows.clear();
            let mut stmt=db.prepare("SELECT c.text_id,CAST(substr(v.model,length(?1)+2) AS INTEGER),c.ord,v.v FROM vectors v
                JOIN chunks c ON v.chunk_id=c.id WHERE substr(v.model,1,length(?1)+1)=?1||':' ORDER BY c.text_id,c.ord")?;
            let mut rows = stmt.query([model])?;
            while let Some(row) = rows.next()? {
                self.rows.push(Vector {
                    text: row.get(0)?,
                    seq: row.get(1)?,
                    ord: row.get(2)?,
                    data: row.get(3)?,
                });
            }
            self.key = Some(key);
        }
        Ok(&self.rows)
    }
}

#[derive(Serialize)]
pub struct Usage {
    pub model: String,
    pub bytes: i64,
    pub parts: i64,
}

/// 向量行的最后一段是原文序号。模型键自身也可能含有多个冒号。
pub fn usage(dir: &Path) -> Result<Vec<Usage>> {
    let path = dir.join("vectors.db");
    if !path.is_file() {
        return Ok(vec![]);
    }
    let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut statement =
        db.prepare("SELECT model, sum(length(v)),count(*) FROM vectors GROUP BY model")?;
    let mut rows = statement.query([])?;
    let mut models = std::collections::BTreeMap::new();
    while let Some(row) = rows.next()? {
        let key: String = row.get(0)?;
        let Some((model, _)) = key.rsplit_once(':') else {
            continue;
        };
        let entry = models.entry(model.to_owned()).or_insert_with(|| Usage {
            model: model.into(),
            bytes: 0,
            parts: 0,
        });
        entry.bytes += row.get::<_, i64>(1)?;
        entry.parts += row.get::<_, i64>(2)?;
    }
    Ok(models.into_values().collect())
}

impl Index {
    pub fn clear_model(&mut self, model: &str) -> Result<usize> {
        ensure!(!model.is_empty());
        // 完整匹配原文序号，保留其他模型的向量和所有共享分块。
        Ok(self.0.execute("DELETE FROM vectors WHERE model=?1||':'||CAST(CAST(substr(model,length(?1)+2) AS INTEGER) AS TEXT)", [model])?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deletes_one_model_with_colons_and_preserves_shared_chunks() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let _w = crate::Writer::create(dir.path())?;
        let mut i = Index::open(dir.path())?;
        let s = Source {
            root: 1,
            file: 1,
            text: 1,
            seq: 71,
        };
        let parts = [Chunk {
            start: 0,
            end: 3,
            heading: String::new(),
        }];
        for model in ["local:test:512", "local:test:512:64", "local:test:51"] {
            let ids = i.prepare(s, model, &parts)?;
            i.save(s, model, &ids, &[vec![1, -2]])?;
        }
        assert_eq!(usage(dir.path())?.len(), 3);
        assert_eq!(i.clear_model("local:test:512")?, 1);
        assert_eq!(i.cached(s, "local:test:512:64")?, Some(1));
        assert_eq!(i.cached(s, "local:test:512")?, None);
        let left = usage(dir.path())?;
        assert_eq!(left.len(), 2);
        assert_eq!(left[0].bytes, 2);
        Ok(())
    }
}
