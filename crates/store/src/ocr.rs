// SPDX-License-Identifier: AGPL-3.0-only
//! 文字框与对应正文共用一次事务。读取时按正文标记的引擎选择缓存版本。
use crate::{Batch, Reader};
use anyhow::Result;
use rusqlite::{OptionalExtension, params};
use text::OcrLine;

pub const PENDING: u32 = 2;
pub const GARBLED: u32 = 4;
pub const LOW_CONFIDENCE: u32 = 8;

fn lines(blob: &[u8]) -> Result<Vec<OcrLine>> {
    let length = zstd::zstd_safe::get_frame_content_size(blob)
        .ok()
        .flatten()
        .filter(|n| *n <= text::MAX_TEXT_BYTES as u64)
        .ok_or_else(|| anyhow::anyhow!("无效的识别结果"))?;
    let bytes = zstd::bulk::decompress(blob, length as usize)?;
    Ok(serde_json::from_slice(&bytes)?)
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct PictureLink {
    pub ordinal: u32,
    pub hash: [u8; 32],
    pub engine: String,
    pub anchor: text::Loc,
}

impl Batch<'_> {
    pub fn awaiting_pictures(
        &self,
        file: &crate::catalog::FileMeta,
        id: i64,
        hash: &[u8; 32],
    ) -> Result<bool> {
        Ok(self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM files f JOIN texts t ON t.id=f.text_id
             JOIN roots r ON r.id=f.root_id WHERE f.root_id=?1 AND f.rel_path=?2
             AND t.id=?3 AND t.content_hash=?4 AND t.parser='office@deferred'
             AND r.local_ocr=1 AND EXISTS(SELECT 1 FROM meta WHERE key='embedded:'||r.id))",
            params![file.root, file.relative, id, hash.as_slice()],
            |r| r.get(0),
        )?)
    }

    pub fn release_deferred(&mut self, id: i64) -> Result<()> {
        if self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM texts WHERE id=?1 AND parser='office@deferred'
            AND NOT EXISTS(SELECT 1 FROM files WHERE text_id=?1))",
            [id],
            |r| r.get::<_, bool>(0),
        )? {
            self.delete(id)?;
        }
        Ok(())
    }

    pub fn picture_links(&self, id: i64, links: &[PictureLink]) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO meta(key,value) VALUES('pictures:'||?1,?2)",
            params![id, serde_json::to_string(links)?],
        )?;
        Ok(())
    }

    pub fn clear_empty_pages(&self, hash: &[u8; 32]) -> Result<()> {
        self.db
            .prepare_cached("DELETE FROM ocr_pages WHERE content_hash=?1 AND confidence IS NULL")?
            .execute([hash.as_slice()])?;
        Ok(())
    }

    pub fn cached_page(
        &self,
        hash: &[u8; 32],
        page: u32,
        engine: &str,
    ) -> Result<Option<Vec<OcrLine>>> {
        let bytes: Option<Vec<u8>> = self
            .db
            .query_row(
                "SELECT result FROM ocr_pages WHERE content_hash=?1 AND page=?2 AND engine=?3",
                params![hash.as_slice(), page, engine],
                |r| r.get(0),
            )
            .optional()?;
        Ok(bytes.and_then(|data| lines(&data).ok()))
    }

    pub fn save_page(
        &self,
        hash: &[u8; 32],
        page: u32,
        engine: &str,
        rows: &[OcrLine],
    ) -> Result<()> {
        let conf = confidence(rows);
        let result = zstd::bulk::compress(&serde_json::to_vec(rows)?, 3)?;
        self.db.execute(
            "INSERT OR REPLACE INTO ocr_pages(content_hash,page,engine,confidence,result)
            VALUES(?1,?2,?3,?4,?5)",
            params![hash.as_slice(), page, engine, conf, result],
        )?;
        Ok(())
    }
}

pub fn confidence(rows: &[OcrLine]) -> Option<f32> {
    (!rows.is_empty()).then(|| rows.iter().map(|line| line.conf).sum::<f32>() / rows.len() as f32)
}

