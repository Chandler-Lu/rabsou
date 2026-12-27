// SPDX-License-Identifier: AGPL-3.0-only
//! 原文库。建库和只读查询分别使用独立连接。
pub mod archives;
pub mod catalog;
pub mod egress;
pub mod health;
mod migration;
pub mod ocr;
pub mod projects;
pub mod user;
mod writer;
use anyhow::{Result, ensure};
use rusqlite::{Connection, OpenFlags, params};
use std::path::Path;
use text::{CanonicalText, MAX_TEXT_BYTES, NORM_VERSION};
pub use writer::{Batch, Writer, initialize_vectors};

pub struct Input<'a> {
    pub hash: [u8; 32],
    pub parser: &'a str,
    pub version: u32,
    pub document: CanonicalText,
}

impl Input<'_> {
    pub fn plain(raw: &str) -> Self {
        Self {
            hash: blake3::hash(raw.as_bytes()).into(),
            parser: "plain",
            version: 1,
            document: CanonicalText::from_lines(raw),
        }
    }
}

/// 只在新库中批量写入。即使传错目录也不覆盖已有数据库。
pub fn create<'a>(dir: &Path, inputs: impl IntoIterator<Item = Input<'a>>) -> Result<()> {
    let mut writer = Writer::create(dir)?;
    writer.transaction(|batch| {
        for input in inputs {
            batch.put(input)?;
        }
        Ok(())
    })
}

fn schema_version(db: &Connection) -> Result<u32> {
    let schema: String = db.query_row(
        "SELECT value FROM meta WHERE key='schema_version'",
        [],
        |r| r.get(0),
    )?;
    match schema.as_str() {
        "1" => Ok(1),
        "2" => Ok(2),
        _ => anyhow::bail!("不支持的数据库版本"),
    }
}

pub struct Reader(Connection);

