// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::tables::Tasks;
use std::{path::Path, sync::Arc};
use text::Loc;
const STALE: &str = "资料或设置已更新，请重新提问";

#[derive(Serialize)]
pub struct Section {
    label: String,
    first: usize,
    end: usize,
    chars: usize,
}
#[derive(Serialize)]
pub struct Outline {
    name: String,
    chars: usize,
    sections: Vec<Section>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Selection {
    file_id: i64,
    first: Option<usize>,
    end: Option<usize>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    id: u64,
    generation: u64,
    query_id: u64,
    files: Vec<Selection>,
    question: String,
}

fn layout(doc: &text::CanonicalText) -> (Vec<store::vectors::Chunk>, Vec<Section>) {
    let mut blocks = semantic::split(doc);
    let mut sections: Vec<Section> = vec![];
    let mut previous = 0;
    let mut last = String::new();
    for (i, b) in blocks.iter_mut().enumerate() {
        // 相邻检索块有少量交叠。总结按原块号发送，每个字只进一个窗口。
        b.start = b.start.max(previous);
        previous = b.end;
        let pos = doc
            .spans
            .partition_point(|span| span.start <= b.start)
            .saturating_sub(1);
        let label = match doc.spans.get(pos).map(|span| span.loc) {
            Some(Loc::Pdf { page, .. } | Loc::Ocr { page, .. }) => format!("第 {} 页", page + 1),
            Some(Loc::Cell { sheet, .. }) => doc
                .sheet_names
                .get(sheet as usize)
                .cloned()
                .unwrap_or_else(|| format!("工作表 {}", sheet + 1)),
            Some(Loc::Slide { slide, .. }) => format!("第 {} 张幻灯片", slide + 1),
            _ => b.heading.clone(),
        };
        let chars = doc.text[b.start as usize..b.end as usize].chars().count();
        if last != label || sections.last().is_none_or(|s| s.chars + chars > 100000) {
            last = label.clone();
            sections.push(Section {
                label: if label.is_empty() {
                    format!("第 {} 段", i + 1)
                } else {
                    label
                },
                first: i,
                end: i,
                chars: 0,
            });
        }
        let section = sections.last_mut().unwrap();
        section.chars += chars;
        section.end = i + 1;
    }
    (blocks, sections)
}

fn select(dir: &Path, info: &rabsou::Document, selection: &Selection) -> Result<api::DocumentPlan> {
    let source = info.source.ok_or(STALE)?;
    let doc = store::Reader::open(dir)
        .and_then(|db| db.document(source.text))
        .map_err(|_| STALE)?;
    let (blocks, _) = layout(&doc);
    let first = selection.first.unwrap_or(0);
    let end = selection.end.unwrap_or(blocks.len());
    let selected = blocks
        .get(first..end)
        .filter(|v| !v.is_empty())
        .ok_or(STALE)?;
    let cfg = egress::load(dir)?;
    let identity = &cfg
        .roots
        .iter()
        .find(|r| r.id == source.root)
        .ok_or(STALE)?
        .identity;
    let items = selected
        .iter()
        .map(|b| api::Evidence {
            source,
            identity: identity.clone(),
            start: b.start,
            end: b.end,
            heading: String::new(),
        })
        .collect();
    api::DocumentPlan::new(dir, items, first)
}

#[tauri::command]
pub async fn document_outline(app: AppHandle, query_id: u64, file_id: i64) -> Result<Outline> {
    tauri::async_runtime::spawn_blocking(move || {
        let dir = data_dir(&app)?;
        let info = app
            .state::<Desktop>()
            .session()?
            .documents(&dir, query_id, &[file_id])?
            .pop()
            .ok_or(STALE)?;
        let source = info.source.ok_or("没有可检索的文字")?;
        let doc = store::Reader::open(&dir)
            .and_then(|db| db.document(source.text))
            .map_err(|_| STALE)?;
        let (_, sections) = layout(&doc);
        let chars = sections.iter().map(|s| s.chars).sum();
        if chars == 0 {
            return Err("没有可检索的文字");
        }
        Ok(Outline {
            name: info.name,
            chars,
            sections,
        })
    })
    .await
    .map_err(|_| STALE)?
}

#[tauri::command]
pub async fn summarize_file(
    app: AppHandle,
    req: Request,
    on_progress: Channel<api::Progress>,
) -> Result<Response> {
    run(app, req, on_progress, 1).await
}

#[tauri::command]
pub async fn compare_files(
    app: AppHandle,
    req: Request,
    on_progress: Channel<api::Progress>,
) -> Result<Response> {
    run(app, req, on_progress, 2).await
}

async fn run(
    app: AppHandle,
    req: Request,
    on_progress: Channel<api::Progress>,
    count: usize,
) -> Result<Response> {
    tauri::async_runtime::spawn_blocking(move || {
        let dir = data_dir(&app)?;
        let desktop = app.state::<Desktop>();
        let session = desktop.session()?;
        let tasks = app.state::<Tasks>();
        let active = app.state::<Active>();
        let valid = || {
            tasks.valid(req.id)
                && active.0.load(Ordering::Acquire) < req.id
                && desktop.session().is_ok_and(|s| Arc::ptr_eq(&session, &s))
        };
        if !valid()
            || req.generation != session.status.generation
            || req.files.len() != count
            || req.question.chars().count() > 2000
        {
            return Err(STALE);
        }
        let ids = req.files.iter().map(|s| s.file_id).collect::<Vec<_>>();
        let info = session.documents(&dir, req.query_id, &ids)?;
        let plan = select(&dir, &info[0], &req.files[0])?;
        let mut scope = plan.items.clone();
        let prompts = app.state::<Confirmations>();
        let verify = crate::background::get_settings(app.state()).answers.verify;
        let emit = |p| on_progress.send(p).map_err(|_| STALE);
        let answer = if count == 2 {
            let second = select(&dir, &info[1], &req.files[1])?;
            scope.extend_from_slice(&second.items);
            plan.compare(second, &dir, &prompts, verify, valid, emit)?
        } else {
            plan.summarize(&dir, &prompts, verify, valid, emit)?
        };
        if !valid() {
            return Err(STALE);
        }
        let mut slot = active.1.lock().unwrap();
        if !tasks.valid(req.id) {
            return Err(STALE);
        }
        *slot = Some(Conversation {
            id: req.id,
            generation: req.generation,
            project: session.status.project_id,
            query: Some(req.query_id),
            filter: Default::default(),
            scope,
            turns: vec![(req.question.clone(), answer.clone())],
        });
        Ok(Response {
            conversation: req.id,
            turn: 1,
            question: req.question,
            standalone: None,
            answer,
            semantic: false,
            warning: None,
            blocked_files: 0,
        })
    })
    .await
    .map_err(|_| STALE)?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn page_ranges_and_chunk_overlap_preserve_source_boundaries() {
        let mut b = text::TextBuilder::default();
        for page in 0..3 {
            b.push(
                Loc::Pdf {
                    page,
                    char_start: 0,
                },
                &"甲".repeat(1200),
            );
            b.boundary();
        }
        let doc = b.finish();
        let (chunks, sections) = layout(&doc);
        assert_eq!(sections.len(), 3);
        assert_eq!(sections[1].label, "第 2 页");
        assert_eq!(sections.iter().map(|s| s.chars).sum::<usize>(), 3600);
        assert!(chunks.windows(2).all(|p| p[0].end <= p[1].start));
    }
}
