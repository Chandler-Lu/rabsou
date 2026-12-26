// SPDX-License-Identifier: AGPL-3.0-only
//! 以文件清单和外发配置快照限定一次任务的许可，逐个请求校验并记录。
use super::*;
use std::{collections::BTreeMap, path::PathBuf};
use store::{Reader, vectors::Source};
const STALE: &str = "资料或设置已更新，请重新提问";

pub struct Batch {
    dir: PathBuf,
    pub(super) snapshot: db::Snapshot,
    files: BTreeMap<i64, (Source, String)>,
    manual: bool,
    vector: bool,
}

impl Batch {
    pub fn prepare(
        dir: &Path,
        prompts: &Confirmations,
        items: &[(Source, usize)],
        vector: Option<&str>,
        verify: bool,
    ) -> Result<Self> {
        Self::prepare_with(dir, prompts, items, vector, verify, None)
    }

    pub(super) fn prepare_with(
        dir: &Path,
        prompts: &Confirmations,
        items: &[(Source, usize)],
        vector: Option<&str>,
        verify: bool,
        requests: Option<usize>,
    ) -> Result<Self> {
        let snapshot = db::load(dir).map_err(|_| STALE)?;
        let cfg = crate::with_embedding(dir, &snapshot)?;
        let policy = &cfg.policy;
        let (url, _) = config(policy, Kind::Chat)?;
        let reader = Reader::open(dir).map_err(|_| STALE)?;
        let mut files = BTreeMap::new();
        let mut previews = vec![];
        let mut manual = false;
        for &(source, chars) in items {
            let folder = cfg
                .roots
                .iter()
                .find(|r| r.id == source.root)
                .ok_or(STALE)?;
            let decision = decide(&url, policy.global, folder.mode, &policy.trusted);
            if folder.mode == Some(crate::Mode::Off) || decision == Decision::Deny {
                if requests.is_some() {
                    return Err("文件夹已关闭外发");
                }
                continue;
            }
            manual |= decision == Decision::AskUser;
            let name = source.name(&reader).map_err(|_| STALE)?;
            previews.push(Preview {
                name: name.clone(),
                pages: vec![],
                text: Some(format!("约 {chars} 字")),
            });
            files.insert(source.file, (source, name));
        }
        drop(reader);
        if let Some(n) = requests {
            previews.push(Preview {
                name: "预计请求次数".into(),
                pages: vec![],
                text: Some((n + usize::from(verify)).to_string()),
            });
        }
        let mut endpoint = url.to_string();
        let mut send_vector = false;
        if !files.is_empty()
            && let Some(query) = vector
            && cfg.local_embedding.is_none()
            && let Ok((embed, _)) = config(policy, Kind::Embedding)
        {
            let decision = decide(&embed, policy.global, None, &policy.trusted);
            if decision != Decision::Deny {
                send_vector = true;
                manual |= decision == Decision::AskUser;
                endpoint.push_str(" · ");
                endpoint.push_str(embed.as_str());
                previews.push(Preview {
                    name: "语义检索问题".into(),
                    pages: vec![],
                    text: Some(query.into()),
                });
            }
        }
        if manual
            && !prompts.ask(Notice {
                batch_files: files.len(),
                endpoint,
                purpose: Purpose::Chat,
                files: previews,
                verify,
                probe: false,
                closed: false,
                request_id: 0,
            })
        {
            return Err("未同意发送资料");
        }
        Ok(Self {
            dir: dir.to_owned(),
            snapshot,
            manual,
            files,
            vector: send_vector,
        })
    }

    pub fn allows(&self, file: i64) -> bool {
        self.files.contains_key(&file)
    }

    pub fn vector(&self, prompts: &Confirmations, model: &str, query: &str) -> Result<Vec<f32>> {
        if !self.vector {
            return Err(STALE);
        }
        call_scoped(
            &self.dir,
            prompts,
            Task::Vector(model, query),
            &Network,
            Some((&self.snapshot, None)),
        )?
        .vector
        .ok_or(BAD)
    }

    pub fn chat(
        &self,
        task: &str,
        counts: &[(i64, usize)],
        system: &str,
        content: &str,
        valid: impl Fn() -> bool,
    ) -> Result<String> {
        self.chat_with(task, counts, system, content, valid, &Network)
    }