impl Reader {
    pub fn open(dir: &Path) -> Result<Self> {
        let db = Connection::open_with_flags(
            dir.join("main.db"),
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        db.execute_batch("BEGIN DEFERRED")?;
        schema_version(&db)?;
        let version: String =
            db.query_row("SELECT value FROM meta WHERE key='norm_version'", [], |r| {
                r.get(0)
            })?;
        ensure!(version == NORM_VERSION.to_string(), "需要重建索引");
        Ok(Self(db))
    }

    pub fn file_state(&self, id: i64) -> Result<(String, u32, Option<u32>)> {
        Ok(self.0.query_row("SELECT f.status,coalesce(t.flags,0),t.parser_version FROM files f LEFT JOIN texts t ON t.id=f.text_id WHERE f.id=?1",[id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?)
    }

    pub fn text_id(&self, hash: &[u8; 32], parser: &str) -> Result<i64> {
        Ok(self
            .0
            .prepare_cached("SELECT id FROM texts WHERE content_hash=?1 AND parser=?2")?
            .query_row(params![hash.as_slice(), parser], |row| row.get(0))?)
    }

    pub fn content_hash(&self, id: i64) -> Result<[u8; 32]> {
        Ok(self
            .0
            .prepare_cached("SELECT content_hash FROM texts WHERE id=?1")?
            .query_row([id], |row| row.get(0))?)
    }

    pub fn sequence(&self) -> Result<i64> {
        let seq: String =
            self.0
                .query_row("SELECT value FROM meta WHERE key='commit_seq'", [], |r| {
                    r.get(0)
                })?;
        let seq = seq.parse()?;
        ensure!(seq >= 0, "原文库序号异常");
        Ok(seq)
    }

    /// 重建只枚举断点之后的编号，跳过已提交正文及其压缩帧。
    pub fn text_count(&self) -> Result<usize> {
        let count: i64 = self
            .0
            .query_row("SELECT count(*) FROM texts", [], |r| r.get(0))?;
        Ok(usize::try_from(count)?)
    }

    pub fn text_ids_after(&self, after: i64) -> Result<Vec<i64>> {
        let mut stmt = self
            .0
            .prepare("SELECT id FROM texts WHERE id>?1 ORDER BY id")?;
        Ok(stmt
            .query_map([after], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// 全量核对从原文库枚举，不能依赖索引是否完整。
    pub fn lengths(&self) -> Result<Vec<(i64, u32)>> {
        let mut stmt = self
            .0
            .prepare("SELECT id,char_len FROM texts ORDER BY id")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// 在同一份 SQLite 快照中读取序号、变更和原文。删除项没有正文。
    pub fn changes(&self, since: i64) -> Result<Vec<(i64, bool)>> {
        let mut stmt = self.0.prepare(
            "SELECT id, 0 FROM texts WHERE seq > ?1
             UNION ALL SELECT text_id, 1 FROM tombstones WHERE seq > ?1",
        )?;
        let rows = stmt.query_map([since], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn body(&self, id: i64) -> Result<String> {
        let mut stmt = self
            .0
            .prepare_cached("SELECT body FROM texts WHERE id=?1")?;
        let mut rows = stmt.query([id])?;
        let row = rows.next()?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        let data = row.get_ref(0)?.as_blob()?;
        decode(data)
    }

    /// 多个核对线程共用同一快照时，复制压缩帧后即可释放读锁。
    pub fn encoded_body(&self, id: i64) -> Result<EncodedBody> {
        Ok(self
            .0
            .prepare_cached("SELECT body FROM texts WHERE id=?1")?
            .query_row([id], |row| Ok(EncodedBody(row.get(0)?)))?)
    }

    pub fn document(&self, id: i64) -> Result<CanonicalText> {
        self.encoded_document(id)?.decode()
    }

    /// 复制压缩数据后释放读锁。解压大文档时搜索线程仍可读取其他正文。
    pub fn encoded_document(&self, id: i64) -> Result<EncodedDocument> {
        Ok(self.0.query_row(
            "SELECT body,spans,flags FROM texts WHERE id=?1",
            [id],
            |row| {
                Ok(EncodedDocument {
                    body: EncodedBody(row.get(0)?),
                    spans: row.get(1)?,
                    flags: row.get(2)?,
                })
            },
        )?)
    }
}

pub struct EncodedDocument {
    body: EncodedBody,
    spans: Vec<u8>,
    flags: u32,
}

impl EncodedDocument {
    pub fn encode(doc: CanonicalText) -> Result<Self> {
        Ok(Self {
            body: EncodedBody(zstd::bulk::compress(doc.text.as_bytes(), 1)?),
            spans: zstd::bulk::compress(&rmp_serde::to_vec(&(doc.spans, doc.sheet_names))?, 1)?,
            flags: doc.partial.into(),
        })
    }
    pub fn body_text(&self) -> Result<String> {
        decode(&self.body.0)
    }
    pub fn decode(self) -> Result<CanonicalText> {
        self.unpack()
    }
    pub fn unpack(&self) -> Result<CanonicalText> {
        let (spans, sheet_names) =
            rmp_serde::from_read(zstd::Decoder::new(self.spans.as_slice())?)?;
        Ok(CanonicalText {
            text: self.body_text()?,
            spans,
            sheet_names,
            partial: self.flags & 1 != 0,
        })
    }
}

pub struct EncodedBody(Vec<u8>);

impl EncodedBody {
    pub fn decode(self) -> Result<String> {
        decode(&self.0)
    }
}

fn decode(data: &[u8]) -> Result<String> {
    // 本库使用单帧压缩，按帧头的实际长度分配，避免每篇都预留 64 MB。
    let size = zstd::zstd_safe::get_frame_content_size(data)
        .ok()
        .flatten()
        .ok_or_else(|| anyhow::anyhow!("无效的原文压缩帧"))?;
    ensure!(size <= MAX_TEXT_BYTES as u64, "原文解压长度超限");
    let bytes = zstd::bulk::decompress(data, size as usize)?;
    Ok(String::from_utf8(bytes)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_deduplicate_by_hash_and_parser() -> Result<()> {
        let root = tempfile::tempdir()?;
        let s = "兔😀\r\n搜";
        let mut different = Input::plain(s);
        different.parser = "pdf";
        different.document.partial = true;
        different.document.sheet_names.push("表格".into());
        create(root.path(), [Input::plain(s), Input::plain(s), different])?;
        assert!(create(root.path(), []).is_err());
        let db = Reader::open(root.path())?;
        assert_eq!(db.sequence()?, 2);
        assert_eq!(db.lengths()?, [(1, 4), (2, 4)]);
        assert_eq!(db.document(1)?, CanonicalText::from_lines(s));
        let other = db.document(2)?;
        assert!(other.partial);
        assert_eq!(other.sheet_names, ["表格"]);
        assert!(db.body(3).is_err());
        assert!(db.0.execute("DELETE FROM texts", []).is_err());
        Ok(())
    }
}

pub mod vectors;
