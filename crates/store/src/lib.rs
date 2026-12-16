// SPDX-License-Identifier: AGPL-3.0-only
//! 原文库。建库和只读查询分别使用独立连接。
use anyhow::{Result, ensure};
use rusqlite::{Connection, OpenFlags, params};
use std::{fs, path::Path};
use text::{CanonicalText, MAX_TEXT_BYTES, NORM_VERSION};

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
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.recursive(true).create(dir)?;
    let path = dir.join("main.db");
    fs::File::create_new(&path)?;
    let mut db = Connection::open(path)?;
    db.execute_batch(include_str!("schema.sql"))?;
    let tx = db.transaction()?;
    tx.execute(
        "INSERT INTO meta VALUES ('schema_version','1'),('commit_seq','0'),('norm_version',?1)",
        [NORM_VERSION.to_string()],
    )?;
    {
        let mut insert = tx.prepare(
            "INSERT INTO texts(content_hash,parser,parser_version,char_len,body,spans,flags,seq)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8) ON CONFLICT(content_hash,parser) DO NOTHING",
        )?;
        let mut seq = 0i64;
        for input in inputs {
            let doc = input.document;
            ensure!(doc.text.len() <= MAX_TEXT_BYTES, "文本超限");
            let positions = rmp_serde::to_vec(&(doc.spans, doc.sheet_names))?;
            let added = insert.execute(params![
                input.hash.as_slice(),
                input.parser,
                input.version,
                u32::try_from(doc.text.chars().count())?,
                zstd::bulk::compress(doc.text.as_bytes(), 3)?,
                zstd::bulk::compress(&positions, 3)?,
                doc.partial,
                seq + 1
            ])?;
            seq += added as i64;
        }
        tx.execute(
            "UPDATE meta SET value=?1 WHERE key='commit_seq'",
            [seq.to_string()],
        )?;
    }
    tx.commit()?;
    Ok(())
}

pub struct Reader(Connection);

impl Reader {
    pub fn open(dir: &Path) -> Result<Self> {
        let db = Connection::open_with_flags(
            dir.join("main.db"),
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        let version: String =
            db.query_row("SELECT value FROM meta WHERE key='norm_version'", [], |r| {
                r.get(0)
            })?;
        ensure!(version == NORM_VERSION.to_string(), "需要重建索引");
        Ok(Self(db))
    }

    pub fn text_id(&self, hash: &[u8; 32], parser: &str) -> Result<i64> {
        Ok(self
            .0
            .prepare_cached("SELECT id FROM texts WHERE content_hash=?1 AND parser=?2")?
            .query_row(params![hash.as_slice(), parser], |row| row.get(0))?)
    }

    pub fn sequence(&self) -> Result<i64> {
        let seq: String =
            self.0
                .query_row("SELECT value FROM meta WHERE key='commit_seq'", [], |r| {
                    r.get(0)
                })?;
        Ok(seq.parse()?)
    }

    /// 全量核对从原文库枚举，不能依赖索引是否完整。
    pub fn lengths(&self) -> Result<Vec<(i64, u32)>> {
        let mut stmt = self
            .0
            .prepare("SELECT id,char_len FROM texts ORDER BY id")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn body(&self, id: i64) -> Result<String> {
        let mut stmt = self
            .0
            .prepare_cached("SELECT body FROM texts WHERE id=?1")?;
        let mut rows = stmt.query([id])?;
        let row = rows.next()?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        let data = row.get_ref(0)?.as_blob()?;
        // 本库使用单帧压缩，按帧头的实际长度分配，避免每篇都预留 64 MB。
        let size = zstd::zstd_safe::get_frame_content_size(data)
            .ok()
            .flatten()
            .ok_or_else(|| anyhow::anyhow!("无效的原文压缩帧"))?;
        ensure!(size <= MAX_TEXT_BYTES as u64, "原文解压长度超限");
        let bytes = zstd::bulk::decompress(data, size as usize)?;
        Ok(String::from_utf8(bytes)?)
    }

    pub fn document(&self, id: i64) -> Result<CanonicalText> {
        let (data, flags): (Vec<u8>, u32) =
            self.0
                .query_row("SELECT spans,flags FROM texts WHERE id=?1", [id], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })?;
        let (spans, sheet_names) = rmp_serde::from_read(zstd::Decoder::new(data.as_slice())?)?;
        Ok(CanonicalText {
            text: self.body(id)?,
            spans,
            sheet_names,
            partial: flags & 1 != 0,
        })
    }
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
