// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::{Mode, load, save};
use std::sync::Arc;

const ENDPOINT: &str = "http://mock.external.test/ocr";

fn setup(mode: Mode) -> (tempfile::TempDir, Vec<Item>) {
    let d = tempfile::tempdir().unwrap();
    let path = d.path();
    store::create(path, []).unwrap();
    for folder in ["alpha", "beta", "gamma"] {
        store::catalog::register(path, "volume", "/", folder, 1).unwrap();
    }
    let mut cfg = load(path).unwrap();
    cfg.policy.endpoint = ENDPOINT.into();
    cfg.policy.global = mode;
    cfg.roots[1].mode = Some(Mode::Off);
    cfg.roots[2].mode = Some(Mode::Manual);
    let config = save(path, cfg).unwrap();
    assert!(!config.bypass);
    let items = config
        .roots
        .into_iter()
        .map(|r| Item {
            file: r.id,
            root: r.id,
            identity: r.identity,
            name: format!("合成文件{}", r.id),
            payload: Payload::Text(format!("示例{}", r.id)),
        })
        .collect();
    (d, items)
}

fn encode(items: Vec<Item>) -> Result<Body> {
    let fragments = items
        .into_iter()
        .map(|item| match item.payload {
            Payload::Text(text) => text,
            _ => panic!(),
        })
        .collect::<Vec<_>>();
    Ok(Body::Json(serde_json::to_vec(&fragments).unwrap()))
}

#[derive(Default)]
struct FakeServer {
    bodies: Vec<Vec<u8>>,
}
impl FakeServer {
    fn receive(&mut self, _client: Client, request: Request) -> Result<Response> {
        assert_eq!(request.url().as_str(), ENDPOINT);
        assert_eq!(request.method(), "POST");
        self.bodies
            .push(request.body().unwrap().as_bytes().unwrap().to_vec());
        Ok(Response {
            status: 200,
            bytes: vec![],
        })
    }
}

#[test]
fn off_sends_zero_requests_to_external_fake_server_with_positive_control() {
    let mut server = FakeServer::default();
    for mode in [Mode::Off, Mode::Auto] {
        let (d, mut items) = setup(mode);
        items.truncate(1);
        let result = dispatch(
            d.path(),
            &Confirmations::default(),
            Purpose::Chat,
            items,
            encode,
            |c, r| server.receive(c, r),
        );
        let allowed = mode == Mode::Auto;
        assert_eq!(result.is_ok(), allowed);
        assert_eq!(server.bodies.len(), usize::from(allowed));
        assert_eq!(
            db::list(d.path(), None).unwrap().len(),
            usize::from(allowed)
        );
    }
}

#[test]
fn manual_filters_before_preview_and_encoding_then_audits_only_counts() {
    let (d, items) = setup(Mode::Auto);
    let prompts = Arc::new(Confirmations::default());
    let weak = Arc::downgrade(&prompts);
    prompts.subscribe(move |notice| {
        if notice.closed {
            return true;
        }
        assert_eq!(notice.endpoint, ENDPOINT);
        assert_eq!(notice.files.len(), 2);
        assert_eq!(notice.files[1].text.as_deref(), Some("示例3"));
        let prompts = weak.upgrade().unwrap();
        assert!(!prompts.answer(notice.request_id + 1, true));
        assert!(prompts.answer(notice.request_id, true));
        assert!(!prompts.answer(notice.request_id, true));
        true
    });
    let mut server = FakeServer::default();
    dispatch(d.path(), &prompts, Purpose::Chat, items, encode, |c, r| {
        server.receive(c, r)
    })
    .unwrap();
    assert_eq!(server.bodies, [r#"["示例1","示例3"]"#.as_bytes()]);
    let logs = db::list(d.path(), None).unwrap();
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].mode, "manual");
    assert_eq!(logs[0].chars, 6);
    assert!(logs[0].ok);
    let json = serde_json::to_string(&logs).unwrap();
    for secret in ["示例", "合成文件", "/ocr", "alpha", "beta", "gamma"] {
        assert!(!json.contains(secret));
    }
}

