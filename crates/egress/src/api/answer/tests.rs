// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::{Mode, load, save};
use std::{cell::Cell, io::Cursor, sync::Arc};
use store::{Input, Writer, catalog};

#[derive(Default)]
struct Fake(Cell<usize>);
impl Transport for Fake {
    fn key(&self, _: Kind, _: &Url, _: &Policy) -> Result<String> {
        Ok(String::new())
    }
    fn execute(&self, _: Client, request: Request) -> Result<(u16, Box<dyn Read>)> {
        self.0.set(self.0.get() + 1);
        let raw = std::str::from_utf8(request.body().unwrap().as_bytes().unwrap()).unwrap();
        for private in [
            "不得外发",
            "隐藏文件名",
            "本地上下文",
            "合成目录",
            "资料.txt",
            "tools",
        ] {
            assert!(!raw.contains(private));
        }
        let body: Value = serde_json::from_str(raw).unwrap();
        let responses = request.url().path() == "/v1/responses";
        if body["model"] == "gateway-deepseek-v4.1-flash" {
            assert!(responses);
            assert_eq!(body["reasoning"]["effort"], "none");
        } else {
            assert!(body.get("reasoning").is_none());
        }
        let user = if responses {
            assert_eq!(body["store"], false);
            assert!(body.get("messages").is_none());
            &body["input"][0]
        } else {
            assert_eq!(body["messages"].as_array().unwrap().len(), 2);
            &body["messages"][1]
        };
        let content: Value = serde_json::from_str(user["content"].as_str().unwrap()).unwrap();
        let docs = content["materials"].as_array().unwrap();
        let expansion = content["question"] == "dsth";
        // v0.6（06d0ac0）同一合成样本的一轮问答请求体。分别锁定两种协议的全量字节。
        if !expansion && body["model"] == "合成" {
            let expected = if responses {
                "ff150fd69906d43a465f82555b7ddbba03cea9eca9d4571528e5d5dc8d156918"
            } else {
                "4c427701173ca748adc688c7d155b39398d8c74f8e825093cbcca57ee67433a2"
            };
            assert_eq!(blake3::hash(raw.as_bytes()).to_hex().as_str(), expected);
        }
        let instructions = if responses {
            &body["instructions"]
        } else {
            &body["messages"][0]["content"]
        };
        assert_eq!(instructions, if expansion { EXPANSION } else { SYSTEM });
        assert_eq!(docs.len(), if expansion { 4 } else { 8 });
        for (i, doc) in docs.iter().enumerate() {
            assert_eq!(doc["id"], i + 1);
            assert_eq!(doc["document"], 1);
            assert_eq!(doc["text"], format!("第{i}段"));
        }
        let reply = if responses {
            "data: {\"type\":\"response.output_text.delta\",\"delta\":\"回答[1]。\"}\n\ndata: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\"}}\n\n"
        } else {
            "data: {\"choices\":[{\"delta\":{\"content\":\"回答[1]。\"}}]}\n\ndata: [DONE]\n\n"
        };
        Ok((200, Box::new(Cursor::new(reply.as_bytes()))))
    }
}

struct Reviewer<'a> {
    fake: &'a Fake,
    result: &'a str,
}

impl Transport for Reviewer<'_> {
    fn key(&self, _: Kind, _: &Url, _: &Policy) -> Result<String> {
        Ok(String::new())
    }
    fn execute(&self, client: Client, request: Request) -> Result<(u16, Box<dyn Read>)> {
        let raw = request.body().unwrap().as_bytes().unwrap();
        let body: Value = serde_json::from_slice(raw).unwrap();
        if body["messages"][0]["content"] != review::SYSTEM {
            return self.fake.execute(client, request);
        }
        assert_eq!(
            request.timeout().copied(),
            Some(std::time::Duration::from_secs(30))
        );
        assert_eq!(body["temperature"], 0);
        let sent: Value =
            serde_json::from_str(body["messages"][1]["content"].as_str().unwrap()).unwrap();
        assert_eq!(
            sent,
            json!({"sentences":[{"s":1,"text":"回答[1]。","ids":["1"]}],"materials":[{"id":"1","text":"第0段"}]})
        );
        if self.result.is_empty() {
            return Err(FAILED);
        }
        let reply = json!({"choices":[{"message":{"content":self.result},"finish_reason":"stop"}]});
        Ok((200, Box::new(Cursor::new(reply.to_string()))))
    }
}

