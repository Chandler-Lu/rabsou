// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::{Mode, load, save};
use std::{cell::Cell, io::Cursor, sync::Arc};

const STREAM: &str = ": ping\r\n\r\ndata: {\"choices\":[{\"delta\":{\"role\":\"assistant\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"合成\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"响应\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";

#[test]
fn response_requires_complete_visible_text_and_ordered_valid_embeddings() {
    let mut text = vec![];
    stream(STREAM.as_bytes(), |s| {
        text.push(s.to_owned());
        Ok(())
    })
    .unwrap();
    assert_eq!(text, ["合成", "响应"]);
    for data in [
        "data: [DONE]",
        "data: bad",
        "data: {\"error\":{}}\n\ndata: [DONE]",
        STREAM.trim_end_matches("data: [DONE]\n\n"),
    ] {
        assert!(stream(data.as_bytes(), |_| Ok(())).is_err());
    }
    let reordered = br#"{"data":[{"index":1,"embedding":[1,2]},{"index":0,"embedding":[2,3]}]}"#;
    assert_eq!(vectors(&reordered[..], 2).unwrap(), [[2., 3.], [1., 2.]]);
    for raw in [
        "{}",
        r#"{"data":[{"index":0,"embedding":[0,0]}]}"#,
        r#"{"data":[{"index":1,"embedding":[2,3]}]}"#,
        r#"{"data":[{"index":0,"embedding":[1e80]}]}"#,
    ] {
        assert!(vectors(raw.as_bytes(), 1).is_err());
    }
    for raw in [
        r#"{"data":[{"index":0,"embedding":[1]},{"index":1,"embedding":[2,3]}]}"#,
        r#"{"data":[{"index":0,"embedding":[1]},{"index":0,"embedding":[2]}]}"#,
    ] {
        assert!(vectors(raw.as_bytes(), 2).is_err());
    }
}

#[test]
fn base_and_full_urls_use_one_scoped_account() {
    let mut spec = Spec {
        model: "model".into(),
        endpoint: " https://EXAMPLE.test/a/v1/ ".into(),
    };
    let url = spec.normalize(Kind::Chat).unwrap().unwrap();
    assert_eq!(url.as_str(), "https://example.test/a/v1/chat/completions");
    assert_eq!(spec.normalize(Kind::Chat).unwrap().unwrap(), url);
    assert!(spec.normalize(Kind::Embedding).is_err());
    assert_ne!(account(Kind::Chat, &url), account(Kind::Embedding, &url));
    assert_ne!(
        account(Kind::Chat, &url),
        account(
            Kind::Chat,
            &parse("https://example.test/b/v1/chat/completions").unwrap()
        )
    );
    for endpoint in [
        "",
        "file:///a",
        "https://user@example.test",
        "https://example.test?key=x",
        "https://example.test/#secret",
    ] {
        spec.endpoint = endpoint.into();
        assert!(spec.normalize(Kind::Chat).is_err());
    }
}

struct Mock {
    calls: Cell<usize>,
    status: u16,
    token: String,
}
impl Default for Mock {
    fn default() -> Self {
        Self {
            calls: Cell::new(0),
            status: 200,
            token: uuid::Uuid::new_v4().to_string(),
        }
    }
}
impl Transport for Mock {
    fn key(&self, _: Kind, _: &Url, _: &Policy) -> Result<String> {
        Ok(self.token.clone())
    }
    fn execute(&self, _: Client, request: Request) -> Result<(u16, Box<dyn Read>)> {
        self.calls.set(self.calls.get() + 1);
        assert!(request.headers()["authorization"] == format!("Bearer {}", self.token));
        let body = request.body().unwrap().as_bytes().unwrap();
        assert!(!std::str::from_utf8(body).unwrap().contains(&self.token));
        let body: Value = serde_json::from_slice(body).unwrap();
        let reply = match body["model"].as_str().unwrap() {
            "chat" => {
                assert_eq!(request.url().path(), "/v1/chat/completions");
                assert_eq!(body["stream"], true);
                assert_eq!(body["messages"][0]["content"], PING);
                STREAM
            }
            "vision" => {
                assert!(
                    body["messages"][0]["content"][1]["image_url"]["url"]
                        .as_str()
                        .unwrap()
                        .starts_with("data:image/png;base64,")
                );
                STREAM
            }
            "embed" => {
                assert_eq!(request.url().path(), "/v1/embeddings");
                assert_eq!(body["input"], json!([PING]));
                r#"{"data":[{"index":0,"embedding":[1,2,3]}]}"#
            }
            _ => panic!(),
        };
        Ok((self.status, Box::new(Cursor::new(reply.as_bytes()))))
    }
}

fn setup(mode: Mode, base: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    store::create(dir.path(), []).unwrap();
    let mut cfg = load(dir.path()).unwrap();
    cfg.policy.global = mode;
    cfg.policy.chat = Spec {
        endpoint: base.into(),
        model: "chat".into(),
    };
    cfg.policy.embedding = Spec {
        endpoint: base.into(),
        model: "embed".into(),
    };
    save(dir.path(), cfg).unwrap();
    dir
}