    fn chat_with(
        &self,
        task: &str,
        counts: &[(i64, usize)],
        system: &str,
        content: &str,
        valid: impl Fn() -> bool,
        transport: &dyn Transport,
    ) -> Result<String> {
        if counts.is_empty() || !valid() {
            return Err(STALE);
        }
        let check = || {
            let db = Reader::open(&self.dir).map_err(|_| STALE)?;
            counts
                .iter()
                .map(|&(id, chars)| {
                    let (s, name) = self.files.get(&id).ok_or("文件夹已关闭外发")?;
                    if s.name(&db).map_err(|_| STALE)? != *name {
                        return Err(STALE);
                    }
                    Ok(db::FileCount {
                        path: format!("#{}/#{}", s.root, id),
                        chars: chars as i64,
                        pages: 0,
                        kind: None,
                        turn: None,
                    })
                })
                .collect::<Result<Vec<_>>>()
        };
        let policy = settings(&self.snapshot)?.policy;
        let (url, model) = config(&policy, Kind::Chat)?;
        let protocol = Protocol::from_url(&url);
        let client = send::client(&url)?;
        let key = transport.key(Kind::Chat, &url, &policy)?;
        let mut req = client
            .post(url.clone())
            .header("Content-Type", "application/json")
            .body(protocol.summary(model, system, content).to_string());
        if task == "verify" {
            req = req.timeout(std::time::Duration::from_secs(30))
        }
        if !key.is_empty() {
            req = req.bearer_auth(key)
        }
        let request = req.build().map_err(|_| FAILED)?;
        let files = check()?;
        if !valid() {
            return Err(STALE);
        }
        let id = db::begin_task(
            &self.dir,
            &self.snapshot,
            "chat",
            &url.origin().ascii_serialization(),
            if self.manual { "manual" } else { "auto" },
            &files,
            Some(task),
        )
        .map_err(|_| STALE)?;
        let (code, reader) = transport.execute(client, request)?;
        response_status(code)?;
        let mut text = String::new();
        protocol.read(reader, |part| {
            if !valid() || text.len() + part.len() > 256 * 1024 {
                return Err(BAD);
            }
            text.push_str(part);
            Ok(())
        })?;
        db::success(&self.dir, id).map_err(|_| FAILED)?;
        check()?;
        Ok(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Mode, load, save};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use store::{Input, Writer, catalog};

    struct Mock;
    impl Transport for Mock {
        fn key(&self, _: Kind, _: &Url, _: &Policy) -> Result<String> {
            Ok(String::new())
        }
        fn execute(&self, _: Client, _: Request) -> Result<(u16, Box<dyn Read>)> {
            Ok((
                200,
                Box::new(std::io::Cursor::new(
                    r#"{"choices":[{"message":{"content":"OK"},"finish_reason":"stop"}]}"#,
                )),
            ))
        }
    }

    #[test]
    fn a_single_consent_is_bound_to_files_and_policy() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let mut db = Writer::create(dir).unwrap();
        let mut items = vec![];
        for name in ["甲", "乙", "禁止"] {
            let root = catalog::register(dir, "卷", "/", name, 1).unwrap();
            db.transaction(|tx| {
                let id = tx.put(Input::plain(name))?;
                tx.save_file(
                    &catalog::FileMeta {
                        root,
                        relative: name.into(),
                        size: 1,
                        mtime: 1,
                        ctime: 1,
                    },
                    name,
                    Ok((id, false)),
                    0,
                )
            })
            .unwrap();
            items.push((Reader::open(dir).unwrap().sources(root).unwrap()[0], 1));
        }
        let mut cfg = load(dir).unwrap();
        cfg.policy.global = Mode::Manual;
        cfg.policy.chat = Spec {
            endpoint: "https://example.test/v1".into(),
            model: "test".into(),
        };
        cfg.roots[2].mode = Some(Mode::Off);
        save(dir, cfg).unwrap();
        let prompts = Arc::new(Confirmations::default());
        let weak = Arc::downgrade(&prompts);
        let count = Arc::new(AtomicUsize::new(0));
        let n = count.clone();
        prompts.subscribe(move |notice| {
            if notice.closed {
                return true;
            }
            n.fetch_add(1, Ordering::Relaxed);
            assert_eq!(notice.files.len(), 2);
            assert!(!serde_json::to_string(&notice).unwrap().contains("禁止"));
            weak.upgrade().unwrap().answer(notice.request_id, true)
        });
        let batch = Batch::prepare(dir, &prompts, &items, None, false).unwrap();
        let send = |i: usize, active| {
            batch.chat_with(
                "extract",
                &[(items[i].0.file, 1)],
                "test",
                "{}",
                || active,
                &Mock,
            )
        };
        assert!(send(0, true).is_ok() && send(1, true).is_ok());
        assert!(send(2, true).is_err() && send(0, false).is_err());
        let mut cfg = load(dir).unwrap();
        cfg.policy.global = Mode::Off;
        save(dir, cfg).unwrap();
        assert!(send(1, true).is_err());
        assert_eq!(count.load(Ordering::Relaxed), 1);
        let logs = db::list(dir, None).unwrap();
        assert_eq!(logs.len(), 2);
        assert!(
            logs.iter()
                .all(|r| r.task.as_deref() == Some("extract") && r.mode == "manual")
        );
    }
}
