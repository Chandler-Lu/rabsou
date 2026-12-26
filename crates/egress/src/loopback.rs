// SPDX-License-Identifier: AGPL-3.0-only
//! 仅在本机回环地址提供只读工具。先限制连接，再读请求头，每条连接仅服务一个请求。
use crate::{Result, service};
use ring::rand::{SecureRandom, SystemRandom};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read},
    net::{Ipv4Addr, Ipv6Addr, Shutdown, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU8, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use tiny_http::{HTTPVersion, Header, Response};
use zeroize::Zeroizing;

const ACCOUNT: &str = "local-http-v1";
const BIND: &str = "无法启动本地 HTTP 接口，请检查端口是否被占用";
const LIMIT: usize = 16 * 1024;
const TIMEOUT: Duration = Duration::from_secs(30);

fn generate() -> Result<Zeroizing<String>> {
    let mut bytes = Zeroizing::new([0u8; 32]);
    SystemRandom::new()
        .fill(bytes.as_mut())
        .map_err(|_| "无法生成本地令牌")?;
    Ok(Zeroizing::new(hex::encode(bytes.as_slice())))
}

pub enum Reply {
    Invalid(&'static str),
    Json(Value),
    Png(Vec<u8>),
}
type Handler = dyn Fn(&str, Value) -> Result<Reply> + Send + Sync;
type Secret = Arc<Mutex<Zeroizing<String>>>;

pub struct Server {
    pub port: u16,
    token: Secret,
    active: Arc<AtomicU8>,
    monitor: Option<JoinHandle<()>>,
}

impl Server {
    pub fn prepare(
        port: u16,
        handle: impl Fn(&str, Value) -> Result<Reply> + Send + Sync + 'static,
    ) -> Result<Self> {
        let token = match service::vault(ACCOUNT, None)? {
            Some(s) if s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()) => {
                Zeroizing::new(s)
            }
            _ => {
                let s = generate()?;
                service::vault(ACCOUNT, Some(&s))?;
                s
            }
        };
        Self::bind(port, token, Arc::new(handle)).map_err(|_| BIND)
    }

    fn bind(port: u16, key: Zeroizing<String>, handle: Arc<Handler>) -> std::io::Result<Self> {
        let v4 = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
        let port = v4.local_addr()?.port();
        let v6 = TcpListener::bind((Ipv6Addr::LOCALHOST, port))?;
        for socket in [&v4, &v6] {
            socket.set_nonblocking(true)?;
        }
        let active = Arc::new(AtomicU8::new(0));
        let token = Arc::new(Mutex::new(key));
        let enabled = active.clone();
        let secret = token.clone();
        let monitor = thread::Builder::new()
            .name("loopback".into())
            .spawn(move || {
                while enabled.load(Ordering::Acquire) == 0 {
                    thread::park();
                }
                let mut jobs: Vec<(Instant, TcpStream, JoinHandle<()>)> = vec![];
                while enabled.load(Ordering::Acquire) == 1 {
                    jobs.retain(|(start, stream, worker)| {
                        if start.elapsed() >= TIMEOUT {
                            let _ = stream.shutdown(Shutdown::Both);
                        }
                        !worker.is_finished()
                    });
                    for socket in [&v4, &v6] {
                        if let Ok((stream, peer)) = socket.accept()
                            && peer.ip().is_loopback()
                        {
                            if jobs.len() >= 4 {
                                let _ = stream.shutdown(Shutdown::Both);
                                continue;
                            }
                            let Ok(guard) = stream.try_clone() else {
                                continue;
                            };
                            let (token, handle) = (secret.clone(), handle.clone());
                            if let Ok(worker) = thread::Builder::new()
                                .spawn(move || serve(stream, port, &token, handle.as_ref()))
                            {
                                jobs.push((Instant::now(), guard, worker));
                            }
                        }
                    }
                    thread::park_timeout(Duration::from_millis(20));
                }
                for (_, stream, _) in jobs {
                    let _ = stream.shutdown(Shutdown::Both);
                }
            })?;
        Ok(Self {
            port,
            token,
            active,
            monitor: Some(monitor),
        })
    }

    pub fn activate(&self) {
        self.active.store(1, Ordering::Release);
        self.monitor.as_ref().unwrap().thread().unpark();
    }

    pub fn copy_token(&self) -> String {
        self.token.lock().unwrap().to_string()
    }

    pub fn reset(&self) -> Result<()> {
        let mut token = self.token.lock().unwrap();
        let next = generate()?;
        service::vault(ACCOUNT, Some(&next))?;
        *token = next;
        Ok(())
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.active.store(2, Ordering::Release);
        if let Some(monitor) = self.monitor.take() {
            monitor.thread().unpark();
            let _ = monitor.join();
        }
    }
}

fn serve(mut stream: TcpStream, port: u16, secret: &Secret, handle: &Handler) {
    let (code, response) = match dispatch(&mut stream, port, secret, handle) {
        Ok(Reply::Invalid(message)) => (400, Reply::Json(json!({"error":message}))),
        Ok(response) => (200, response),
        Err(code) => (code, Reply::Json(json!({"status":code}))),
    };
    let (mime, bytes) = match response {
        Reply::Json(data) => ("application/json", data.to_string().into_bytes()),
        Reply::Invalid(_) => unreachable!(),
        Reply::Png(bytes) => ("image/png", bytes),
    };
    let _ = Response::from_data(bytes)
        .with_status_code(code)
        .with_header(Header::from_bytes("Content-Type", mime).unwrap())
        .with_header(Header::from_bytes("Cache-Control", "no-store").unwrap())
        .with_header(Header::from_bytes("X-Content-Type-Options", "nosniff").unwrap())
        .with_chunked_threshold(usize::MAX)
        .raw_print(&mut stream, HTTPVersion(1, 0), &[], false, None);
    let _ = stream.shutdown(Shutdown::Both);
}

fn dispatch(
    reader: impl Read,
    port: u16,
    secret: &Secret,
    handle: &Handler,
) -> std::result::Result<Reply, u16> {
    let mut reader = BufReader::new(reader);
    let mut header = Zeroizing::new(Vec::new());
    loop {
        let n = reader
            .by_ref()
            .take((LIMIT + 1 - header.len()) as u64)
            .read_until(b'\n', &mut header)
            .map_err(|_| 400u16)?;
        if header.len() > LIMIT {
            return Err(431);
        }
        if n == 0 {
            return Err(400);
        }
        if header.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    let mut fields = [httparse::EMPTY_HEADER; 64];
    let mut req = httparse::Request::new(&mut fields);
    if !req.parse(&header).map_err(|_| 400u16)?.is_complete() {
        return Err(400);
    }
    let field = |name: &str| -> std::result::Result<Option<&str>, u16> {
        let mut values = req
            .headers
            .iter()
            .filter(|h| h.name.eq_ignore_ascii_case(name));
        let first = values.next();
        if values.next().is_some() {
            return Err(400);
        }
        first
            .map(|h| std::str::from_utf8(h.value).map_err(|_| 400u16))
            .transpose()
    };
    if req.headers.iter().any(|h| {
        h.name.eq_ignore_ascii_case("origin") || h.name.eq_ignore_ascii_case("sec-fetch-site")
    }) {
        return Err(403);
    }
    let host = field("host")?.ok_or(403u16)?;
    if host != format!("127.0.0.1:{port}") && host != format!("localhost:{port}") {
        return Err(403);
    }
    let auth = field("authorization")?
        .and_then(|s| s.strip_prefix("Bearer "))
        .ok_or(401u16)?;
    let authorized =
        || constant_time_eq::constant_time_eq(auth.as_bytes(), secret.lock().unwrap().as_bytes());
    if !authorized() {
        return Err(401);
    }
    if field("transfer-encoding")?.is_some() || field("expect")?.is_some() {
        return Err(400);
    }
    let len = field("content-length")?
        .unwrap_or("0")
        .parse::<usize>()
        .map_err(|_| 400u16)?;
    if len > LIMIT {
        return Err(413);
    }
    let path = req.path.ok_or(400u16)?;
    let args = match (req.method, path) {
        (Some("GET"), "/v1/projects") if len == 0 => Value::Null,
        (Some("POST"), "/v1/search" | "/v1/read" | "/v1/page") => {
            if !field("content-type")?.is_some_and(|s| {
                s.split(';')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .eq_ignore_ascii_case("application/json")
            }) {
                return Err(415);
            }
            let mut data = vec![0; len];
            reader.read_exact(&mut data).map_err(|_| 400u16)?;
            serde_json::from_slice(&data).map_err(|_| 400u16)?
        }
        _ => return Err(404),
    };
    let result = handle(path, args).unwrap_or_else(Reply::Invalid);
    if !authorized() {
        return Err(401);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn echo(_: &str, args: Value) -> Result<Reply> {
        Ok(Reply::Json(args))
    }

    #[test]
    fn requires_loopback_host_private_token_and_json() {
        let key = generate().unwrap();
        let secret = Arc::new(Mutex::new(key.clone()));
        let request = |host: &str, extra: &str, token: &str, data: &str| {
            let raw = format!(
                "POST /v1/search HTTP/1.1\r\nHost: {host}\r\nAuthorization: Bearer {token}\r\n{extra}\r\n{data}"
            );
            dispatch(raw.as_bytes(), 2048, &secret, &echo).err()
        };
        let host = "127.0.0.1:2048";
        let json = "Content-Type: application/json\r\nContent-Length: 2\r\n";
        assert_eq!(request(host, json, &key, "{}"), None);
        assert_eq!(request("localhost:2048", json, &key, "{}"), None);
        assert_eq!(request("localhost:443", json, &key, "{}"), Some(403));
        assert_eq!(request("example.invalid:2048", json, &key, "{}"), Some(403));
        for field in ["Origin: null", "Sec-Fetch-Site: same-origin"] {
            assert_eq!(
                request(host, &format!("{field}\r\n{json}"), &key, "{}"),
                Some(403)
            );
        }
        assert_eq!(request(host, json, &generate().unwrap(), "{}"), Some(401));
        assert_eq!(
            request(host, "Content-Length: 16385\r\n", &key, ""),
            Some(413)
        );
        assert_eq!(
            request(host, "Content-Type: text/plain\r\n", &key, ""),
            Some(415)
        );
        assert_eq!(
            request(host, "Transfer-Encoding: chunked\r\n", &key, ""),
            Some(400)
        );
        assert_eq!(
            request(host, "Host: localhost:2048\r\n", &key, ""),
            Some(400)
        );
        assert_eq!(request(host, json, &key, "x"), Some(400));
        assert_eq!(request(host, &"x".repeat(17000), &key, ""), Some(431));
    }

    #[test]
    #[ignore = "需要允许应用临时监听本机回环地址"]
    fn both_loopback_sockets_close_and_old_tokens_expire() {
        let key = generate().unwrap();
        let server = Server::bind(0, key.clone(), Arc::new(echo)).unwrap();
        let port = server.port;
        server.activate();
        let get = |addr: &str, headers: &str| {
            let mut socket = TcpStream::connect((addr, port)).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            write!(
                socket,
                "GET /v1/projects HTTP/1.1\r\nHost: localhost:{port}\r\n{headers}\r\n"
            )
            .unwrap();
            let mut result = String::new();
            socket.read_to_string(&mut result).unwrap();
            assert!(!result.to_ascii_lowercase().contains("access-control-"));
            result
                .split_ascii_whitespace()
                .nth(1)
                .unwrap()
                .parse::<u16>()
                .unwrap()
        };
        let headers = format!("Authorization: Bearer {}\r\n", key.as_str());
        assert_eq!(get("127.0.0.1", ""), 401);
        assert_eq!(get("::1", &headers), 200);
        assert_eq!(get("127.0.0.1", &format!("{headers}Origin: null\r\n")), 403);
        *server.token.lock().unwrap() = generate().unwrap();
        assert_eq!(get("127.0.0.1", &headers), 401);
        drop(server);
        assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
        assert!(TcpStream::connect(("::1", port)).is_err());
    }
}
