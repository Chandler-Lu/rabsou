// SPDX-License-Identifier: AGPL-3.0-only
//! 只用合成资料验证完整请求、引文边界和审计条数。服务只监听随机回环端口。
use super::*;
use crate::{Mode, load, save};
use std::{
    sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
    thread,
    time::Duration,
};
use store::{Input, Writer, catalog};
use tiny_http::{Response, Server};

const QUOTE: &str = "共同事实";
const MARKER: &str = "仅限原文";
const FIELDS: [&str; 6] = ["甲方", "乙方", "金额", "日期", "备注", "期限"];

fn reply(req: &Value) -> String {
    let raw = req["messages"][1]["content"].as_str().unwrap();
    let data: Value = serde_json::from_str(raw).unwrap();
    let materials = data["materials"].as_array();
    assert!(!raw.contains("合成目录"));
    if let Some(rows) = data["sentences"].as_array() {
        let checks = rows
            .iter()
            .map(|row| {
                let quotes = row["ids"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|id| {
                        let source = materials.unwrap().iter().find(|m| m["id"] == *id).unwrap();
                        assert!(source["text"].as_str().unwrap().contains(QUOTE));
                        json!({"id":id,"text":QUOTE})
                    })
                    .collect::<Vec<_>>();
                json!({"s":row["s"],"verdict":"supported","quotes":quotes})
            })
            .collect::<Vec<_>>();
        return json!({"checks":checks}).to_string();
    }
    if data["a"].is_array() {
        assert!(!raw.contains(MARKER));
        assert!(data["b"].is_array());
        return json!({"same":[{"text":QUOTE,"a":[1],"b":[1]}],"different":[],"only_a":[],"only_b":[]}).to_string();
    }
    if data["points"].is_array() {
        assert!(!raw.contains(MARKER));
        return format!("{QUOTE}[1]。");
    }
    if data["fields"].is_array() {
        assert!(materials.unwrap().len() <= 6);
        return json!({"fields":{
            "甲方":{"id":1,"value":"甲公司","quote":"甲公司"},
            "乙方":{"id":1,"value":"乙公司","quote":"乙公司"},
            "金额":{"id":1,"value":125,"quote":"125 元"},
            "日期":{"id":1,"value":"2026-03-02","quote":"2026年3月2日"},
            "备注":{"id":1,"value":"未提及","quote":"虚构引文"},
            "期限":{"value":null,"reason":"缺少期限"}
        }})
        .to_string();
    }
    if let Some(history) = data["history"].as_array() {
        assert!((1..=2).contains(&history.len()));
        if materials.is_none() {
            assert!(!raw.contains(MARKER) && data.get("cited").is_none());
            return "后续问题".into();
        }
        assert_eq!(
            data["cited"],
            json!([{"id":1,"document":1,"quotes":[QUOTE]}])
        );
        let m = materials.unwrap();
        assert_eq!(m[0]["id"], 2);
        assert_eq!(m[7]["id"], 9);
        assert!(
            m.iter()
                .all(|v| v["text"].as_str().unwrap().contains(MARKER))
        );
        return format!("{QUOTE}[1][9]。");
    }
    if data["question"].is_string() {
        assert_eq!(materials.unwrap()[0]["id"], 1);
        return format!("{QUOTE}[1]。");
    }
    let m = materials.unwrap();
    let length: usize = m
        .iter()
        .map(|s| s["text"].as_str().unwrap().chars().count())
        .sum();
    assert!((1..=12000).contains(&length));
    let id = m[0]["id"].as_str().unwrap().parse::<usize>().unwrap();
    json!({"points":[{"text":QUOTE,"ids":[id]}]}).to_string()
}

