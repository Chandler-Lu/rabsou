// SPDX-License-Identifier: AGPL-3.0-only
pub(crate) mod summary;
use crate::{Desktop, data_dir};
use egress::{Confirmations, Result, api};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use tauri::{AppHandle, Manager, ipc::Channel};

#[derive(Default)]
pub struct Active(AtomicU64, std::sync::Mutex<Option<Conversation>>);

#[derive(Clone)]
struct Conversation {
    id: u64,
    generation: u64,
    project: Option<i64>,
    query: Option<u64>,
    filter: indexer::FileFilter,
    turns: Vec<(String, api::Answer)>,
    scope: Vec<api::Evidence>,
}

#[tauri::command]
pub fn close_conversation(state: tauri::State<'_, Active>, conversation: u64) {
    let mut slot = state.1.lock().unwrap();
    if slot.as_ref().is_some_and(|c| c.id == conversation) {
        *slot = None;
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Question {
    id: u64,
    conversation: Option<u64>,
    #[serde(default)]
    regenerate: bool,
    generation: u64,
    query_id: Option<u64>,
    question: String,
    text: String,
    name_only: bool,
    filter: indexer::FileFilter,
}

#[derive(Serialize)]
pub struct Response {
    conversation: u64,
    turn: usize,
    question: String,
    standalone: Option<String>,
    #[serde(flatten)]
    answer: api::Answer,
    semantic: bool,
    warning: Option<&'static str>,
    #[serde(rename = "blockedFiles")]
    blocked_files: usize,
}

#[derive(Serialize)]
#[serde(tag = "event", content = "data", rename_all = "lowercase")]
pub enum Event {
    Rewriting,
    Embedding,
    Answering,
    Verifying,
    Delta(String),
}

#[tauri::command]
pub fn stop_answer(state: tauri::State<'_, Active>, id: u64) {
    state.0.fetch_max(id, Ordering::AcqRel);
}

#[tauri::command]
pub async fn ask(app: AppHandle, req: Question, on_event: Channel<Event>) -> Result<Response> {
    tauri::async_runtime::spawn_blocking(move || {
        let dir = data_dir(&app)?;
        let desktop = app.state::<Desktop>();
        let active = app.state::<Active>();
        let session = desktop.session()?;
        if session.status.generation != req.generation
            || req.question.trim().is_empty()
            || req.question.chars().count() > 2000
            || req.text.len() > 16384
            || req.id == 0
            || active.0.load(Ordering::Acquire) >= req.id
        {
            return Err("问题或检索范围已变化，请重新提问");
        }
        let mut dialog = if let Some(id) = req.conversation {
            let slot = active.1.lock().unwrap();
            let mut current = slot
                .as_ref()
                .filter(|c| {
                    c.id == id
                        && c.generation == req.generation
                        && c.project == session.status.project_id
                })
                .ok_or("请开始新的问答")?
                .clone();
            if req.regenerate && current.turns.pop().is_none_or(|(q, _)| q != req.question) {
                return Err("请开始新的问答");
            }
            current
        } else {
            Conversation {
                id: req.id,
                generation: req.generation,
                project: session.status.project_id,
                query: req.query_id,
                filter: req.filter.clone(),
                turns: vec![],
                scope: vec![],
            }
        };
        let valid = || {
            active.0.load(Ordering::Acquire) < req.id
                && desktop
                    .session()
                    .is_ok_and(|s| std::sync::Arc::ptr_eq(&s, &session))
                && req.conversation.is_none_or(|id| {
                    active
                        .1
                        .lock()
                        .unwrap()
                        .as_ref()
                        .is_some_and(|c| c.id == id)
                })
        };
        let emit = |event| on_event.send(event).map_err(|_| "问答已关闭");
        let cfg = egress::load(&dir)?;
        let prompts = app.state::<Confirmations>();
        let verify = crate::background::get_settings(app.state()).answers.verify;
        let follow = if dialog.turns.is_empty() {
            None
        } else {
            emit(Event::Rewriting)?;
            Some(api::Followup::prepare(
                &dir,
                &prompts,
                &dialog.turns,
                &req.question,
                verify,
                valid,
            )?)
        };
        let standalone = follow.as_ref().map(|f| f.standalone.clone());
        let (result, blocked_files) = if let Some(id) = dialog.query
            && follow.is_none()
        {
            session.summarize(&dir, id, &cfg, valid)?
        } else {
            (
                session.retrieve_within(
                    &dir,
                    rabsou::RetrievalQuery {
                        text: standalone.as_deref().unwrap_or(&req.text),
                        name_only: follow.is_none() && req.name_only,
                        filter: &dialog.filter,
                    },
                    &cfg,
                    dialog.query,
                    &dialog.scope,
                    |stamp| {
                        if !valid() {
                            return Err("问答已关闭");
                        }
                        emit(Event::Embedding)?;
                        if stamp.starts_with("local:") {
                            app.state::<local_models::EmbeddingCache>()
                                .with(&dir, stamp, |model| {
                                    model.query(standalone.as_deref().unwrap_or(&req.question))
                                })
                        } else if let Some(f) = &follow {
                            f.vector(&dir, &prompts, stamp)
                        } else {
                            api::question_vector(&dir, &prompts, stamp, &req.question)
                        }
                    },
                )?,
                0,
            )
        };
        if !valid() {
            return Err("问答已关闭");
        }
        let mut items = result
            .passages
            .into_iter()
            .map(|p| {
                let rule = cfg
                    .roots
                    .iter()
                    .find(|r| r.id == p.source.root)
                    .ok_or("文件夹已变化")?;
                Ok(api::Evidence {
                    source: p.source,
                    identity: rule.identity.clone(),
                    start: p.start,
                    end: p.end,
                    heading: p.heading,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        if !dialog.scope.is_empty() {
            items = items
                .into_iter()
                .filter_map(|p| {
                    dialog
                        .scope
                        .iter()
                        .find(|e| e.source.file == p.source.file && e.end == p.end)
                        .cloned()
                })
                .collect();
        }
        emit(Event::Answering)?;
        let task = if let Some(f) = &follow {
            api::AnswerTask::Follow(f)
        } else if dialog.query.is_some() {
            api::AnswerTask::Summary(&req.question)
        } else {
            api::AnswerTask::Question(&req.question)
        };
        let reviewing = || emit(Event::Verifying);
        let answer = api::answer(
            &dir,
            &prompts,
            task,
            &items,
            valid,
            |delta| emit(Event::Delta(delta.to_owned())),
            if verify { Some(&reviewing) } else { None },
        )?;
        if !valid() {
            return Err("问答已关闭");
        }
        let conversation = dialog.id;
        let turn = dialog.turns.len() + 1;
        dialog.turns.push((req.question.clone(), answer.clone()));
        let mut slot = active.1.lock().unwrap();
        if active.0.load(Ordering::Acquire) >= req.id
            || req
                .conversation
                .is_some_and(|id| slot.as_ref().is_none_or(|d| d.id != id))
        {
            return Err("问答已关闭");
        }
        *slot = Some(dialog);
        Ok(Response {
            conversation,
            turn,
            standalone,
            question: req.question,
            answer,
            blocked_files,
            semantic: result.semantic,
            warning: result.warning,
        })
    })
    .await
    .map_err(|_| "无法完成问答")?
}