#[test]
fn rejection_absent_window_or_changed_policy_cannot_release_content() {
    for decision in [None, Some(true), Some(false)] {
        let (d, items) = setup(Mode::Manual);
        let prompts = Arc::new(Confirmations::default());
        let weak = Arc::downgrade(&prompts);
        let dir = d.path().to_owned();
        if let Some(allow) = decision {
            prompts.subscribe(move |notice| {
                if notice.closed {
                    return true;
                }
                if allow {
                    let mut cfg = load(&dir).unwrap();
                    cfg.policy.global = Mode::Off;
                    save(&dir, cfg).unwrap();
                }
                weak.upgrade().unwrap().answer(notice.request_id, allow)
            });
        }
        assert!(
            dispatch(
                d.path(),
                &prompts,
                Purpose::Chat,
                items,
                encode,
                |_, _| panic!()
            )
            .is_err()
        );
        assert!(db::list(d.path(), None).unwrap().is_empty());
    }
}

#[test]
fn failed_and_redirected_requests_have_a_single_unsuccessful_record() {
    for status in [0, 307, 429, 500] {
        let (d, mut items) = setup(Mode::Auto);
        items.truncate(1);
        items[0].payload = Payload::Page {
            number: 2,
            png: vec![0, 1],
        };
        let result = dispatch(
            d.path(),
            &Confirmations::default(),
            Purpose::Ocr,
            items,
            |_| Ok(Body::Png(vec![0, 1])),
            |_, req| {
                assert_eq!(req.headers()["Content-Type"], "image/png");
                if status == 0 {
                    return Err(NETWORK);
                }
                Ok(Response {
                    status,
                    bytes: vec![],
                })
            },
        );
        assert_eq!(result.is_ok(), status != 0);
        let logs = db::list(d.path(), None).unwrap();
        assert_eq!(logs.len(), 1);
        assert!(!logs[0].ok);
        assert_eq!(logs[0].files[0].pages, 1);
        assert!(db::list(d.path(), Some(logs[0].id)).unwrap().is_empty());
    }
}

#[test]
#[ignore = "仅在允许监听回环端口的环境运行，持续集成单独执行"]
fn tcp_external_address_is_blocked_and_redirect_is_not_followed() {
    use std::{
        io::{ErrorKind, Write},
        net::TcpListener,
    };
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let address = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let endpoint = format!("http://mock.external.test:{}/ocr", address.port());
    let run = |mode| {
        let (dir, mut items) = setup(mode);
        items.truncate(1);
        let mut edit = load(dir.path()).unwrap();
        edit.policy.endpoint = endpoint.clone();
        assert!(!save(dir.path(), edit).unwrap().bypass);
        dispatch(
            dir.path(),
            &Confirmations::default(),
            Purpose::Chat,
            items,
            encode,
            |_, req| {
                let http = client_builder(req.url())
                    .resolve("mock.external.test", address)
                    .timeout(Duration::from_secs(3))
                    .build()
                    .unwrap();
                execute(http, req)
            },
        )
    };
    assert!(matches!(run(Mode::Off), Err("已禁止外发")));
    assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
    std::thread::scope(|scope| {
        let server = scope.spawn(|| {
            let start = std::time::Instant::now();
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(err) if err.kind() == ErrorKind::WouldBlock && start.elapsed() < Duration::from_secs(5) => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    _ => panic!("假服务器没有收到对照请求"),
                }
            };
            // 监听套接字采用非阻塞模式，接收请求时须等待客户端写入。
            stream.set_nonblocking(false).unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let mut request = [0; 2048];
            assert!(stream.read(&mut request).unwrap() > 0);
            let reply = format!("HTTP/1.1 307 Temporary Redirect\r\nLocation: {endpoint}/next\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            stream.write_all(reply.as_bytes()).unwrap();
        });
        assert_eq!(run(Mode::Auto).unwrap().status, 307);
        server.join().unwrap();
    });
    assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
}