#[test]
fn three_protocols_share_audit_without_storing_keys_or_requests() {
    let dir = setup(Mode::Auto, "https://api.example.test/v1");
    let p = dir.path();
    let mut cfg = load(p).unwrap();
    assert!(!cfg.bypass);
    assert_eq!(cfg.policy.global, Mode::Auto);
    cfg.policy.image = Image::Vision;
    cfg.policy.model = "vision".into();
    cfg.policy.endpoint = "https://vision.example.test/v1/chat/completions".into();
    save(p, cfg).unwrap();
    let mock = Mock::default();
    for (kind, expected) in [
        (Kind::Chat, None),
        (Kind::Embedding, Some(3)),
        (Kind::Vision, None),
    ] {
        let result = probe_with(p, &Confirmations::default(), kind, &mock).unwrap();
        assert_eq!(result.dimensions, expected);
    }
    let records = db::list(p, None).unwrap();
    assert_eq!(records.len(), 3);
    assert!(records.iter().all(|r| r.ok && r.mode == "auto"));
    assert_eq!(
        records
            .iter()
            .map(|r| r.purpose.as_str())
            .collect::<Vec<_>>(),
        ["ocr", "embedding", "chat"]
    );
    for file in std::fs::read_dir(p)
        .unwrap()
        .flatten()
        .filter(|entry| entry.path().is_file())
    {
        let data = std::fs::read(file.path()).unwrap();
        for secret in [&mock.token[..], PING, "合成响应"] {
            assert!(!data.windows(secret.len()).any(|w| w == secret.as_bytes()));
        }
    }
}

#[test]
fn off_denial_manual_confirmation_and_stale_policy_gate_actual_post() {
    let mock = Mock::default();
    let dir = setup(Mode::Off, "https://api.example.test/v1");
    let p = dir.path();
    let prompts = Arc::new(Confirmations::default());
    assert!(probe_with(p, &prompts, Kind::Chat, &mock).is_err());
    let mut cfg = load(p).unwrap();
    cfg.policy.global = Mode::Manual;
    save(p, cfg).unwrap();
    for (allow, changed) in [(false, false), (true, false), (true, true)] {
        let weak = Arc::downgrade(&prompts);
        let path = p.to_path_buf();
        prompts.subscribe(move |notice| {
            if notice.closed {
                return true;
            }
            assert!(notice.probe);
            assert_eq!(notice.files[0].text.as_deref(), Some(PING));
            if changed {
                let mut cfg = load(&path).unwrap();
                cfg.policy.global = Mode::Off;
                save(&path, cfg).unwrap();
            }
            weak.upgrade().unwrap().answer(notice.request_id, allow)
        });
        assert_eq!(
            probe_with(p, &prompts, Kind::Chat, &mock).is_ok(),
            allow && !changed
        );
    }
    assert_eq!(mock.calls.get(), 1);
    assert_eq!(db::list(p, None).unwrap()[0].mode, "manual");
}

#[test]
fn loopback_and_remote_errors_are_audited_without_following_redirects() {
    let dir = setup(Mode::Off, "http://localhost:11434/v1");
    assert!(load(dir.path()).unwrap().bypass);
    for status in [302, 401, 403, 404, 429, 500] {
        let mock = Mock {
            status,
            ..Mock::default()
        };
        assert!(probe_with(dir.path(), &Confirmations::default(), Kind::Chat, &mock).is_err());
        assert_eq!(mock.calls.get(), 1);
    }
    assert!(
        db::list(dir.path(), None)
            .unwrap()
            .iter()
            .all(|log| !log.ok)
    );
}

#[test]
fn natural_question_only_sends_prompt_and_question() {
    struct Question;
    impl Transport for Question {
        fn key(&self, _: Kind, _: &Url, _: &Policy) -> Result<String> {
            Ok(String::new())
        }
        fn execute(&self, _: Client, request: Request) -> Result<(u16, Box<dyn Read>)> {
            let body: Value =
                serde_json::from_slice(request.body().unwrap().as_bytes().unwrap()).unwrap();
            assert_eq!(
                body,
                json!({"stream":true,"model":"chat","messages":[
                    {"role":"system","content":"合成提示词和日期"},
                    {"role":"user","content":"找报告"}
                ]})
            );
            Ok((200, Box::new(Cursor::new(STREAM.as_bytes()))))
        }
    }
    let dir = setup(Mode::Manual, "https://api.example.test/v1");
    store::catalog::register(dir.path(), "volume", "/", "不外发的文件夹", 1).unwrap();
    let prompts = Arc::new(Confirmations::default());
    let weak = Arc::downgrade(&prompts);
    prompts.subscribe(move |notice| {
        if notice.closed {
            return true;
        }
        assert!(!notice.probe);
        assert_eq!(notice.files.len(), 1);
        assert_eq!(notice.files[0].text.as_deref(), Some("找报告"));
        weak.upgrade().unwrap().answer(notice.request_id, true)
    });
    let response = call(
        dir.path(),
        &prompts,
        Task::Rewrite("合成提示词和日期", "找报告"),
        &Question,
    )
    .unwrap();
    assert_eq!(response.text, "合成响应");
    let logs = db::list(dir.path(), None).unwrap();
    assert_eq!(logs[0].chars, 3);
    assert!(!serde_json::to_string(&logs).unwrap().contains("找报告"));
}

#[test]
fn question_embedding_needs_a_matching_grant_and_no_passages() {
    let d = setup(Mode::Auto, "https://api.example.test/v1");
    let dir = d.path();
    store::catalog::register(dir, "卷", "/", "模拟", 1).unwrap();
    let cfg = load(dir).unwrap();
    let model = cfg.embedding_id.unwrap();
    let fake = Mock::default();
    let ask = |id| {
        call(
            dir,
            &Confirmations::default(),
            Task::Vector(id, PING),
            &fake,
        )
    };
    assert!(ask(&model).is_err());
    set_embedding(dir, &cfg.roots[0].identity, &model, VectorAction::Enable).unwrap();
    assert!(ask("other").is_err());
    assert_eq!(ask(&model).unwrap().vector.unwrap(), [1., 2., 3.]);
    assert_eq!(fake.calls.get(), 1);
    assert_eq!(
        db::list(dir, None).unwrap()[0].files[0].path,
        "语义检索问题"
    );
}
