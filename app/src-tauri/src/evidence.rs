// SPDX-License-Identifier: AGPL-3.0-only
//! 所有摘录都从当前项目的规范文本取回。前端仅指定范围和出处。
mod export;
use crate::{Desktop, data_dir, history};
use egress::{Result, api};
pub use export::*;
use serde::Deserialize;
use store::{Reader, user::evidence::Entry};
use tauri::{AppHandle, Manager};
use text::CanonicalText;

const FAILED: &str = "无法访问证据包";
const CHANGED: &str = "原文已变化";
const LIMIT: &str = "请选择 1 至 2000 字";

fn session(app: &AppHandle, generation: u64) -> Result<(std::sync::Arc<rabsou::Session>, i64)> {
    let s = app.state::<Desktop>().session()?;
    if s.status.generation != generation {
        return Err(CHANGED);
    }
    let project = s.status.project_id.ok_or("请先选择项目")?;
    Ok((s, project))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Selection {
    file_id: i64,
    start: usize,
    end: Option<usize>,
    quote: Option<String>,
}

fn bytes(text: &str, units: usize) -> Result<usize> {
    let mut n = 0;
    for (at, c) in text.char_indices() {
        if n == units {
            return Ok(at);
        }
        n += c.len_utf16();
        if n > units {
            return Err(CHANGED);
        }
    }
    if n == units {
        Ok(text.len())
    } else {
        Err(CHANGED)
    }
}

fn selection(doc: &CanonicalText, s: &Selection, preview: bool) -> Result<Entry> {
    let (start, end) = if preview {
        let last = s.end.ok_or(LIMIT)?;
        if last <= s.start || last - s.start > 4000 {
            return Err(LIMIT);
        }
        let start = bytes(&doc.text, s.start)?;
        (start, start + bytes(&doc.text[start..], last - s.start)?)
    } else {
        let quote = s.quote.as_deref().ok_or(LIMIT)?;
        let end = s.start.checked_add(quote.len()).ok_or(CHANGED)?;
        if doc.text.get(s.start..end) != Some(quote) {
            return Err(CHANGED);
        }
        (s.start, end)
    };
    let quote = doc.text.get(start..end).ok_or(CHANGED)?;
    if quote.trim().is_empty() || quote.chars().count() > 2000 {
        return Err(LIMIT);
    }
    Ok(Entry {
        file_id: s.file_id,
        start,
        end,
        quote: quote.into(),
        location: api::location(doc.loc_at(start).ok_or(CHANGED)?),
        ..Default::default()
    })
}

#[tauri::command]
pub async fn evidence_add(
    app: AppHandle,
    generation: u64,
    selections: Vec<Selection>,
    origin: String,
    question: Option<String>,
) -> Result<()> {
    tauri::async_runtime::spawn_blocking(move || {
        let (s, project) = session(&app, generation)?;
        if !matches!(origin.as_str(), "preview" | "answer" | "compare")
            || selections.is_empty()
            || question.as_ref().is_some_and(|q| q.chars().count() > 2000)
        {
            return Err(FAILED);
        }
        let reader = Reader::open(&data_dir(&app)?).map_err(|_| FAILED)?;
        let mut entries = vec![];
        let mut last = None;
        for sel in selections {
            let source = reader.file_source(sel.file_id).map_err(|_| CHANGED)?;
            let (name, path) = s.evidence_file(source).ok_or(CHANGED)?;
            if last.as_ref().is_none_or(|(id, _)| *id != source.text) {
                last = Some((
                    source.text,
                    reader.document(source.text).map_err(|_| CHANGED)?,
                ));
            }
            let mut entry = selection(&last.as_ref().ok_or(CHANGED)?.1, &sel, origin == "preview")?;
            entry.text_id = source.text;
            entry.seq = source.seq;
            entry.name = name.into();
            entry.rel_path = path.into();
            entry.origin = origin.clone();
            entry.question = question.clone();
            entries.push(entry);
        }
        session(&app, generation)?;
        history::db(&app)?
            .add_evidence(project, &entries)
            .map_err(|_| FAILED)
    })
    .await
    .map_err(|_| FAILED)?
}

fn relocate(e: &mut Entry, doc: &CanonicalText) -> bool {
    let Some(start) = doc
        .text
        .match_indices(&e.quote)
        .map(|(at, _)| at)
        .min_by_key(|&at| at.abs_diff(e.start))
    else {
        return false;
    };
    let Some(location) = doc.loc_at(start) else {
        return false;
    };
    e.start = start;
    e.end = start + e.quote.len();
    e.location = api::location(location);
    true
}

fn list(app: &AppHandle, generation: u64) -> Result<Vec<Entry>> {
    let (s, project) = session(app, generation)?;
    let db = history::db(app)?;
    let reader = Reader::open(&data_dir(app)?).map_err(|_| FAILED)?;
    let entries = refresh(&s, project, &db, &reader)?;
    session(app, generation)?;
    Ok(entries)
}

fn refresh(
    s: &rabsou::Session,
    project: i64,
    db: &store::user::User,
    reader: &Reader,
) -> Result<Vec<Entry>> {
    let mut entries = db.evidence(project).map_err(|_| FAILED)?;
    for e in &mut entries {
        e.stale = true;
        let Ok(source) = reader.file_source(e.file_id) else {
            continue;
        };
        let Some((name, path)) = s.evidence_file(source) else {
            continue;
        };
        let changed = e.seq != source.seq || e.text_id != source.text;
        if changed {
            let doc = reader.document(source.text).map_err(|_| FAILED)?;
            if !relocate(e, &doc) {
                continue;
            }
            e.seq = source.seq;
            e.text_id = source.text;
        }
        if changed || e.name != name || e.rel_path != path {
            e.name = name.into();
            e.rel_path = path.into();
            db.relocate(project, e).map_err(|_| FAILED)?;
        }
        e.stale = false;
    }
    Ok(entries)
}

#[tauri::command]
pub async fn evidence_list(app: AppHandle, generation: u64) -> Result<Vec<Entry>> {
    tauri::async_runtime::spawn_blocking(move || list(&app, generation))
        .await
        .map_err(|_| FAILED)?
}

#[tauri::command]
pub async fn evidence_context(app: AppHandle, generation: u64, id: i64) -> Result<[String; 3]> {
    tauri::async_runtime::spawn_blocking(move || {
        let e = list(&app, generation)?
            .into_iter()
            .find(|e| e.id == id && !e.stale)
            .ok_or(CHANGED)?;
        let doc = Reader::open(&data_dir(&app)?)
            .and_then(|db| db.document(e.text_id))
            .map_err(|_| CHANGED)?;
        if doc.text.get(e.start..e.end) != Some(&e.quote) {
            return Err(CHANGED);
        }
        let before = &doc.text[..e.start];
        let after = &doc.text[e.end..];
        let from = before.char_indices().rev().nth(199).map_or(0, |(i, _)| i);
        let to = after
            .char_indices()
            .nth(200)
            .map_or(after.len(), |(i, _)| i);
        Ok([before[from..].into(), e.quote, after[..to].into()])
    })
    .await
    .map_err(|_| FAILED)?
}

#[tauri::command]
pub fn evidence_update(
    app: AppHandle,
    generation: u64,
    id: i64,
    note: Option<String>,
    order: Option<Vec<i64>>,
) -> Result<()> {
    let (_, project) = session(&app, generation)?;
    history::db(&app)?
        .update_evidence(project, id, note.as_deref(), order.as_deref())
        .map_err(|_| FAILED)
}
#[tauri::command]
pub fn evidence_delete(app: AppHandle, generation: u64, id: i64) -> Result<()> {
    let (_, project) = session(&app, generation)?;
    history::db(&app)?
        .delete_evidence(project, id)
        .map_err(|_| FAILED)
}

#[tauri::command]
pub async fn evidence_clear(app: AppHandle, generation: u64, ids: Vec<i64>) -> Result<bool> {
    tauri::async_runtime::spawn_blocking(move || {
        let (_, project) = session(&app, generation)?;
        history::db(&app)?
            .clear_evidence(project, &ids)
            .map_err(|_| FAILED)
    })
    .await
    .map_err(|_| FAILED)?
}

#[test]
fn preview_offsets_and_changed_sources() {
    let doc = CanonicalText::from_lines("😀原文");
    let mut s = Selection {
        file_id: 1,
        start: 2,
        end: Some(4),
        quote: None,
    };
    let mut e = selection(&doc, &s, true).unwrap();
    assert_eq!(e.quote, "原文");
    s.start = 1;
    assert!(selection(&doc, &s, true).is_err());
    assert!(relocate(&mut e, &CanonicalText::from_lines("前言\n原文")));
    assert_eq!(e.location, "第 2 行");
    assert!(!relocate(&mut e, &CanonicalText::from_lines("删除")));
    assert_eq!(e.quote, "原文");
}

#[test]
#[ignore = "需先构建 rabsou-cli"]
fn reopen_after_edit_and_removal() {
    use std::{fs, process::Command};
    let cli = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join(format!("rabsou-cli{}", std::env::consts::EXE_SUFFIX));
    let tmp = tempfile::tempdir().unwrap();
    let docs = tmp.path().join("docs");
    let data = tmp.path().join("db");
    fs::create_dir(&docs).unwrap();
    let file = docs.join("sample.txt");
    fs::write(&file, "原文").unwrap();
    let run = || {
        let mut c = Command::new(&cli);
        c.arg("--data").arg(&data);
        c
    };
    assert!(
        run()
            .args(["root", "add"])
            .arg(&docs)
            .output()
            .unwrap()
            .status
            .success()
    );
    let open = || {
        assert!(run().arg("index").output().unwrap().status.success());
        rabsou::Session::open(&data, 1, 0).unwrap()
    };
    let s = open();
    let project = s.status.project_id.unwrap();
    let source = Reader::open(&data)
        .unwrap()
        .file_sources()
        .unwrap()
        .into_values()
        .next()
        .unwrap();
    let mut db = store::user::User::open(&data).unwrap();
    db.add_evidence(
        project,
        &[Entry {
            file_id: source.file,
            text_id: source.text,
            seq: source.seq,
            start: 0,
            end: 6,
            quote: "原文".into(),
            location: "第 1 行".into(),
            origin: "preview".into(),
            name: "sample.txt".into(),
            ..Default::default()
        }],
    )
    .unwrap();
    drop(db);
    drop(s);
    let inspect = || {
        let s = open();
        let db = store::user::User::open(&data).unwrap();
        let reader = Reader::open(&data).unwrap();
        refresh(&s, project, &db, &reader).unwrap().pop().unwrap()
    };
    fs::write(&file, "添加前言\n原文").unwrap();
    let moved = inspect();
    assert!(!moved.stale);
    assert_eq!(moved.location, "第 2 行");
    assert_eq!(moved.start, "添加前言\n".len());
    fs::write(&file, "其他内容").unwrap();
    assert!(inspect().stale);
    fs::write(&file, "原文已恢复").unwrap();
    assert!(!inspect().stale);
    fs::remove_file(file).unwrap();
    let deleted = inspect();
    assert!(deleted.stale);
    assert_eq!(deleted.quote, "原文");
}
