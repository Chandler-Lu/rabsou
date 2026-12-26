// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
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

// 召回块有交叠，首轮总结的原文块已去重。按实际交集找回命中两侧，保留原编号。
pub(super) fn scoped_passages(
    scope: &[api::Evidence],
    sources: &[api::Reference],
    hits: &[api::Evidence],
    question: &str,
) -> Result<Vec<api::Evidence>> {
    if sources.len() != scope.len()
        || scope.iter().zip(sources).any(|(block, source)| {
            source.file_id != block.source.file || source.offset != block.start
        })
    {
        return Err(STALE);
    }
    let query = search::parse(question, search::Flags::default()).map_err(|_| "检索条件无效")?;
    let mut selected = vec![];
    let mut used = std::collections::BTreeSet::new();
    for hit in hits {
        let mut overlap = vec![];
        for (i, block) in scope.iter().enumerate() {
            if hit.source.file == block.source.file
                && hit.source.text == block.source.text
                && hit.start < block.end
                && block.start < hit.end
            {
                overlap.push(i);
            }
        }
        // 正文已覆盖关键词时，让主块排在只贡献交叠上下文的前一块之前。
        if let [prefix, main] = overlap.as_slice()
            && query.passage_matches(&sources[*main].body).0 > 0
            && query.passage_matches(&sources[*prefix].body).0 == 0
        {
            overlap.swap(0, 1);
        }
        for i in overlap {
            if used.insert(i) {
                selected.push(scope[i].clone());
            }
        }
    }
    // 整份文件的前 50 个命中可能都在选区外。只在首轮已发送的选区内补查关键词。
    if selected.len() < 8 && !query.has_exclusions() {
        let mut ranked = vec![];
        for (i, source) in sources.iter().enumerate() {
            if !used.contains(&i) {
                let score = query.passage_matches(&source.body);
                if score.0 > 0 {
                    ranked.push((std::cmp::Reverse(score), i));
                }
            }
        }
        ranked.sort_unstable();
        selected.extend(ranked.into_iter().map(|(_, i)| scope[i].clone()));
    }
    Ok(selected)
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
        let active = app.state::<Active>();
        let valid = || {
            active.0.load(Ordering::Acquire) < req.id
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
        if active.0.load(Ordering::Acquire) >= req.id {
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
            warning: answer
                .local_excerpts
                .then_some("部分分段未能生成可核对的要点，已在末尾附上原文摘录"),
            answer,
            semantic: false,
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
    fn followup_preserves_overlap_and_searches_only_the_selected_blocks() {
        let block = |start, end| api::Evidence {
            source: store::vectors::Source {
                root: 1,
                file: 2,
                text: 3,
                seq: 4,
            },
            identity: "测试".into(),
            start,
            end,
            heading: String::new(),
        };
        let scope = [block(100, 200), block(200, 300), block(300, 400)];
        let sources =
            [(100, "试验总"), (200, "预算"), (300, "计划验收时间")].map(|(offset, body)| {
                api::Reference {
                    file_id: 2,
                    offset,
                    body: body.into(),
                    ..Default::default()
                }
            });
        let hits = [
            block(50, 100),
            block(180, 300),
            block(180, 300),
            block(400, 500),
        ];
        let found = scoped_passages(&scope, &sources, &hits, "总预算").unwrap();
        assert_eq!(
            found.iter().map(|p| p.start).collect::<Vec<_>>(),
            [100, 200]
        );
        let found = scoped_passages(&scope, &sources, &[], "计划 验收时间").unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].start, 300);
        assert!(
            scoped_passages(&scope, &sources, &[], "计划 -预算")
                .unwrap()
                .is_empty()
        );
    }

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
