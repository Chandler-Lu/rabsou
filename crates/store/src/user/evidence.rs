// SPDX-License-Identifier: AGPL-3.0-only
//! 项目内的摘录独立于索引生命周期，删除文件仍保留原文快照。
use super::*;

#[derive(Default, Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub id: i64,
    pub file_id: i64,
    #[serde(skip)]
    pub text_id: i64,
    #[serde(skip)]
    pub seq: i64,
    #[serde(skip)]
    pub start: usize,
    #[serde(skip)]
    pub end: usize,
    pub name: String,
    pub rel_path: String,
    pub location: String,
    pub quote: String,
    pub note: Option<String>,
    pub origin: String,
    pub question: Option<String>,
    pub created: i64,
    pub stale: bool,
}

impl User {
    pub fn add_evidence(&mut self, project: i64, items: &[Entry]) -> Result<()> {
        ensure!(!items.is_empty());
        let tx = self.0.transaction()?;
        for e in items {
            ensure!(e.end == e.start + e.quote.len() && !e.quote.trim().is_empty());
            tx.execute(r#"INSERT INTO evidence(project_id,file_id,text_id,seq,start,"end",name,rel_path,location,quote,origin,question,ord,created)
               SELECT ?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,COALESCE(MAX(ord),0)+1,?13 FROM evidence WHERE project_id=?1"#,
               params![project,e.file_id,e.text_id,e.seq,e.start as i64,e.end as i64,e.name,e.rel_path,e.location,e.quote,e.origin,e.question,now()])?;
        }
        Ok(tx.commit()?)
    }

    pub fn evidence(&self, project: i64) -> Result<Vec<Entry>> {
        let mut stmt = self.0.prepare(r#"SELECT id,file_id,text_id,seq,start,"end",name,rel_path,location,quote,note,origin,question,created
            FROM evidence WHERE project_id=? ORDER BY ord,id"#)?;
        Ok(stmt
            .query_map([project], |r| {
                Ok(Entry {
                    id: r.get(0)?,
                    file_id: r.get(1)?,
                    text_id: r.get(2)?,
                    seq: r.get(3)?,
                    start: r.get::<_, u32>(4)? as usize,
                    end: r.get::<_, u32>(5)? as usize,
                    name: r.get(6)?,
                    rel_path: r.get(7)?,
                    location: r.get(8)?,
                    quote: r.get(9)?,
                    note: r.get(10)?,
                    origin: r.get(11)?,
                    question: r.get(12)?,
                    created: r.get(13)?,
                    stale: false,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn relocate(&self, project: i64, e: &Entry) -> Result<()> {
        ensure!(self.0.execute(r#"UPDATE evidence SET text_id=?3,seq=?4,start=?5,"end"=?6,location=?7,name=?8,rel_path=?9 WHERE project_id=?1 AND id=?2 AND quote=?10"#,
            params![project,e.id,e.text_id,e.seq,e.start as i64,e.end as i64,e.location,e.name,e.rel_path,e.quote])? == 1);
        Ok(())
    }

    pub fn update_evidence(
        &mut self,
        project: i64,
        id: i64,
        note: Option<&str>,
        order: Option<&[i64]>,
    ) -> Result<()> {
        let tx = self.0.transaction()?;
        if let Some(text) = note {
            ensure!(
                tx.execute(
                    "UPDATE evidence SET note=NULLIF(?3,'') WHERE project_id=?1 AND id=?2",
                    params![project, id, text]
                )? == 1
            );
        }
        if let Some(ids) = order {
            let count: i64 = tx.query_row(
                "SELECT count(*) FROM evidence WHERE project_id=?1",
                [project],
                |r| r.get(0),
            )?;
            ensure!(
                ids.len() as i64 == count
                    && ids.iter().collect::<std::collections::HashSet<_>>().len() as i64 == count
            );
            for (i, item) in ids.iter().enumerate() {
                ensure!(
                    tx.execute(
                        "UPDATE evidence SET ord=?3 WHERE project_id=?1 AND id=?2",
                        params![project, item, i as i64 + 1]
                    )? == 1
                );
            }
        }
        Ok(tx.commit()?)
    }

    pub fn delete_evidence(&self, project: i64, id: i64) -> Result<()> {
        ensure!(
            self.0.execute(
                "DELETE FROM evidence WHERE project_id=? AND id=?",
                [project, id]
            )? == 1
        );
        Ok(())
    }

    /// 只清空用户确认的项目清单。确认期间增删或调整过顺序时保留全部摘录。
    pub fn clear_evidence(&mut self, project: i64, expected: &[i64]) -> Result<bool> {
        let tx = self.0.transaction()?;
        let ids = tx
            .prepare("SELECT id FROM evidence WHERE project_id=?1 ORDER BY ord,id")?
            .query_map([project], |row| row.get(0))?
            .collect::<rusqlite::Result<Vec<i64>>>()?;
        if ids.is_empty() || ids != expected {
            return Ok(false);
        }
        ensure!(tx.execute("DELETE FROM evidence WHERE project_id=?1", [project])? == ids.len());
        tx.commit()?;
        Ok(true)
    }
}

#[test]
fn clear_only_confirmed_project_entries() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = User::open(dir.path())?;
    let entry = |file_id| Entry {
        file_id,
        quote: "原文".into(),
        end: "原文".len(),
        origin: "preview".into(),
        ..Default::default()
    };
    db.add_evidence(1, &[entry(10), entry(11)])?;
    db.add_evidence(2, &[entry(10)])?;
    db.update_evidence(1, 1, Some("备注"), Some(&[2, 1]))?;
    assert!(!db.clear_evidence(2, &[2, 1])?);
    assert!(!db.clear_evidence(1, &[2, 3])?);
    assert!(!db.clear_evidence(1, &[1, 2])?);
    db.add_evidence(1, &[entry(12)])?;
    assert!(!db.clear_evidence(1, &[2, 1])?);
    assert_eq!(db.evidence(1)?[1].note.as_deref(), Some("备注"));
    assert!(db.clear_evidence(1, &[2, 1, 4])?);
    drop(db);
    let mut db = User::open(dir.path())?;
    assert!(db.evidence(1)?.is_empty());
    assert!(!db.clear_evidence(1, &[])?);
    assert_eq!(db.evidence(2)?[0].id, 3);
    db.add_evidence(1, &[entry(10)])?;
    assert_eq!(db.evidence(1)?.len(), 1);
    Ok(())
}

#[test]
fn project_isolation_order_notes_and_atomic_limits() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = User::open(dir.path())?;
    let fixture = |n| Entry {
        file_id: 7,
        quote: "字".repeat(n),
        origin: "preview".into(),
        end: n * 3,
        ..Default::default()
    };
    db.add_evidence(1, &[fixture(1), fixture(2000)])?;
    db.add_evidence(2, &[fixture(1)])?;
    assert!(db.add_evidence(1, &[fixture(5), fixture(2001)]).is_err());
    assert!(db.delete_evidence(2, 1).is_err());
    assert!(
        db.update_evidence(1, 1, Some("回滚"), Some(&[3, 2]))
            .is_err()
    );
    assert!(db.evidence(1)?[0].note.is_none());
    db.update_evidence(1, 2, Some("说明"), Some(&[2, 1]))?;
    let rows = db.evidence(1)?;
    assert_eq!(rows[0].note.as_deref(), Some("说明"));
    db.delete_evidence(1, 1)?;
    assert_eq!(db.evidence(1)?.len(), 1);
    assert_eq!(db.evidence(2)?.len(), 1);
    Ok(())
}