impl Reader {
    pub fn recognizing(&self) -> Result<std::collections::HashSet<i64>> {
        Ok(self
            .0
            .prepare("SELECT id FROM texts WHERE parser='office@deferred'")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn ocr_disabled(&self) -> Result<std::collections::BTreeSet<i64>> {
        Ok(self
            .0
            .prepare("SELECT id FROM roots WHERE local_ocr=0")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }
    fn picture_links(&self, id: i64) -> Result<Vec<PictureLink>> {
        let saved: Option<String> = self
            .0
            .query_row(
                "SELECT value FROM meta WHERE key='pictures:'||?1",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(saved
            .map(|s| serde_json::from_str(&s))
            .transpose()?
            .unwrap_or_default())
    }

    pub fn recognized_page(&self, id: i64, page: u32) -> Result<Option<Vec<OcrLine>>> {
        let bytes: Option<Vec<u8>> = self
            .0
            .query_row(
                "SELECT o.result FROM texts t JOIN ocr_pages o ON t.content_hash=o.content_hash
             AND instr(t.parser,'@')>0 AND o.engine=substr(t.parser,instr(t.parser,'@')+1)
             WHERE t.id=?1 AND o.page=?2",
                params![id, page],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(blob) = bytes {
            return Ok(Some(lines(&blob)?));
        }
        let Some(link) = self
            .picture_links(id)?
            .into_iter()
            .find(|p| p.ordinal == page)
        else {
            return Ok(None);
        };
        let blob: Option<Vec<u8>> = self
            .0
            .query_row(
                "SELECT result FROM ocr_pages WHERE content_hash=?1 AND page=0 AND engine=?2",
                params![link.hash.as_slice(), link.engine],
                |r| r.get(0),
            )
            .optional()?;
        blob.map(|v| lines(&v)).transpose()
    }

    pub fn low_confidence_pages(&self, id: i64) -> Result<Vec<u32>> {
        let mut stmt = self.0.prepare(
            "SELECT o.page FROM texts t JOIN ocr_pages o ON t.content_hash=o.content_hash
            AND o.engine=substr(t.parser,instr(t.parser,'@')+1)
            WHERE t.id=?1 AND t.flags & 8 != 0 AND o.confidence<0.8 ORDER BY o.page",
        )?;
        let mut low = stmt
            .query_map([id], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<u32>>>()?;
        for link in self.picture_links(id)? {
            let uncertain:bool=self.0.query_row("SELECT EXISTS(SELECT 1 FROM ocr_pages WHERE content_hash=?1 AND page=0 AND engine=?2 AND confidence<0.8)",params![link.hash.as_slice(),link.engine],|r|r.get(0))?;
            if uncertain {
                low.push(link.ordinal);
            }
        }
        Ok(low)
    }
}

#[test]
fn page_cache_isolated_by_engine_and_low_confidence_survives_reopen() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut writer = crate::Writer::create(dir.path())?;
    let mut item = crate::Input::plain("合成样本");
    let hash = item.hash;
    item.parser = "image@ppocrv6-small";
    let id = writer.transaction(|batch| {
        for (engine, conf) in [("ppocrv6-small", 0.65), ("ppocrv6-medium", 0.95)] {
            batch.save_page(
                &hash,
                0,
                engine,
                &[OcrLine {
                    text: "测试".into(),
                    rect: [0., 0., 1., 1.],
                    conf,
                }],
            )?;
        }
        assert!(batch.cached_page(&hash, 1, "ppocrv6-small")?.is_none());
        batch.put_with_flags(item, LOW_CONFIDENCE)
    })?;
    let db = Reader::open(dir.path())?;
    assert_eq!(db.low_confidence_pages(id)?, [0]);
    assert_eq!(db.recognized_page(id, 0)?.unwrap()[0].conf, 0.65);
    assert!(!db.document(id)?.partial);
    Ok(())
}