#[test]
fn off_never_enters_prompt_or_post_first_eight_have_verified_original_offsets() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    let mut writer = Writer::create(p).unwrap();
    let mut items = vec![];
    for (i, label) in ["隐藏文件名", "合成目录"].into_iter().enumerate() {
        let root = catalog::register(p, "卷", "/", label, 1).unwrap();
        let mut text = "本地上下文😀".to_owned();
        let mut intervals = vec![];
        for n in 0..10 {
            let start = text.len() as u32;
            text.push_str(&if i == 0 {
                "不得外发".into()
            } else {
                format!("第{n}段")
            });
            intervals.push((start, text.len() as u32));
            text.push('\n');
        }
        writer
            .transaction(|w| {
                let id = w.put(Input::plain(&text))?;
                w.save_file(
                    &catalog::FileMeta {
                        root,
                        relative: "资料.txt".into(),
                        size: 42,
                        mtime: 1,
                        ctime: 1,
                    },
                    "资料.txt",
                    Ok((id, false)),
                    0,
                )
            })
            .unwrap();
        let source = Reader::open(p).unwrap().sources(root).unwrap()[0];
        let identity = load(p).unwrap().roots[i].identity.clone();
        for (start, end) in intervals {
            items.push(Evidence {
                identity: identity.clone(),
                source,
                start,
                end,
                heading: String::new(),
            });
        }
    }
    let mut cfg = load(p).unwrap();
    cfg.policy.global = Mode::Auto;
    cfg.policy.chat = Spec {
        endpoint: "https://api.example.test/v1".into(),
        model: "合成".into(),
    };
    cfg.roots[0].mode = Some(Mode::Off);
    cfg.roots[1].mode = Some(Mode::Manual);
    save(p, cfg).unwrap();
    let prompts = Arc::new(Confirmations::default());
    let transport = Fake::default();
    let run = |items: &[Evidence]| {
        answer_with(
            p,
            &prompts,
            AnswerTask::Question("问题"),
            items,
            || true,
            |_| Ok(()),
            Output {
                transport: &transport,
                review: None,
            },
        )
    };
    assert_eq!(run(&items[..10]).unwrap().blocked, 10);
    assert!(run(&items).is_err());
    assert_eq!(transport.0.get(), 0);
    let weak = Arc::downgrade(&prompts);
    prompts.subscribe(move |n| {
        if n.closed {
            return true;
        }
        if n.files[0].name == "智能找文件 · 核对缩写" {
            assert_eq!(n.files.len(), 5);
            assert_eq!(n.files[0].text.as_deref(), Some("dsth"));
        } else {
            assert_eq!(n.files.len(), 9);
        }
        assert!(!serde_json::to_string(&n).unwrap().contains("不得外发"));
        weak.upgrade().unwrap().answer(n.request_id, true)
    });
    let result = run(&items).unwrap();
    assert_eq!(result.text, "回答[1]。");
    assert_eq!((result.sources.len(), result.blocked), (8, 10));
    for (i, r) in result.sources.iter().enumerate() {
        assert_eq!(r.body, format!("第{i}段"));
    }
    assert!(result.sources[0].before.ends_with('😀'));
    assert_eq!(transport.0.get(), 1);
    items[10].start = 1;
    assert!(run(&items).is_err());
    assert_eq!(transport.0.get(), 1);
    let mut cfg = load(p).unwrap();
    cfg.policy.chat.endpoint = "https://api.example.test/v1/responses".into();
    save(p, cfg).unwrap();
    items[10].start = "本地上下文😀".len() as u32;
    let answer = run(&items).unwrap();
    assert_eq!((answer.sources.len(), answer.blocked), (8, 10));
    assert_eq!(answer.text, "回答[1]。");
    assert_eq!(transport.0.get(), 2);
    let logs = db::list(p, None).unwrap();
    assert_eq!(logs.len(), 2);
    assert!(!serde_json::to_string(&logs).unwrap().contains("第0段"));
    let mut cfg = load(p).unwrap();
    cfg.policy.chat.model = "gateway-deepseek-v4.1-flash".into();
    save(p, cfg).unwrap();
    let summary = answer_with(
        p,
        &prompts,
        AnswerTask::Summary("问题"),
        &items,
        || true,
        |_| Ok(()),
        Output {
            transport: &transport,
            review: None,
        },
    )
    .unwrap();
    assert_eq!((summary.sources.len(), summary.blocked), (8, 10));
    assert_eq!(summary.text, answer.text);
    assert_eq!(transport.0.get(), 3);
    let expand = |valid: bool| {
        answer_with(
            p,
            &prompts,
            AnswerTask::Expansion("dsth"),
            &items,
            || valid,
            |_| Ok(()),
            Output {
                transport: &transport,
                review: None,
            },
        )
    };
    assert!(expand(false).is_err());
    assert_eq!(transport.0.get(), 3);
    let result = expand(true).unwrap();
    assert_eq!((result.sources.len(), result.blocked), (4, 10));
    let mut cfg = load(p).unwrap();
    cfg.policy.chat.endpoint = "https://api.example.test/v1".into();
    cfg.policy.chat.model = "合成".into();
    save(p, cfg).unwrap();
    assert_eq!(expand(true).unwrap().sources.len(), 4);
    let mut cfg = load(p).unwrap();
    cfg.policy.chat.model = "gpt-4o".into();
    save(p, cfg).unwrap();
    let confirmed = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = confirmed.clone();
    let weak = Arc::downgrade(&prompts);
    prompts.subscribe(move |n| {
        if n.closed {
            return true;
        }
        assert!(n.verify);
        count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        weak.upgrade().unwrap().answer(n.request_id, true)
    });
    let started = Cell::new(0);
    let other = Fake::default();
    let check = |result: &str| {
        answer_with(
            p,
            &prompts,
            AnswerTask::Question("问题"),
            &items,
            || true,
            |_| Ok(()),
            Output {
                transport: &Reviewer {
                    fake: &other,
                    result,
                },
                review: Some(&|| {
                    started.set(started.get() + 1);
                    Ok(())
                }),
            },
        )
        .unwrap()
    };
    let reviewed =
        check(r#"{"checks":[{"s":1,"verdict":"supported","quotes":[{"id":1,"text":"第０段"}]}]}"#);
    assert_eq!(reviewed.verified, Verification::Done);
    assert_eq!(reviewed.sources[0].quotes, ["第0段"]);
    let logs = db::list(p, None).unwrap();
    assert_eq!(logs[0].task.as_deref(), Some("verify"));
    assert!(logs[0].ok);
    assert_eq!(logs[0].mode, "manual");
    assert_eq!(logs[0].files.len(), 2);
    assert!(logs[1].task.is_none());
    assert!(!serde_json::to_string(&logs).unwrap().contains("资料.txt"));
    for invalid in [
        "",
        "无效",
        r#"{"checks":[{"s":2,"verdict":"unsupported","quotes":[]}]}"#,
    ] {
        let failed = check(invalid);
        assert_eq!(failed.verified, Verification::Failed);
        assert_eq!(failed.text, "回答[1]。");
        assert_eq!(failed.sentences[0].verdict, Verdict::Supported);
        assert!(failed.sources[0].quotes.is_empty());
        assert!(!db::list(p, None).unwrap()[0].ok);
    }
    assert_eq!(confirmed.load(std::sync::atomic::Ordering::Relaxed), 4);
    assert_eq!(started.get(), 4);
    let mut first = reviewed;
    first.sources[0].quotes = vec!["0段".into()];
    let mut turns = vec![("第一组".into(), first)];
    for turn in 2..=10 {
        let follow = Followup::prepare_with(
            p,
            &prompts,
            &turns,
            "那第二组呢",
            true,
            (&NextTurn, &|| true),
        )
        .unwrap();
        let next = answer_with(
            p,
            &prompts,
            AnswerTask::Follow(&follow),
            &items[11..19],
            || true,
            |_| Ok(()),
            Output {
                transport: &NextTurn,
                review: Some(&|| Ok(())),
            },
        )
        .unwrap();
        assert_eq!(next.verified, Verification::Done);
        assert_eq!(next.sources[0].id, "2");
        assert!(next.sources[0].repeat);
        assert_eq!(next.sources[7].repeat, turn > 2);
        assert_eq!(next.sources[8].body, "第0段");
        let logs = db::list(p, None).unwrap();
        assert_eq!(logs[0].task.as_deref(), Some("verify"));
        assert_eq!(logs[1].task.as_deref(), Some("answer"));
        assert_eq!(logs[2].task.as_deref(), Some("rewrite"));
        for log in &logs[..3] {
            assert!(log.ok && log.files.iter().all(|file| file.turn == Some(turn)))
        }
        let files = &logs[1].files;
        assert_eq!(
            files[8].kind.as_deref(),
            Some(if turn > 2 { "repeat" } else { "new" })
        );
        assert_eq!(files[9].kind.as_deref(), Some("quote"));
        assert_eq!(files[9].chars, 2);
        turns.push(("那第二组呢".into(), next));
    }
    assert_eq!(confirmed.load(std::sync::atomic::Ordering::Relaxed), 13);
    assert!(
        Followup::prepare_with(p, &prompts, &turns, "下一组", true, (&NextTurn, &|| true)).is_err()
    );
    let weak = Arc::downgrade(&prompts);
    prompts.subscribe(move |n| n.closed || weak.upgrade().unwrap().answer(n.request_id, false));
    assert!(expand(true).is_err());
    assert_eq!(transport.0.get(), 5);
    let mut cfg = load(p).unwrap();
    cfg.policy.global = Mode::Off;
    save(p, cfg).unwrap();
    assert!(
        Followup::prepare_with(
            p,
            &prompts,
            &turns[..1],
            "下一组",
            true,
            (&NextTurn, &|| true)
        )
        .is_err()
    );
    assert!(expand(true).unwrap().sources.is_empty());
    assert_eq!(transport.0.get(), 5);
}

