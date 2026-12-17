// SPDX-License-Identifier: AGPL-3.0-only
//! 设置页按需读取密钥状态与模型列表。获取列表不保存草稿，也不提交任何问句或文件。
use super::*;
use crate::Mode;

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum KeySlot {
    Chat,
    Embedding,
    Image,
    Pdf,
}

pub fn credential_saved(slot: KeySlot, mut policy: Policy) -> Result<bool> {
    match slot {
        KeySlot::Chat | KeySlot::Embedding => {
            let (kind, endpoint) = match slot {
                KeySlot::Chat => (Kind::Chat, &policy.chat.endpoint),
                _ => (Kind::Embedding, &policy.embedding.endpoint),
            };
            if endpoint.trim().is_empty() {
                return Ok(false);
            }
            let url = api_url(endpoint, kind)?;
            Ok(!Network.key(kind, &url, &policy)?.trim().is_empty())
        }
        KeySlot::Image | KeySlot::Pdf => {
            let whole = matches!(slot, KeySlot::Pdf);
            if !whole && matches!(policy.image, Image::Http | Image::Vision) {
                policy.endpoint = parse(policy.endpoint.trim())?.to_string();
            }
            match service::credential(&policy, whole) {
                Ok(value) => Ok(!value.key.is_empty()
                    && (whole || policy.image != Image::Baidu || !value.secret.is_empty())),
                Err(service::MISSING) => Ok(false),
                Err(e) => Err(e),
            }
        }
    }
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
    let url = if kind == Kind::Vision {
        let url = parse(endpoint.trim())?;
        policy.image = Image::Vision;
        policy.endpoint = url.to_string();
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
    let client = send::client()?;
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
            if kind == Kind::Vision {
                assert_eq!(policy.endpoint, url.as_str());
                assert!(policy.image == Image::Vision);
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
        assert_eq!(logs.len(), 5);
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
