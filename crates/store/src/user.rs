// SPDX-License-Identifier: AGPL-3.0-only
//! 主进程专用的个人检索库。索引重建与命令行都不打开它。
pub mod evidence;
use anyhow::{Result, ensure};
use rusqlite::{Connection, OpenFlags, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    pub id: i64,
    pub spec: Value,
    pub project_id: i64,
    pub name: Option<String>,
    pub last_used: i64,
    pub use_count: i64,
    pub last_total: Option<i64>,
}

#[derive(Serialize, Deserialize, Default)]
pub struct Library {
    pub saved: Vec<Saved>,
    pub synonyms: Vec<Synonyms>,
}

#[derive(Serialize, Deserialize)]
pub struct Saved {
    pub spec: Value,
    pub name: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Synonyms {
    pub terms: Vec<String>,
    pub enabled: bool,
    pub note: Option<String>,
}

pub struct User(Connection);

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

fn normalize(spec: &mut Value) {
    if let Some(text) = spec.get_mut("text") {
        *text = Value::String(
            text.as_str()
                .unwrap_or("")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" "),
        );
    }
    if let Some(filter) = spec.get_mut("filter").and_then(Value::as_object_mut) {
        for item in filter.values_mut() {
            if let Some(list) = item.as_array_mut() {
                list.sort_by_cached_key(Value::to_string);
            }
        }
    }
    if let Some(outer) = spec.get_mut("within").and_then(Value::as_array_mut) {
        for layer in outer {
            normalize(layer);
        }
    }
}

fn record(row: &rusqlite::Row<'_>) -> rusqlite::Result<Record> {
    let raw: String = row.get("spec")?;
    Ok(Record {
        id: row.get("id")?,
        spec: serde_json::from_str(&raw).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(1, rusqlite::types::Type::Text, Box::new(e))
        })?,
        project_id: row.get("project_id")?,
        name: row.get("name")?,
        last_used: row.get("last_used")?,
        use_count: row.get("use_count")?,
        last_total: row.get("last_total")?,
    })
}

impl User {
    pub fn open(dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(dir)?;
        let path = dir.join("user.db");
        let writable = || -> Result<Self> {
            let db = Connection::open(&path)?;
            let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
            ensure!(version <= 2, "检索库版本较新");
            db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA secure_delete=ON;")?;
            if version == 0 {
                db.execute_batch(include_str!("user.sql"))?;
            }
            if version < 2 {
                db.execute_batch(include_str!("user_v2.sql"))?;
            }
            Ok(Self(db))
        };
        writable().or_else(|_| {
            Ok(Self(Connection::open_with_flags(
                path,
                OpenFlags::SQLITE_OPEN_READ_ONLY,
            )?))
        })
    }