struct Local {
    server: Arc<Server>,
    sent: Arc<AtomicUsize>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Local {
    fn start() -> Self {
        let server = Arc::new(Server::http("127.0.0.1:0").unwrap());
        let sent = Arc::new(AtomicUsize::new(0));
        let (http, count) = (server.clone(), sent.clone());
        let worker = thread::spawn(move || {
            while let Ok(mut req) = http.recv() {
                assert_eq!(req.url(), "/v1/chat/completions");
                assert!(!req.headers().iter().any(|h| h.field.equiv("Authorization")));
                let data = serde_json::from_reader(req.as_reader()).unwrap();
                let text = reply(&data);
                let body = json!({"choices":[{"message":{"content":text},"finish_reason":"stop"}]});
                count.fetch_add(1, SeqCst);
                req.respond(Response::from_string(body.to_string()))
                    .unwrap();
            }
        });
        Self {
            server,
            sent,
            worker: Some(worker),
        }
    }
}
impl Drop for Local {
    fn drop(&mut self) {
        self.server.unblock();
        let result = self.worker.take().unwrap().join();
        if !thread::panicking() {
            result.unwrap()
        }
    }
}

fn fixture(p: &Path, local: &Local) -> Vec<Vec<Evidence>> {
    let mut db = Writer::create(p).unwrap();
    let mut docs = vec![];
    for i in 0..20 {
        let root = catalog::register(p, "卷", "/", &format!("合成目录{i}"), 1).unwrap();
        let blocks = if i < 10 { 100 + i * 300 / 9 } else { 10 };
        let mut text = String::new();
        let mut ranges = vec![];
        for n in 0..blocks {
            let start = text.len() as u32;
            let line = format!("{QUOTE}{MARKER}甲公司乙公司 125 元 2026年3月2日 合同{i} 段{n}");
            text.push_str(&line);
            text.push_str(&"文".repeat(500 - line.chars().count()));
            ranges.push((start, text.len() as u32));
        }
        db.transaction(|tx| {
            let id = tx.put(Input::plain(&text))?;
            tx.save_file(
                &catalog::FileMeta {
                    root,
                    relative: "合成.txt".into(),
                    size: text.len() as i64,
                    mtime: 1,
                    ctime: 1,
                },
                "合成.txt",
                Ok((id, false)),
                0,
            )
        })
        .unwrap();
        let source = Reader::open(p).unwrap().sources(root).unwrap()[0];
        let identity = load(p)
            .unwrap()
            .roots
            .into_iter()
            .find(|r| r.id == root)
            .unwrap()
            .identity;
        docs.push(
            ranges
                .into_iter()
                .map(|(start, end)| Evidence {
                    source,
                    identity: identity.clone(),
                    start,
                    end,
                    heading: String::new(),
                })
                .collect(),
        );
    }
    let mut cfg = load(p).unwrap();
    cfg.policy.global = Mode::Auto;
    cfg.policy.chat = Spec {
        endpoint: format!("http://{}/v1", local.server.server_addr()),
        model: "合成".into(),
    };
    save(p, cfg).unwrap();
    docs
}

fn validate(a: &Answer) {
    assert_eq!(a.verified, Verification::Done);
    assert!(a.sentences.iter().all(|s| {
        !s.ids.is_empty()
            && s.verdict == Verdict::Supported
            && s.ids
                .iter()
                .all(|id| a.sources.iter().any(|r| r.id == *id && r.quotes == [QUOTE]))
    }));
}

#[test]
#[ignore = "需要监听本机随机回环端口"]
fn evidence_loopback_regression() {
    let temp = tempfile::tempdir().unwrap();
    let p = temp.path();
    let local = Local::start();
    let docs = fixture(p, &local);
    let prompts = Confirmations::default();
    let verify = || Ok(());
    for (i, doc) in docs.iter().enumerate() {
        let question = format!("第{i}份的要求");
        let first = answer(
            p,
            &prompts,
            AnswerTask::Question(&question),
            &doc[..8],
            || true,
            |_| Ok(()),
            Some(&verify),
        )
        .unwrap();
        validate(&first);
        let mut turns = vec![(question, first)];
        for turn in 2..=5 {
            let next = format!("第{turn}轮还有哪些？");
            let f = Followup::prepare(p, &prompts, &turns, &next, true, || true).unwrap();
            let a = answer(
                p,
                &prompts,
                AnswerTask::Follow(&f),
                &doc[1..9],
                || true,
                |_| Ok(()),
                Some(&verify),
            )
            .unwrap();
            validate(&a);
            assert_eq!(a.sources[0].id, "2");
            assert_eq!(a.sources[7].repeat, turn > 2);
            assert_eq!(a.sources[8].id, "1");
            let logs = db::list(p, None).unwrap();
            for (log, task) in logs.iter().zip(["verify", "answer", "rewrite"]) {
                assert!(
                    log.ok
                        && log.task.as_deref() == Some(task)
                        && log.files.iter().all(|file| file.turn == Some(turn))
                );
            }
            assert_eq!(logs[1].files[9].kind.as_deref(), Some("quote"));
            assert_eq!(logs[1].files[9].chars, 4);
            turns.push((next, a));
        }
    }
    assert_eq!(local.sent.load(SeqCst), 280);
    println!("会话=20 轮次=100 请求=280");
    let plan = |i: usize| DocumentPlan::new(p, docs[i].clone(), 0).unwrap();
    for i in 0..10 {
        let a = plan(i)
            .summarize(p, &prompts, true, || true, |_| Ok(()))
            .unwrap();
        validate(&a);
        let b = plan(i)
            .compare(plan((i + 1) % 10), p, &prompts, true, || true, |_| Ok(()))
            .unwrap();
        validate(&b);
        assert_eq!(b.sentences[0].ids, ["A1", "B1"]);
    }
    let active = AtomicBool::new(true);
    let before = local.sent.load(SeqCst);
    let cancelled = plan(9).summarize(
        p,
        &prompts,
        true,
        || active.load(SeqCst),
        |p| {
            if p.done > 0 {
                active.store(false, SeqCst)
            }
            Ok(())
        },
    );
    assert!(cancelled.is_err());
    thread::sleep(Duration::from_millis(50));
    assert_eq!(local.sent.load(SeqCst) - before, 2);
    println!("长文件=10 字数=50000..200000 对比=10 取消后新请求=0");
    let items = docs
        .iter()
        .map(|doc| (doc[0].source, 3000))
        .collect::<Vec<_>>();
    let batch = Batch::prepare(p, &prompts, &items, None, false).unwrap();
    let fields = FIELDS
        .into_iter()
        .zip(["text", "text", "money", "date", "text", "text"])
        .map(|(name, kind)| {
            serde_json::from_value::<Field>(json!({"name":name,"hint":"","kind":kind})).unwrap()
        })
        .collect::<Vec<_>>();
    for (i, doc) in docs.iter().enumerate() {
        let refs = references(
            &Reader::open(p).unwrap(),
            &doc[..6].iter().collect::<Vec<_>>(),
        )
        .unwrap();
        let materials = refs
            .iter()
            .map(|r| json!({"id":r.id,"text":r.body}))
            .collect::<Vec<_>>();
        let content = json!({"fields":fields,"materials":materials}).to_string();
        let raw = batch
            .chat(
                "extract",
                &[(items[i].0.file, 3000)],
                "抽取",
                &content,
                || true,
            )
            .unwrap();
        let cells = extract_cells(&raw, &fields, &refs).unwrap();
        for (name, value) in FIELDS.iter().zip(["甲公司", "乙公司", "125", "2026-03-02"]) {
            let cell = &cells[*name];
            assert_eq!(cell.value.as_deref(), Some(value));
            assert!(refs[0].body.contains(cell.quote.as_deref().unwrap()));
        }
        for name in &FIELDS[4..] {
            assert!(cells[*name].value.is_none() && cells[*name].reason.is_some())
        }
    }
    let mut logs = 0;
    let mut cursor = None;
    loop {
        let page = db::list(p, cursor).unwrap();
        if page.is_empty() {
            break;
        }
        assert!(page.iter().all(|row| row.ok));
        logs += page.len();
        cursor = page.last().map(|row| row.id);
    }
    assert_eq!(logs, local.sent.load(SeqCst));
    println!("合成合同=20 字段=6 核实值=80 有原因空格=40 总请求={logs} 审计行={logs}");
}
