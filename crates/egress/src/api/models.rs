// SPDX-License-Identifier: AGPL-3.0-only
//! 设置页按需读取密钥状态与模型列表。获取列表不保存草稿，也不提交任何问句或文件。
use super::*;
use crate::Mode;

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum KeySlot {
    Chat,
    Embedding,
    Image,
    Embedded,
    Pdf,
}

pub fn credential_saved(slot: KeySlot, policy: Policy) -> Result<bool> {
    match key_account(slot, &policy)? {
        Some(account) => service::contains(&account),
        None => Ok(false),
    }
}

// 与写入和实际请求共用服务、用途、完整地址的计算规则。这里不读取密钥内容。
pub(crate) fn key_account(slot: KeySlot, policy: &Policy) -> Result<Option<String>> {
    let (kind, endpoint) = match slot {
        KeySlot::Chat => (Kind::Chat, &policy.chat.endpoint),
        KeySlot::Embedding => (Kind::Embedding, &policy.embedding.endpoint),
        KeySlot::Pdf | KeySlot::Image | KeySlot::Embedded => {
            return policy
                .service(slot)
                .filter(|s| !s.endpoint.trim().is_empty())
                .map(|s| s.account())
                .transpose();
        }
    };
    if endpoint.trim().is_empty() {
        return Ok(None);
    }
    Ok(Some(account(kind, &api_url(endpoint, kind)?)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelRequest {
    kind: Kind,
    endpoint: String,
    global: Mode,
    key: Option<String>,
}

pub fn list_models(dir: &Path, request: ModelRequest) -> Result<Vec<String>> {
    list_with(dir, request, &Network)
}

fn list_with(dir: &Path, request: ModelRequest, transport: &dyn Transport) -> Result<Vec<String>> {
    let ModelRequest {
        kind,
        endpoint,
        global,
        key,
    } = request;
    let snapshot = db::load(dir).map_err(|_| crate::READ)?;
    let mut policy = settings(&snapshot)?.policy;
    let url = if let Some(slot) = kind.vision_slot() {
        let url = parse(endpoint.trim())?;
        if slot == KeySlot::Embedded {
            policy.embedded = Some(crate::ImageSettings {
                image: Image::Vision,
                endpoint: url.to_string(),
                model: String::new(),
            });
        } else {
            policy.image = Image::Vision;
            policy.endpoint = url.to_string();
        }
        url
    } else {
        api_url(&endpoint, kind)?
    };
    let path = url.path().trim_end_matches('/');
    let prefix = if kind == Kind::Embedding {
        path.strip_suffix("/embeddings")
    } else {
        path.strip_suffix("/chat/completions")
            .or_else(|| path.strip_suffix("/responses"))
    }
    .ok_or("无法确定模型列表地址，请手动填写模型名")?;
    let mut target = url.clone();
    target.set_path(&format!("{prefix}/models"));
    // 新接口可以先取列表再填写模型名。只认可已保存的可信地址。
    let mode = match decide(&target, global, None, &policy.trusted) {
        Decision::Deny => return Err("已关闭外发，请先选择每次确认或自动发送"),
        Decision::AskUser => "manual",
        Decision::Allow => "auto",
    };
    let key = match key {
        Some(value) if value.trim().is_empty() || value.chars().any(char::is_control) => {
            return Err("模型密钥格式不正确");
        }
        Some(value) => value,
        None => transport.key(kind, &url, &policy)?,
    };
    let client = send::client(&target)?;
    let mut request = client
        .get(target.clone())
        .timeout(std::time::Duration::from_secs(15));
    if !key.is_empty() {
        request = request.bearer_auth(key.trim());
    }
    let request = request.build().map_err(|_| FAILED)?;
    let log = db::begin(
        dir,
        &snapshot,
        kind.purpose().code(),
        &target.origin().ascii_serialization(),
        mode,
        &[db::FileCount {
            kind: None,
            turn: None,
            path: "获取模型列表".into(),
            chars: 0,
            pages: 0,
        }],
    )
    .map_err(|_| "设置已更改或无法记录外发")?;
    let (status, reader) = transport.execute(client, request)?;
    response_status(status)?;
    let models = model_ids(reader, key.trim())?;
    db::success(dir, log).map_err(|_| "无法更新外发记录")?;
    Ok(models)
}

fn model_ids(reader: impl Read, key: &str) -> Result<Vec<String>> {
    const MAX_LIST: u64 = 4 * 1024 * 1024;
    const INVALID_LIST: &str = "模型列表无效，请手动填写模型名称";
    #[derive(Deserialize)]
    struct Models {
        data: Vec<Model>,
    }
    #[derive(Deserialize)]
    struct Model {
        id: String,
    }
    let mut bytes = Vec::new();
    reader
        .take(MAX_LIST + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| FAILED)?;
    if bytes.len() as u64 > MAX_LIST {
        return Err(INVALID_LIST);
    }
    let models: Models = serde_json::from_slice(&bytes).map_err(|_| INVALID_LIST)?;
    let mut ids = Vec::new();
    for model in models.data {
        let id = model.id.trim();
        if !id.is_empty()
            && id.len() <= 256
            && !model.id.chars().any(char::is_control)
            && id != key
            && (key.len() < 8 || !id.contains(key))
        {
            ids.push(id.to_owned());
        }
    }
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        return Err("接口没有返回可用模型，请手动填写模型名称");
    }
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, io::Cursor};

    #[test]
    fn status_uses_the_same_accounts_as_saved_keys_without_needing_model_names() {
        let mut policy = Policy::default();
        for slot in [
            KeySlot::Chat,
            KeySlot::Embedding,
            KeySlot::Image,
            KeySlot::Embedded,
            KeySlot::Pdf,
        ] {
            assert!(key_account(slot, &policy).unwrap().is_none());
        }
        policy.chat.endpoint = "https://EXAMPLE.test/v1/".into();
        policy.embedding.endpoint = policy.chat.endpoint.clone();
        let chat = key_account(KeySlot::Chat, &policy).unwrap().unwrap();
        let embedding = key_account(KeySlot::Embedding, &policy).unwrap().unwrap();
        assert_eq!(
            chat,
            account(
                Kind::Chat,
                &parse("https://example.test/v1/chat/completions").unwrap()
            )
        );
        assert_eq!(
            embedding,
            account(
                Kind::Embedding,
                &parse("https://example.test/v1/embeddings").unwrap()
            )
        );
        policy.chat.endpoint = "https://example.test/v1/responses".into();
        policy.endpoint = policy.chat.endpoint.clone();
        policy.image = Image::Vision;
        policy.pdf = crate::Pdf::Mineru;
        let other = key_account(KeySlot::Chat, &policy).unwrap().unwrap();
        assert_ne!(other, chat);
        let vision = key_account(KeySlot::Image, &policy).unwrap().unwrap();
        assert_eq!(
            vision,
            policy.service(KeySlot::Image).unwrap().account().unwrap()
        );
        assert_ne!(vision, other);
        let pdf = key_account(KeySlot::Pdf, &policy).unwrap().unwrap();
        assert_eq!(
            pdf,
            policy.service(KeySlot::Pdf).unwrap().account().unwrap()
        );
        policy.image = Image::Baidu;
        policy.pdf = crate::Pdf::Uniparser;
        assert_ne!(Some(vision), key_account(KeySlot::Image, &policy).unwrap());
        assert_ne!(Some(pdf), key_account(KeySlot::Pdf, &policy).unwrap());
    }

    struct Mock {
        calls: Cell<usize>,
        status: u16,
        token: String,
        saved: bool,
        expected: &'static str,
    }

    impl Transport for Mock {
        fn key(&self, kind: Kind, url: &Url, policy: &Policy) -> Result<String> {
            assert!(self.saved);
            assert_eq!(url.path(), self.expected);
            if let Some(slot) = kind.vision_slot() {
                let service = policy.service(slot).unwrap();
                assert_eq!(service.endpoint, url.as_str());
                assert!(service.image == Image::Vision);
            }
            Ok(self.token.clone())
        }
        fn execute(&self, _: Client, request: Request) -> Result<(u16, Box<dyn Read>)> {
            self.calls.set(self.calls.get() + 1);
            assert_eq!(request.method(), "GET");
            assert_eq!(
                request.url().as_str(),
                "https://service.example.test/relay/v1/models"
            );
            assert!(request.body().is_none());
            assert!(request.headers()["authorization"] == format!("Bearer {}", self.token));
            let response = json!({"data":[{"id":"text-b"},{"id":"text-a"},{"id":"text-a"},{"id":" "},{"id":self.token}]});
            Ok((self.status, Box::new(Cursor::new(response.to_string()))))
        }
    }

    #[test]
    fn models_use_the_requested_service_and_do_not_save_the_draft() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();
        store::create(p, []).unwrap();
        let token = uuid::Uuid::new_v4().to_string();
        for (kind, path, saved, expected) in [
            (Kind::Chat, "", false, "/relay/v1/chat/completions"),
            (
                Kind::Chat,
                "/chat/completions",
                true,
                "/relay/v1/chat/completions",
            ),
            (Kind::Chat, "/responses", true, "/relay/v1/responses"),
            (Kind::Embedding, "/", true, "/relay/v1/embeddings"),
            (Kind::Vision, "/responses", true, "/relay/v1/responses"),
            (Kind::Embedded, "/responses", true, "/relay/v1/responses"),
        ] {
            let req = ModelRequest {
                kind,
                endpoint: format!("https://service.example.test/relay/v1{path}"),
                global: Mode::Manual,
                key: (!saved).then(|| token.clone()),
            };
            let fake = Mock {
                calls: Cell::new(0),
                status: 200,
                token: token.clone(),
                saved,
                expected,
            };
            assert_eq!(list_with(p, req, &fake).unwrap(), ["text-a", "text-b"]);
            assert_eq!(fake.calls.get(), 1);
        }
        let logs = db::list(p, None).unwrap();
        assert_eq!(logs.len(), 6);
        assert!(
            logs.iter()
                .all(|row| row.ok && row.chars == 0 && row.mode == "manual")
        );
        assert!(!serde_json::to_string(&logs).unwrap().contains(&token));
        assert!(db::load(p).unwrap().config.is_none());
    }

    #[test]
    fn model_lookup_rejects_off_invalid_and_redirected_requests() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();
        store::create(p, []).unwrap();
        let token = uuid::Uuid::new_v4().to_string();
        let fake = Mock {
            calls: Cell::new(0),
            status: 302,
            token: token.clone(),
            saved: false,
            expected: "",
        };
        let get = |global, endpoint: &str| {
            list_with(
                p,
                ModelRequest {
                    kind: Kind::Chat,
                    endpoint: endpoint.into(),
                    global,
                    key: Some(token.clone()),
                },
                &fake,
            )
        };
        let base = "https://service.example.test/relay/v1";
        assert!(get(Mode::Off, base).is_err());
        for suffix in ["?query=secret", "#fragment", "/embeddings"] {
            assert!(get(Mode::Manual, &format!("{base}{suffix}")).is_err());
        }
        assert_eq!(fake.calls.get(), 0);
        assert!(get(Mode::Manual, base).unwrap_err().contains("重定向"));
        assert_eq!(fake.calls.get(), 1);
        assert!(!db::list(p, None).unwrap()[0].ok);
        for payload in [
            "invalid",
            "{}",
            "null",
            r#"{"data":[]}"#,
            r#"{"data":[{"id":"\n"}]}"#,
        ] {
            assert!(model_ids(payload.as_bytes(), "").is_err());
        }
    }
}