    pub fn templates(&self) -> Result<Vec<Value>> {
        let mut stmt = self.0.prepare(
            "SELECT id,name,fields FROM extract_templates ORDER BY updated DESC,id DESC",
        )?;
        let mut result = vec![];
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            result.push(serde_json::json!({"id":r.get::<_,i64>(0)?,"name":r.get::<_,String>(1)?,"fields":serde_json::from_str::<Value>(&r.get::<_,String>(2)?)?}));
        }
        Ok(result)
    }

    pub fn save_template(&self, name: &str, fields: &Value) -> Result<i64> {
        let name = name.trim();
        ensure!(
            !name.is_empty()
                && fields
                    .as_array()
                    .is_some_and(|v| (1..=12).contains(&v.len())),
            "模板无效"
        );
        Ok(self.0.query_row("INSERT INTO extract_templates(name,fields,updated) VALUES(?1,?2,?3)
            ON CONFLICT(name) DO UPDATE SET fields=excluded.fields,updated=excluded.updated RETURNING id",params![name,fields.to_string(),now()],|r|r.get(0))?)
    }

    pub fn delete_template(&self, id: i64) -> Result<()> {
        self.0
            .execute("DELETE FROM extract_templates WHERE id=?1", [id])?;
        Ok(())
    }

    fn write(
        db: &Connection,
        spec: &Value,
        project: i64,
        total: Option<i64>,
        name: Option<&str>,
    ) -> Result<Record> {
        let name = name.map(str::trim);
        ensure!(name.is_none_or(|n| !n.is_empty()), "名称为空");
        ensure!(
            spec["text"].as_str().is_some_and(|t| !t.trim().is_empty()),
            "查询为空"
        );
        let mut canonical = spec.clone();
        normalize(&mut canonical);
        canonical.sort_all_objects();
        let hash = blake3::hash(&serde_json::to_vec(&canonical)?);
        let sql="INSERT INTO searches(spec,spec_hash,project_id,name,saved_at,last_used,last_total)
            VALUES(?1,?2,?3,?4,CASE WHEN ?4 IS NOT NULL THEN ?5 END,?5,?6)
            ON CONFLICT(spec_hash,project_id) DO UPDATE SET
            spec=excluded.spec, name=coalesce(excluded.name,name), saved_at=coalesce(excluded.saved_at,saved_at),
            last_used=excluded.last_used, use_count=use_count+(excluded.name IS NULL),
            last_total=coalesce(excluded.last_total,last_total) RETURNING *";
        Ok(db.query_row(
            sql,
            params![
                serde_json::to_string(spec)?,
                hash.as_bytes(),
                project,
                name,
                now(),
                total
            ],
            record,
        )?)
    }

    pub fn put(
        &mut self,
        spec: &Value,
        project: i64,
        total: Option<i64>,
        name: Option<&str>,
    ) -> Result<Record> {
        let tx = self.0.transaction()?;
        let result = Self::write(&tx, spec, project, total, name)?;
        tx.execute("DELETE FROM searches WHERE id IN (SELECT id FROM searches WHERE name IS NULL ORDER BY last_used DESC,id DESC LIMIT -1 OFFSET 100)",[])?;
        tx.commit()?;
        Ok(result)
    }

    pub fn list(&self, limit: usize, filter: &str) -> Result<Vec<Record>> {
        let mut stmt = self
            .0
            .prepare("SELECT * FROM searches ORDER BY name IS NULL, last_used DESC,id DESC")?;
        let needle = filter.trim().to_lowercase();
        let mut recent = 0;
        let mut rows = Vec::new();
        for result in stmt.query_map([], record)? {
            let row = result?;
            if !needle.is_empty()
                && ![row.name.as_deref(), row.spec["text"].as_str()]
                    .into_iter()
                    .flatten()
                    .any(|v| v.to_lowercase().contains(&needle))
            {
                continue;
            }
            if row.name.is_none() {
                if recent >= limit.min(100) {
                    break;
                }
                recent += 1;
            }
            rows.push(row);
        }
        Ok(rows)
    }

    pub fn rename(&self, id: i64, name: &str) -> Result<Record> {
        ensure!(!name.trim().is_empty(), "名称为空");
        Ok(self.0.query_row(
            "UPDATE searches SET name=? WHERE id=? AND name IS NOT NULL RETURNING *",
            params![name.trim(), id],
            record,
        )?)
    }

    pub fn delete(&self, id: i64, saved: bool) -> Result<()> {
        self.0.execute(
            "DELETE FROM searches WHERE id=? AND (name IS NOT NULL)=?",
            params![id, saved],
        )?;
        Ok(())
    }

    pub fn clear(&self) -> Result<()> {
        self.0
            .execute("DELETE FROM searches WHERE name IS NULL", [])?;
        let busy: i64 = self
            .0
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
        ensure!(busy == 0, "清空尚未完成");
        Ok(())
    }

    pub fn remove_project(&mut self, project: i64) -> Result<()> {
        ensure!(project > 0, "项目编号无效");
        let tx = self.0.transaction()?;
        tx.execute(
            "DELETE FROM searches WHERE project_id=? AND name IS NULL",
            [project],
        )?;
        tx.execute("DELETE FROM searches WHERE project_id=0 AND name IS NULL AND spec_hash IN (SELECT spec_hash FROM searches WHERE project_id=?)",[project])?;
        tx.execute(
            "UPDATE OR IGNORE searches SET project_id=0 WHERE project_id=?",
            [project],
        )?;
        tx.execute("DELETE FROM searches WHERE project_id=?", [project])?;
        tx.commit()?;
        Ok(())
    }

    pub fn save_synonyms(&mut self, groups: &[Synonyms]) -> Result<()> {
        let tx = self.0.transaction()?;
        tx.execute("DELETE FROM synonyms", [])?;
        for group in groups {
            tx.execute(
                "INSERT INTO synonyms(terms,enabled,note,updated) VALUES(?,?,?,?)",
                params![
                    serde_json::to_string(&group.clean_terms()?)?,
                    group.enabled,
                    group.note,
                    now()
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn read_synonyms(dir: &Path) -> Result<Vec<Synonyms>> {
        let path = dir.join("user.db");
        if !path.exists() {
            return Ok(vec![]);
        }
        // 无活跃日志时按只读快照打开，禁止 SQLite 为临时搜索建立 WAL 文件。
        if !dir.join("user.db-wal").exists() {
            let uri = path
                .to_string_lossy()
                .replace('\\', "/")
                .replace('%', "%25")
                .replace('?', "%3F")
                .replace('#', "%23");
            let sep = if uri.starts_with('/') { "" } else { "/" };
            return Self(Connection::open_with_flags(
                format!("file:{sep}{uri}?immutable=1"),
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
            )?)
            .synonyms();
        }
        Self(Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?)
        .synonyms()
    }

    pub fn synonyms(&self) -> Result<Vec<Synonyms>> {
        let mut stmt = self
            .0
            .prepare("SELECT terms,enabled,note FROM synonyms ORDER BY id")?;
        let mut rows = stmt.query([])?;
        let mut groups = vec![];
        while let Some(row) = rows.next()? {
            groups.push(Synonyms {
                terms: serde_json::from_str(&row.get::<_, String>(0)?)?,
                enabled: row.get(1)?,
                note: row.get(2)?,
            });
        }
        Ok(groups)
    }

    pub fn library(&self) -> Result<Library> {
        let saved = self
            .list(0, "")?
            .into_iter()
            .filter_map(|row| {
                Some(Saved {
                    name: row.name?,
                    spec: row.spec,
                })
            })
            .collect();
        Ok(Library {
            saved,
            synonyms: self.synonyms()?,
        })
    }

    pub fn restore(&mut self, library: &Library) -> Result<()> {
        let tx = self.0.transaction()?;
        for item in &library.saved {
            Self::write(&tx, &item.spec, 0, None, Some(&item.name))?;
        }
        for group in &library.synonyms {
            let terms = serde_json::to_string(&group.clean_terms()?)?;
            tx.execute("INSERT INTO synonyms(terms,enabled,note,updated) SELECT ?1,?2,?3,?4 WHERE NOT EXISTS (SELECT 1 FROM synonyms WHERE terms=?1)",params![terms,group.enabled,group.note,now()])?;
        }
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn version_two_preserves_history_and_validates_templates() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut old = User(Connection::open(dir.path().join("user.db"))?);
        old.0.execute_batch(include_str!("user.sql"))?;
        old.put(&json!({"text":"样本"}), 1, Some(3), None)?;
        drop(old);
        let db = User::open(dir.path())?;
        assert_eq!(
            db.0.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?,
            2
        );
        assert_eq!(db.list(10, "")?[0].spec["text"], "样本");
        let plan = json!([{"name":"日期","kind":"date","hint":""}]);
        let id = db.save_template("合同", &plan)?;
        assert_eq!(db.save_template("合同", &plan)?, id);
        assert_eq!(db.templates()?[0]["fields"], plan);
        assert!(db.save_template("空", &json!([])).is_err());
        db.delete_template(id)?;
        assert!(db.templates()?.is_empty());
        Ok(())
    }

    #[test]
    fn retention_privacy_and_library() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut db = User::open(dir.path())?;
        let a = json!({"text":"  导出   报表","filter":{"exts":["pdf","doc"]}});
        let b = json!({"filter":{"exts":["doc","pdf"]},"text":"导出 报表"});
        let first = db.put(&a, 1, Some(1), None)?;
        let again = db.put(&b, 1, Some(0), None)?;
        assert_eq!(
            (again.id, again.use_count, again.last_total),
            (first.id, 2, Some(0))
        );
        assert_ne!(first.id, db.put(&a, 2, None, None)?.id);
        let saved = db.put(&b, 1, None, Some("季报"))?;
        db.rename(saved.id, "月报")?;
        for i in 0..130 {
            db.put(&json!({"text":format!("查询{i}")}), 2, None, None)?;
        }
        assert_eq!(db.list(200, "")?.len(), 101);
        assert_eq!(db.list(10, "")?.len(), 11);
        assert_eq!(db.list(10, "月报")?[0].id, saved.id);
        db.delete(db.list(1, "")?[1].id, false)?;
        assert_eq!(db.list(100, "")?.len(), 100);
        db.remove_project(2)?;
        db.remove_project(1)?;
        assert_eq!(db.list(100, "")?.len(), 1);
        assert_eq!(db.list(1, "")?[0].project_id, 0);
        let marker = "private_history_marker_4531";
        db.put(&json!({"text":marker}), 1, Some(0), None)?;
        let library = db.library()?;
        assert!(!serde_json::to_string(&library)?.contains(marker));
        db.clear()?;
        for entry in std::fs::read_dir(dir.path())? {
            let bytes = std::fs::read(entry?.path())?;
            assert!(!bytes.windows(marker.len()).any(|s| s == marker.as_bytes()));
        }
        assert_eq!(db.list(0, "")?.len(), 1);
        db.delete(saved.id, true)?;
        assert!(db.list(100, "")?.is_empty());
        db.restore(&library)?;
        assert_eq!(db.list(100, "")?[0].name.as_deref(), Some("月报"));
        db.0.execute_batch("PRAGMA user_version=8")?;
        drop(db);
        let mut future = User::open(dir.path())?;
        assert_eq!(future.list(1, "")?.len(), 1);
        assert!(future.put(&a, 1, None, None).is_err());
        Ok(())
    }
}

impl Synonyms {
    pub fn clean_terms(&self) -> Result<Vec<String>> {
        ensure!(
            (2..=16).contains(&self.terms.len()),
            "每组须有 2 到 16 个词"
        );
        let mut terms = vec![];
        for term in &self.terms {
            let term = term.trim();
            ensure!(
                !term.is_empty()
                    && !term.starts_with('#')
                    && !term.contains([',', '，', '\r', '\n']),
                "词条格式无效"
            );
            let mut builder = text::TextBuilder::default();
            builder.push(text::Loc::Whole, term);
            let clean = builder.finish().text;
            ensure!(
                !clean.is_empty()
                    && !terms
                        .iter()
                        .any(|t: &String| text::index_text(t) == text::index_text(&clean)),
                "词条重复"
            );
            terms.push(clean);
        }
        Ok(terms)
    }

    pub fn decode(source: &str) -> Result<Vec<Self>> {
        let mut groups = vec![];
        let mut meta = None;
        for line in source.trim_start_matches('\u{feff}').lines().map(str::trim) {
            if let Some(note) = line.strip_prefix("# RabSou ") {
                meta = serde_json::from_str::<(bool, Option<String>)>(note).ok();
            }
            if line.starts_with('#') || line.is_empty() {
                continue;
            }
            let (enabled, note) = meta.take().unwrap_or((true, None));
            let mut group = Self {
                terms: line.split([',', '，']).map(str::to_owned).collect(),
                enabled,
                note,
            };
            group.terms = group.clean_terms()?;
            groups.push(group);
        }
        Ok(groups)
    }

    pub fn encode(groups: &[Self]) -> Result<String> {
        let mut text = String::new();
        for group in groups {
            if !group.enabled || group.note.is_some() {
                text.push_str(&format!(
                    "# RabSou {}\n",
                    serde_json::to_string(&(group.enabled, &group.note))?
                ));
            }
            text.push_str(&group.clean_terms()?.join(", "));
            text.push('\n');
        }
        Ok(text)
    }
}

#[test]
fn synonyms_round_trip() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = User::open(dir.path())?;
    let mut groups = Synonyms::decode("\u{feff}# 说明\n电解液， electrolyte\nCafe\u{301}, 咖啡")?;
    groups[0].enabled = false;
    groups[0].note = Some("自定义\n注释".into());
    assert_eq!(groups[1].terms[0], "Café");
    db.save_synonyms(&groups)?;
    assert_eq!(
        Synonyms::decode(&Synonyms::encode(&db.synonyms()?)?)?,
        groups
    );
    assert!(Synonyms::decode("abc，ＡＢＣ").is_err());
    assert!(Synonyms::decode("只写一个").is_err());
    assert_eq!(db.synonyms()?, groups);
    Ok(())
}
