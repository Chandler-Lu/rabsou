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

fn reply(req: &Value) -> String {
    let raw = req["messages"][1]["content"].as_str().unwrap();
    let data: Value = serde_json::from_str(raw).unwrap();
    let materials = data["materials"].as_array();
    assert!(!raw.contains("合成目录"));
    if let Some(rows) = data["sentences"].as_array() {
        if rows[0]["ids"] == json!(["399", "400"]) {
            let refs = materials.unwrap();
            assert_eq!(refs.len(), 2);
            assert!(refs[0]["text"].as_str().unwrap().contains("验收预算"));
            assert!(refs[1]["text"].as_str().unwrap().contains("１.５\n亿"));
            return json!({"checks":[{"s":"1","verdict":"supported","quotes":[
                {"id":"399","text":"验收预算"},{"id":400,"text":"1.5亿"}
            ]}]})
            .to_string();
        }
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
    if let Some(notes) = data["points"].as_array() {
        assert!(!raw.contains(MARKER));
        if notes.last().unwrap()["ids"] == json!([399, 400]) {
            assert_eq!(notes.len(), 17);
            return "验收预算为 15000 万元[P17]。".into();
        }
        let first = notes[0]["ids"][0].as_u64().unwrap();
        for (i, point) in notes.iter().enumerate() {
            assert_eq!(point["ids"], json!([first + 24 * i as u64]));
            assert_eq!(point["key"], format!("P{}", i + 1));
        }
        let key = notes.last().unwrap()["key"].as_str().unwrap();
        return format!("{QUOTE}【{key}】。");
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
    let prompt = req["messages"][0]["content"].as_str().unwrap();
    if prompt.contains("每条一行") {
        assert!(prompt.contains(&format!("[{id}]")));
        if raw.contains("验收预算") {
            assert_eq!(id, 385);
            return "验收预算为 15000 万元【399，400】。".into();
        }
        if matches!(id, 74 | 98) {
            return "无效要点[9999]。".into();
        }
        if id == 50 {
            return r#"{"points":"非数组"}"#.into();
        }
        return format!("无编号的标题\n{QUOTE}【{id}】。");
    }
    assert!(prompt.contains(&format!(r#""ids":["{id}"]"#)));
    if id == 1 {
        return json!({"points":[{"text":QUOTE,"ids":[id]}]}).to_string();
    }
    let notes = json!({"points":[{"text":QUOTE,"ids":[m[0]["id"]]}]});
    format!("```json\n{notes}\n```")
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
            let mut line = format!("{QUOTE}{MARKER}甲公司乙公司 125 元 2026年3月2日 合同{i} 段{n}");
            if i == 9 && n == 398 {
                line.push_str("验收预算");
            } else if i == 9 && n == 399 {
                line.push_str("金额为１.５\n亿元");
            }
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
        if i == 9 {
            assert_eq!(a.verified, Verification::Done);
            assert_eq!(a.text, "验收预算为 15000 万元[399][400]。");
            assert_eq!(a.sentences[0].verdict, Verdict::Supported);
            assert_eq!(a.sources[398].quotes, ["验收预算"]);
            assert_eq!(a.sources[399].quotes, ["１.５\n亿"]);
            println!("20 万字末尾跨块核对=399,400，换行、全角与单位换算均可回到原文");
        } else {
            validate(&a);
        }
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
    let before = local.sent.load(SeqCst);
    let selected = DocumentPlan::new(p, docs[0][24..49].to_vec(), 24)
        .unwrap()
        .summarize(p, &prompts, true, || true, |_| Ok(()))
        .unwrap();
    validate(&selected);
    assert_eq!(selected.sentences[0].ids, ["49"]);
    assert_eq!(local.sent.load(SeqCst) - before, 4);
    println!("选区=25..49 分段=2 合并=1 复核=1 原文引用=49");
    for (first, requests) in [(25, 4), (73, 2)] {
        let before = local.sent.load(SeqCst);
        let answer = DocumentPlan::new(p, docs[1][first..first + 25].to_vec(), first)
            .unwrap()
            .summarize(p, &prompts, true, || true, |_| Ok(()))
            .unwrap();
        assert!(answer.local_excerpts);
        assert!(answer.text.contains(MARKER));
        assert!(!answer.text.contains("无效要点"));
        assert!(!answer.text.contains("非数组"));
        assert_eq!(
            answer.sentences.last().unwrap().end,
            answer.text.encode_utf16().count()
        );
        for row in &answer.sentences {
            assert_eq!(row.verdict, Verdict::Supported);
            assert!(!row.ids.is_empty());
            for id in &row.ids {
                let r = answer.sources.iter().find(|s| s.id == *id).unwrap();
                assert!(answer.text[row.bytes.clone()].contains(&format!("[{id}]")));
                assert!(r.quotes.iter().any(|quote| r.body.contains(quote)));
            }
        }
        assert_eq!(local.sent.load(SeqCst) - before, requests);
    }
    println!("单段异常与全部异常均可定位原文，自动重发=0");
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
    println!("总请求={logs} 审计行={logs}");
}
