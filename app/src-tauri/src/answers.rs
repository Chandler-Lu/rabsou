// SPDX-License-Identifier: AGPL-3.0-only
use crate::{Desktop, data_dir};
use egress::{Confirmations, Result, api};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use tauri::{AppHandle, Manager, ipc::Channel};

#[derive(Default)]
pub struct Active(AtomicU64);

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Question {
    id: u64,
    generation: u64,
    query_id: Option<u64>,
    question: String,
    text: String,
    name_only: bool,
    filter: indexer::FileFilter,
}

#[derive(Serialize)]
pub struct Response {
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
        let valid = || {
            active.0.load(Ordering::Acquire) < req.id
                && desktop.session().is_ok_and(|s| {
                    std::sync::Arc::ptr_eq(&s, &session)
                        || (req.query_id.is_none()
                            && s.status.project_id == session.status.project_id
                            && session
                                .status
                                .roots
                                .iter()
                                .all(|root| s.status.roots.iter().any(|r| r.id == root.id)))
                })
        };
        let emit = |event| on_event.send(event).map_err(|_| "问答已关闭");
        let cfg = egress::load(&dir)?;
        let prompts = app.state::<Confirmations>();
        let (result, blocked_files) = if let Some(id) = req.query_id {
            session.summarize(&dir, id, &cfg, valid)?
        } else {
            (
                session.retrieve(
                    &dir,
                    rabsou::RetrievalQuery {
                        text: &req.text,
                        name_only: req.name_only,
                        filter: &req.filter,
                    },
                    &cfg,
                    |stamp| {
                        if !valid() {
                            return Err("问答已关闭");
                        }
                        emit(Event::Embedding)?;
                        if stamp.starts_with("local:") {
                            app.state::<local_models::EmbeddingCache>()
                                .with(&dir, stamp, |model| model.query(&req.question))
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
        let items = result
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
        emit(Event::Answering)?;
        let task = if req.query_id.is_some() {
            api::AnswerTask::Summary(&req.question)
        } else {
            api::AnswerTask::Question(&req.question)
        };
        let verify = crate::background::get_settings(app.state()).answers.verify;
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
        Ok(Response {
            answer,
            blocked_files,
            semantic: result.semantic,
            warning: result.warning,
        })
    })
    .await
    .map_err(|_| "无法完成问答")?
}
