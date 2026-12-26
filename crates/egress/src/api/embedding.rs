// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use store::vectors::Batch;

pub(crate) fn fingerprint(policy: &Policy) -> Option<String> {
    let spec = &policy.embedding;
    if spec.endpoint.is_empty() {
        return None;
    }
    Some(
        blake3::hash(format!("v1\0{}\0{}", spec.endpoint, spec.model).as_bytes())
            .to_hex()
            .to_string(),
    )
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum VectorAction {
    Enable,
    Pause,
    Resume,
    Disable,
}

const CHANGED: &str = "文件夹或模型已变更，请重新确认";
const BLOCKED: &str = "这个文件夹已禁止外发";

pub fn set_embedding(
    dir: &Path,
    identity: &str,
    model: &str,
    action: VectorAction,
) -> Result<crate::Settings> {
    let snapshot = db::load(dir).map_err(|_| crate::READ)?;
    let config = crate::with_embedding(dir, &snapshot)?;
    let root = config
        .roots
        .iter()
        .find(|r| r.identity == identity)
        .ok_or(CHANGED)?;
    let current = snapshot.grants.get(identity);
    let next = match action {
        VectorAction::Disable => {
            if current.is_none_or(|g| g.model != model) {
                return Err(CHANGED);
            }
            None
        }
        VectorAction::Pause => {
            let mut grant = current.cloned().ok_or(CHANGED)?;
            if grant.model != model {
                return Err(CHANGED);
            }
            grant.paused = true;
            Some(grant)
        }
        VectorAction::Enable | VectorAction::Resume => {
            if config.embedding_id.as_deref() != Some(model)
                || (action == VectorAction::Resume && current.is_none_or(|g| g.model != model))
            {
                return Err(CHANGED);
            }
            if let Some(local) = &config.local_embedding {
                if !local.ready {
                    return Err(CHANGED);
                }
            } else {
                let policy = &config.policy;
                let url = parse(&policy.embedding.endpoint)?;
                if root.mode == Some(crate::Mode::Off)
                    || decide(&url, policy.global, root.mode, &policy.trusted) == Decision::Deny
                {
                    return Err(BLOCKED);
                }
            }
            Some(db::Grant {
                model: model.into(),
                paused: false,
            })
        }
    };
    db::set_grant(dir, &snapshot, identity, next).map_err(|_| CHANGED)?;
    crate::load(dir)
}

pub fn embed(dir: &Path, prompts: &Confirmations, job: &Batch) -> Result<Vec<Vec<f32>>> {
    embed_with(dir, prompts, job, &Network)
}

fn embed_with(
    dir: &Path,
    prompts: &Confirmations,
    job: &Batch,
    transport: &dyn Transport,
) -> Result<Vec<Vec<f32>>> {
    let snapshot = db::load(dir).map_err(|_| crate::READ)?;
    if job.model.starts_with("local:") || local_models::selected_embedding(dir)?.is_some() {
        return Err(CHANGED);
    }
    let source = job.source;
    let config = settings(&snapshot)?;
    let policy = &config.policy;
    let grant = snapshot.grants.get(&job.identity).ok_or(CHANGED)?;
    if grant.model != job.model || grant.paused || config.embedding_id.as_ref() != Some(&job.model)
    {
        return Err(CHANGED);
    }
    let rule = config
        .roots
        .iter()
        .find(|r| r.identity == job.identity && r.id == source.root)
        .ok_or(CHANGED)?;
    let (url, model) = super::config(policy, Kind::Embedding)?;
    let decision = decide(&url, policy.global, rule.mode, &policy.trusted);
    if decision == Decision::Deny || rule.mode == Some(crate::Mode::Off) {
        return Err(BLOCKED);
    }
    let manual = decision == Decision::AskUser;
    let current = || {
        source
            .name(&store::Reader::open(dir).map_err(|_| CHANGED)?)
            .map_err(|_| CHANGED)
    };
    let name = current()?;
    let count = job.texts.len();
    if count == 0 || count > 16 || job.texts.iter().any(|s| s.is_empty() || s.len() > 4096) {
        return Err(BAD);
    }
    if manual
        && !prompts.ask(Notice {
            batch_files: 0,
            verify: false,
            request_id: 0,
            endpoint: url.to_string(),
            purpose: Purpose::Embedding,
            probe: false,
            closed: false,
            files: vec![Preview {
                name: name.clone(),
                pages: vec![],
                text: Some(job.texts.join("\n\n")),
            }],
        })
    {
        return Err("未同意本次向量化，已停止");
    }
    let body = json!({"model":model,"input":job.texts,"encoding_format":"float"});
    let client = send::client(&url)?;
    let key = transport.key(Kind::Embedding, &url, policy)?;
    let mut request = client
        .post(url.clone())
        .header("Content-Type", "application/json")
        .body(body.to_string());
    if !key.is_empty() {
        request = request.bearer_auth(key);
    }
    let request = request.build().map_err(|_| FAILED)?;
    if current()? != name || local_models::selected_embedding(dir)?.is_some() {
        return Err(CHANGED);
    }
    let log = db::begin(
        dir,
        &snapshot,
        "embedding",
        &url.origin().ascii_serialization(),
        if manual { "manual" } else { "auto" },
        &[db::FileCount {
            kind: None,
            turn: None,
            path: format!("#{}/#{}", source.root, source.file),
            chars: job.texts.iter().map(|s| s.chars().count() as i64).sum(),
            pages: 0,
        }],
    )
    .map_err(|_| CHANGED)?;
    let (status, reader) = transport.execute(client, request)?;
    response_status(status)?;
    let result = vectors(reader, count)?;
    db::success(dir, log).map_err(|_| "无法更新外发记录")?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Mode, load, save};
    use std::{io::Cursor, sync::Arc};
    use store::{Input, Writer, catalog};

    struct Fake;
    impl Transport for Fake {
        fn key(&self, _: Kind, _: &Url, _: &Policy) -> Result<String> {
            Ok(String::new())
        }
        fn execute(&self, _: Client, request: Request) -> Result<(u16, Box<dyn Read>)> {
            let body: Value =
                serde_json::from_slice(request.body().unwrap().as_bytes().unwrap()).unwrap();
            assert_eq!(
                body,
                json!({"model":"合成模型","input":["测试内容"],"encoding_format":"float"})
            );
            Ok((
                200,
                Box::new(Cursor::new(br#"{"data":[{"index":0,"embedding":[1,2]}]}"#)),
            ))
        }
    }

    #[test]
    fn consent_bound_to_folder_endpoint_and_document_version() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path();
        let mut writer = Writer::create(dir).unwrap();
        let root = catalog::register(dir, "合成卷", "/", "资料", 1).unwrap();
        writer
            .transaction(|batch| {
                let id = batch.put(Input::plain("测试内容"))?;
                batch.save_file(
                    &catalog::FileMeta {
                        root,
                        relative: "示例".into(),
                        size: 12,
                        mtime: 1,
                        ctime: 1,
                    },
                    "示例",
                    Ok((id, false)),
                    0,
                )
            })
            .unwrap();
        let source = store::Reader::open(dir).unwrap().sources(root).unwrap()[0];
        let mut cfg = load(dir).unwrap();
        cfg.policy.global = Mode::Manual;
        cfg.policy.embedding = Spec {
            endpoint: "https://embed.example.test/v1".into(),
            model: "合成模型".into(),
        };
        cfg.roots[0].mode = Some(Mode::Off);
        let mut cfg = save(dir, cfg).unwrap();
        let identity = cfg.roots[0].identity.clone();
        let model = cfg.embedding_id.clone().unwrap();
        let set = |a| set_embedding(dir, &identity, &model, a);
        let batch = Batch {
            identity: identity.clone(),
            model: model.clone(),
            source,
            texts: vec!["测试内容".into()],
        };
        let prompts = Arc::new(Confirmations::default());
        let run = || embed_with(dir, &prompts, &batch, &Fake);
        assert!(set(VectorAction::Enable).is_err());
        cfg.roots[0].mode = None;
        save(dir, cfg).unwrap();
        assert!(run().is_err());
        set(VectorAction::Enable).unwrap();
        assert!(run().is_err());
        let weak = Arc::downgrade(&prompts);
        prompts.subscribe(move |n| {
            if n.closed {
                return true;
            }
            assert_eq!(n.files[0].text.as_deref(), Some("测试内容"));
            weak.upgrade().unwrap().answer(n.request_id, true)
        });
        assert_eq!(run().unwrap(), vec![vec![1., 2.]]);
        set(VectorAction::Pause).unwrap();
        assert!(run().is_err());
        let mut cfg = set(VectorAction::Resume).unwrap();
        cfg.policy.embedding.endpoint = "https://other.example.test/v1".into();
        save(dir, cfg).unwrap();
        assert!(run().is_err());
        assert!(set(VectorAction::Resume).is_err());
        let mut cfg = load(dir).unwrap();
        cfg.policy.embedding.endpoint = "https://embed.example.test/v1".into();
        save(dir, cfg).unwrap();
        writer.transaction(|b| b.unlink_file(source.file)).unwrap();
        assert!(run().is_err());
        set(VectorAction::Disable).unwrap();
        assert_eq!(db::list(dir, None).unwrap().len(), 1);
    }
}
