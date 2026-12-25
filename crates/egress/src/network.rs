// SPDX-License-Identifier: AGPL-3.0-only
//! 应用内的外发和下载共用路由选择，内容授权和下载校验仍各自执行。
use reqwest::blocking::{Client, ClientBuilder};
use std::sync::atomic::{AtomicBool, Ordering};
use url::Url;

static SYSTEM_PROXY: AtomicBool = AtomicBool::new(false);

/// 仅在启动或设置成功落盘后更新。已开始的请求沿用原来的连接。
pub fn set_system_proxy(enabled: bool) {
    SYSTEM_PROXY.store(enabled, Ordering::Relaxed);
}

fn use_system_proxy(enabled: bool, endpoint: &Url) -> bool {
    enabled && !crate::is_loopback(endpoint)
}

pub(crate) fn builder(endpoint: &Url) -> ClientBuilder {
    let client = Client::builder();
    if use_system_proxy(SYSTEM_PROXY.load(Ordering::Relaxed), endpoint) {
        // reqwest 的 system-proxy 功能由新客户端读取系统设置和代理环境变量。
        client
    } else {
        // 显式禁止环境变量代理，尤其不能把获准本机处理的内容交给代理。
        client.no_proxy()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_and_download_destinations_share_the_same_switch() {
        for raw in [
            "https://api.example.test/v1/chat/completions",
            "https://api.example.test/v1/responses",
            "https://api.example.test/v1/embeddings",
            "https://api.example.test/v1/models",
            "http://192.168.1.2/ocr",
            crate::service::BAIDU,
            crate::service::TENCENT,
            crate::service::DEEPSEEK,
            crate::service::OCR_SPACE,
            crate::service::MINERU,
            crate::service::UNI,
            "https://mineru.oss-cn-shanghai.aliyuncs.com/upload",
            "https://cdn-mineru.openxlab.org.cn/result",
            crate::download::RELEASE_PAGE,
            "https://release-assets.githubusercontent.com/asset",
        ] {
            let url = crate::parse(raw).unwrap();
            assert!(!use_system_proxy(false, &url));
            assert!(use_system_proxy(true, &url));
        }
    }

    #[test]
    fn local_requests_are_never_proxied() {
        for host in ["localhost", "127.0.0.1", "127.9.8.7", "[::1]"] {
            let url = crate::parse(&format!("http://{host}:5000/v1")).unwrap();
            assert!(!use_system_proxy(true, &url));
        }
    }

    // 只向测试子进程注入模拟代理。拦截解析请求并立即失败，不访问 DNS 或真实服务。
    #[derive(Default)]
    struct Probe(std::sync::Mutex<Vec<String>>);

    impl reqwest::dns::Resolve for Probe {
        fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
            self.0.lock().unwrap().push(name.as_str().to_owned());
            Box::pin(async { Err(std::io::Error::other("已记录连接目标").into()) })
        }
    }

    fn check_route(build: fn(&Url) -> ClientBuilder, address: &str, expected: &str) {
        let endpoint = crate::parse(address).unwrap();
        let probe = std::sync::Arc::new(Probe::default());
        let client = build(&endpoint)
            .dns_resolver(probe.clone())
            .build()
            .unwrap();
        assert!(client.get(endpoint).send().is_err());
        let hosts = probe.0.lock().unwrap();
        assert!(!hosts.is_empty() && hosts.iter().all(|h| h == expected));
    }

    #[test]
    fn http_clients_follow_the_saved_switch() {
        const CHILD: &str = "RABSOU_PROXY_TEST_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "network::tests::http_clients_follow_the_saved_switch",
                ])
                .env(CHILD, "1")
                .env_remove("REQUEST_METHOD")
                .env("HTTP_PROXY", "http://http.proxy.test:8080")
                .env("HTTPS_PROXY", "http://https.proxy.test:8080")
                .env("NO_PROXY", "bypass.test")
                .output()
                .unwrap();
            let report = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && report.contains("1 passed"),
                "{report}"
            );
            return;
        }
        use crate::{download::client_builder as model, send::client_builder as api};
        let endpoint = "https://model.test/v1/models";
        check_route(api, endpoint, "model.test");
        set_system_proxy(true);
        check_route(api, endpoint, "https.proxy.test");
        check_route(api, "http://ocr.test/page", "http.proxy.test");
        check_route(api, "http://localhost/ocr", "localhost");
        check_route(api, "https://bypass.test/api", "bypass.test");
        check_route(model, crate::download::RELEASE_PAGE, "https.proxy.test");
        set_system_proxy(false);
        check_route(api, endpoint, "model.test");
        check_route(model, crate::download::RELEASE_PAGE, "github.com");
    }
}