struct NextTurn;
impl Transport for NextTurn {
    fn key(&self, _: Kind, _: &Url, _: &Policy) -> Result<String> {
        Ok(String::new())
    }
    fn execute(&self, _: Client, request: Request) -> Result<(u16, Box<dyn Read>)> {
        let body: Value =
            serde_json::from_slice(request.body().unwrap().as_bytes().unwrap()).unwrap();
        let raw = body["messages"][1]["content"].as_str().unwrap();
        let sent: Value = serde_json::from_str(raw).unwrap();
        assert!(!raw.contains("第0段"));
        assert!(!raw.contains("不得外发"));
        let response = if body["messages"][0]["content"] == review::SYSTEM {
            assert_eq!(sent["materials"].as_array().unwrap().len(), 2);
            assert!(
                sent["materials"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|r| r["id"] == "1" && r["text"] == "0段")
            );
            r#"{"checks":[{"s":1,"verdict":"supported","quotes":[{"id":1,"text":"0段"}]}]}"#
        } else if sent["materials"].is_null() {
            assert!(sent.get("cited").is_none());
            assert!(!raw.contains("0段"));
            assert!(
                sent["history"]
                    .as_array()
                    .is_some_and(|v| (1..=2).contains(&v.len()))
            );
            "第二组 指标"
        } else {
            assert_eq!(sent["question"], "第二组 指标");
            assert_eq!(sent["materials"][0]["id"], 2);
            assert_eq!(sent["materials"][7]["id"], 9);
            assert_eq!(
                sent["cited"],
                json!([{"id":1,"document":1,"quotes":["0段"]}])
            );
            "回答[1][9]。"
        };
        let reply = json!({"choices":[{"message":{"content":response},"finish_reason":"stop"}]});
        Ok((200, Box::new(Cursor::new(reply.to_string()))))
    }
}
