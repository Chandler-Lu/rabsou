// SPDX-License-Identifier: AGPL-3.0-only
//! 从子进程的标准输入输出验证协议。样本只写入临时索引，原文件始终离线。
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, ChildStdout, Command, Stdio},
};
use store::{
    Input, Reader, Writer,
    catalog::{FileMeta, VolumeKind},
    projects::{self, Change, Location},
};
use text::{Loc, TextBuilder};

struct Client {
    child: Child,
    lines: BufReader<ChildStdout>,
    id: usize,
}

impl Client {
    fn start(dir: &Path, args: &[&str]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_rabsou-mcp"))
            .arg("--data")
            .arg(dir)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let lines = BufReader::new(child.stdout.take().unwrap());
        let mut client = Self {
            child,
            lines,
            id: 0,
        };
        let init = client.rpc("initialize", json!({"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}));
        assert_eq!(init["protocolVersion"], "2025-06-18");
        client.send(&json!({"jsonrpc":"2.0","method":"notifications/initialized"}).to_string());
        client
    }

    fn send(&mut self, line: &str) {
        writeln!(self.child.stdin.as_mut().unwrap(), "{line}").unwrap();
    }

    fn receive(&mut self) -> Value {
        let mut line = String::new();
        self.lines.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }

    fn rpc(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        self.send(
            &json!({"jsonrpc":"2.0","method":method,"id":self.id,"params":params}).to_string(),
        );
        let response = self.receive();
        assert_eq!(response["id"], self.id);
        assert!(response.get("error").is_none());
        response["result"].clone()
    }

    fn tool(&mut self, name: &str, args: Value) -> Value {
        self.rpc("tools/call", json!({"name":name,"arguments":args}))
    }

    fn data(&mut self, name: &str, args: Value) -> Value {
        let result = self.tool(name, args);
        assert_ne!(result["isError"], true);
        let text: Value =
            serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(text, result["structuredContent"]);
        text
    }

    fn finish(mut self) {
        self.child.stdin.take();
        let result = self.child.wait_with_output().unwrap();
        assert!(result.status.success() && result.stderr.is_empty());
    }
}

fn project(dir: &Path, name: &str, roots: &[&str]) {
    projects::change(
        dir,
        Change::Save {
            id: None,
            name: name.into(),
            now: 0,
            folders: roots
                .iter()
                .map(|root| Location {
                    uid: "mock".into(),
                    kind: VolumeKind::Internal,
                    mount: "mock-volume".into(),
                    relative: (*root).into(),
                })
                .collect(),
        },
    )
    .unwrap();
}

fn save(dir: &Path, root: i64, name: &str, input: Input<'_>) {
    Writer::open(dir)
        .unwrap()
        .transaction(|tx| {
            let partial = input.document.partial;
            let text = tx.put(input)?;
            tx.save_file(
                &FileMeta {
                    root,
                    relative: format!("资料/{name}"),
                    size: 100,
                    mtime: 1,
                    ctime: 1,
                },
                name,
                Ok((text, partial)),
                0,
            )
        })
        .unwrap();
}

fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    drop(Writer::create(path).unwrap());
    project(path, "甲", &["一"]);
    save(
        path,
        1,
        "报告.txt",
        Input::plain("😀样本\n电解液复测\n条件说明"),
    );
    save(path, 1, "电解液.md", Input::plain("标题命中"));
    project(path, "乙", &["二"]);
    save(path, 2, "记录.txt", Input::plain("电解液乙项目专用"));
    search::synchronize(path).unwrap();
    projects::set_mcp_projects(path, &[2]).unwrap();
    dir
}

#[test]
fn stdio_search_read_and_resume_offline() {
    let dir = fixture();
    projects::set_mcp_projects(dir.path(), &[1]).unwrap();
    let mut c = Client::start(dir.path(), &["--project", "甲"]);
    let tools = c.rpc("tools/list", json!({}));
    let tools = tools["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 2);
    assert!(
        tools
            .iter()
            .all(|t| t["annotations"]["readOnlyHint"] == true)
    );
    assert_eq!(
        c.data("rabsou_search", json!({"query":"电解液 NEAR/1 复测"}))["total"],
        1
    );
    assert_eq!(
        c.data("rabsou_search", json!({"query":"电解液 NEAR 条件"}))["total"],
        0
    );
    let page = c.data("rabsou_search", json!({"query":"电解液","limit":1}));
    assert_eq!(page["total"], 2);
    assert_eq!(page["nextOffset"], 1);
    let next = c.data("rabsou_search", json!({"query":"电解液","offset":1}));
    assert!(next["nextOffset"].is_null());
    assert_ne!(next["hits"][0]["sourceId"], page["hits"][0]["sourceId"]);
    let results = c.data(
        "rabsou_search",
        json!({"query":"电解液 -草稿","exts":[".TXT"]}),
    );
    assert!(!results.to_string().contains("mock-volume"));
    assert_eq!(results["total"], 1);
    let hit = &results["hits"][0];
    assert_eq!(hit["relative"], "资料/报告.txt");
    assert_eq!(hit["passage"]["parts"][1]["location"], "第 2 行");
    assert_eq!(hit["passage"]["parts"][1]["text"], "电解液复测\n");
    let id = &hit["sourceId"];
    let jump = c.data(
        "rabsou_read",
        json!({"sourceId":id,"find":"条件","limit":4}),
    );
    assert_eq!(jump["passage"]["offset"], 10);
    assert_eq!(jump["passage"]["parts"][1]["text"], "条件说");
    let first = c.data("rabsou_read", json!({"sourceId":id,"limit":1}));
    assert_eq!(first["passage"]["nextOffset"], 2);
    let rest = c.data("rabsou_read", json!({"sourceId":id,"offset":2}));
    assert_eq!(rest["passage"]["parts"][0]["text"], "样本\n");
    assert!(rest["passage"]["nextOffset"].is_null());
    assert_eq!(
        c.tool("rabsou_read", json!({"sourceId":id,"offset":1}))["isError"],
        true
    );
    assert_eq!(
        c.data("rabsou_search", json!({"query":"乙项目专用"}))["total"],
        0
    );
    c.finish();
}

#[test]
fn scope_is_pinned_and_rechecked_on_every_read() {
    let dir = fixture();
    let mut c = Client::start(dir.path(), &[]);
    projects::set_mcp_projects(dir.path(), &[1]).unwrap();
    let mut other = Client::start(dir.path(), &["--project", "甲"]);
    let response = other.data("rabsou_search", json!({"query":"复测"}));
    let outside = &response["hits"][0]["sourceId"];
    projects::set_mcp_projects(dir.path(), &[2]).unwrap();
    projects::change(dir.path(), Change::Select(1)).unwrap();
    assert_eq!(
        c.tool("rabsou_read", json!({"sourceId":outside}))["isError"],
        true
    );
    let selected = c.data("rabsou_search", json!({"query":"电解液"}));
    assert_eq!(selected["project"], "乙");
    let id = &selected["hits"][0]["sourceId"];
    project(dir.path(), "共用", &["二"]);
    projects::change(
        dir.path(),
        Change::Detach {
            project: 2,
            root: 2,
        },
    )
    .unwrap();
    assert_eq!(
        c.tool("rabsou_read", json!({"sourceId":id}))["isError"],
        true
    );
    assert_eq!(
        c.data("rabsou_search", json!({"query":"电解液"}))["total"],
        0
    );
    projects::set_mcp_projects(dir.path(), &[1]).unwrap();
    let mut input = Input::plain("😀样本\n电解液复测\n条件说明");
    input.version += 1;
    save(dir.path(), 1, "报告.txt", input);
    assert_eq!(
        other.tool("rabsou_read", json!({"sourceId":outside}))["isError"],
        true
    );
    c.finish();
    other.finish();
}

#[test]
fn invalid_requests_are_bounded_and_recoverable() {
    let dir = fixture();
    let seq = Reader::open(dir.path()).unwrap().sequence().unwrap();
    let mut c = Client::start(dir.path(), &[]);
    c.send("{");
    assert_eq!(c.receive()["error"]["code"], -32700);
    c.send(&"a".repeat(65537));
    assert_eq!(c.receive()["error"]["code"], -32600);
    assert_eq!(c.rpc("ping", json!({})), json!({}));
    for args in [
        json!({"query":"-隐藏"}),
        json!({"query":"隐藏","limit":21}),
        json!({"query":"隐藏","path":"任意路径"}),
    ] {
        let e = c.tool("rabsou_search", args);
        assert_eq!(e["isError"], true);
        assert!(!e.to_string().contains("隐藏"));
    }
    assert_eq!(
        c.tool("rabsou_read", json!({"sourceId":"../路径"}))["isError"],
        true
    );
    c.finish();
    assert_eq!(Reader::open(dir.path()).unwrap().sequence().unwrap(), seq);
    let missing = tempfile::tempdir().unwrap();
    let mut c = Client::start(missing.path(), &[]);
    assert_eq!(
        c.tool("rabsou_search", json!({"query":"词"}))["isError"],
        true
    );
    c.finish();
    assert_eq!(std::fs::read_dir(missing.path()).unwrap().count(), 0);
}

#[test]
fn citations_follow_indexed_spans_and_late_hits() {
    let dir = fixture();
    let mut builder = TextBuilder::with_sheets(vec!["样本".into()]);
    builder.push(
        Loc::Para {
            index: 0,
            heading: 0,
        },
        &"😀".repeat(300),
    );
    for (loc, value) in [
        (
            Loc::Pdf {
                page: 1,
                char_start: 0,
            },
            "跨",
        ),
        (
            Loc::Pdf {
                page: 2,
                char_start: 0,
            },
            "页",
        ),
        (
            Loc::Para {
                index: 4,
                heading: 0,
            },
            "正文",
        ),
        (
            Loc::Slide {
                slide: 1,
                shape: 0,
                notes: true,
            },
            "讲稿",
        ),
        (
            Loc::Cell {
                sheet: 0,
                row: 6,
                col: 1,
            },
            "指标",
        ),
    ] {
        builder.push(loc, value);
    }
    let mut input = Input::plain("位置测试");
    input.document = builder.finish();
    input.document.partial = true;
    save(dir.path(), 2, "多种位置.txt", input);
    search::synchronize(dir.path()).unwrap();
    let mut c = Client::start(dir.path(), &[]);
    let result = c.data("rabsou_search", json!({"query":"跨页"}));
    let hit = &result["hits"][0];
    assert_eq!(hit["partial"], true);
    assert!(hit["passage"]["offset"].as_u64().unwrap() > 400);
    let doc = c.data(
        "rabsou_read",
        json!({"sourceId":hit["sourceId"],"offset":hit["passage"]["offset"]}),
    );
    let parts = doc["passage"]["parts"].as_array().unwrap();
    assert_eq!(parts[1]["location"], "第 2 页");
    assert_eq!(parts[2]["location"], "第 3 页");
    assert_eq!(parts[3]["location"], "第 5 段");
    assert_eq!(parts[4]["location"], "第 2 张 · 备注");
    assert_eq!(parts[5]["location"], "样本!B7");
    c.finish();
}

#[test]
fn switch_denies_new_and_existing_clients_and_restricts_project() {
    let dir = fixture();
    let path = dir.path();
    let mut c = Client::start(path, &[]);
    let mut wrong = Client::start(path, &["--project", "甲"]);
    assert_eq!(wrong.rpc("tools/list", json!({}))["tools"], json!([]));
    assert_eq!(
        wrong.tool("rabsou_search", json!({"query":"电解液"}))["isError"],
        true
    );
    wrong.finish();
    let hit = c.data("rabsou_search", json!({"query":"电解液"}));
    let id = &hit["hits"][0]["sourceId"];
    assert!(projects::set_mcp_projects(path, &[99]).is_err());
    assert_eq!(
        Reader::open(path).unwrap().mcp_projects().unwrap(),
        [2].into()
    );
    projects::set_mcp_projects(path, &[]).unwrap();
    assert_eq!(c.rpc("tools/list", json!({}))["tools"], json!([]));
    assert_eq!(
        c.tool("rabsou_read", json!({"sourceId":id}))["isError"],
        true
    );
    assert_eq!(
        c.tool("rabsou_search", json!({"query":"电解液"}))["isError"],
        true
    );
    let mut off = Client::start(path, &["--project", "乙"]);
    assert_eq!(off.rpc("tools/list", json!({}))["tools"], json!([]));
    assert_eq!(
        off.tool("rabsou_read", json!({"sourceId":id}))["isError"],
        true
    );
    off.finish();
    projects::set_mcp_projects(path, &[1]).unwrap();
    assert_eq!(
        c.tool("rabsou_search", json!({"query":"电解液"}))["isError"],
        true
    );
    projects::change(path, Change::Delete(1)).unwrap();
    assert!(
        Reader::open(path)
            .unwrap()
            .mcp_projects()
            .unwrap()
            .is_empty()
    );
    c.finish();
}

#[test]
fn multiple_projects_share_one_ranking_and_revoke_independently() {
    let dir = fixture();
    let path = dir.path();
    project(path, "共享", &["一"]);
    project(path, "未授权", &["二"]);
    projects::set_mcp_projects(path, &[2, 1, 3, 3]).unwrap();
    let mut c = Client::start(path, &[]);
    let all = c.data("rabsou_search", json!({"query":"电解液"}));
    assert_eq!(all["projects"], json!(["甲", "乙", "共享"]));
    assert_eq!(all["total"], 3);
    assert!(!all.to_string().contains("未授权"));
    let shared = c.data("rabsou_search", json!({"query":"复测","project":"共享"}));
    assert_eq!(shared["total"], 1);
    assert_eq!(shared["hits"][0]["projects"], json!(["甲", "共享"]));
    let shared_id = &shared["hits"][0]["sourceId"];
    let second = c.data("rabsou_search", json!({"query":"电解液","project":"乙"}));
    let id = &second["hits"][0]["sourceId"];
    assert_eq!(second["total"], 1);
    assert_eq!(
        c.tool(
            "rabsou_search",
            json!({"query":"电解液","project":"未授权"})
        )["isError"],
        true
    );
    let mut single = Client::start(path, &["--project", "甲"]);
    assert_eq!(
        single.data("rabsou_search", json!({"query":"电解液"}))["total"],
        2
    );
    assert_eq!(
        single.tool("rabsou_read", json!({"sourceId":id}))["isError"],
        true
    );
    single.finish();
    projects::set_mcp_projects(path, &[1, 3, 4]).unwrap();
    assert_eq!(
        c.tool("rabsou_read", json!({"sourceId":id}))["isError"],
        true
    );
    projects::change(path, Change::Delete(1)).unwrap();
    assert_eq!(
        Reader::open(path).unwrap().mcp_projects().unwrap(),
        [3, 4].into()
    );
    let remaining = c.data("rabsou_read", json!({"sourceId":shared_id}));
    assert_eq!(remaining["projects"], json!(["共享"]));
    assert_eq!(
        c.data("rabsou_search", json!({"query":"电解液"}))["total"],
        2
    );
    c.finish();
}

#[test]
fn archive_paths_survive_search_and_read() {
    use store::archives::State;
    let dir = fixture();
    let path = dir.path();
    projects::set_mcp_projects(path, &[1]).unwrap();
    store::catalog::set_options(path, 1, &[], Some(true), None).unwrap();
    let relative = "合同.zip/附件/报价.docx";
    Writer::open(path)
        .unwrap()
        .transaction(|tx| {
            let mut meta = FileMeta {
                root: 1,
                relative: "合同.zip".into(),
                size: 100,
                mtime: 1,
                ctime: 1,
            };
            let id = tx.archive_file(&meta, None, State::Container(false))?;
            let text = tx.put(Input::plain("压缩包内部报价"))?;
            meta.relative = relative.into();
            tx.archive_file(&meta, Some(id), State::Text(text, false))?;
            Ok(())
        })
        .unwrap();
    search::synchronize(path).unwrap();
    let mut client = Client::start(path, &["--project", "甲"]);
    let page = client.data("rabsou_search", json!({"query":"内部报价"}));
    let hit = &page["hits"][0];
    assert_eq!(hit["relative"], relative);
    let doc = client.data("rabsou_read", json!({"sourceId":hit["sourceId"]}));
    assert_eq!(doc["relative"], relative);
    client.finish();
}
