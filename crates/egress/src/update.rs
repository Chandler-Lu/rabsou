// SPDX-License-Identifier: AGPL-3.0-only
//! 手动检查和用户开启的定时检查共用 GitHub 正式发布标签，版本比较在本机完成。
use crate::{Response, Result, parse, send};
use reqwest::blocking::{Client, Request};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::time::Duration;

const LATEST: &str = "https://api.github.com/repos/Chandler-Lu/rabsou/releases/latest";
const FAILED: &str = "无法获取 GitHub 发布信息";
const INVALID: &str = "无法识别发布版本号";

#[derive(Deserialize)]
struct Release {
    tag_name: String,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum Update {
    Available { tag: String },
    Current,
    Unpublished,
}

fn request() -> Result<(Client, Request)> {
    let endpoint = parse(LATEST)?;
    let client = send::client_builder(&endpoint)
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|_| FAILED)?;
    let request = client
        .get(endpoint)
        .header("User-Agent", "RabSou")
        .header("Accept", "application/vnd.github+json")
        .build()
        .map_err(|_| FAILED)?;
    Ok((client, request))
}

pub fn check(current: &str) -> Result<Update> {
    let (client, request) = request()?;
    let response = send::execute_bounded(client, request, 1024 * 1024)?;
    compare(current, response)
}

fn compare(current: &str, response: Response) -> Result<Update> {
    match response.status {
        200 => {}
        404 => return Ok(Update::Unpublished),
        _ => return Err(FAILED),
    }
    let Release { tag_name } = serde_json::from_slice(&response.bytes).map_err(|_| INVALID)?;
    let raw = tag_name.strip_prefix(['v', 'V']).unwrap_or(&tag_name);
    // 仓库沿用 v0.2 这样的两段标签，应用版本为 0.2.0。
    let latest = if raw.matches('.').count() == 1 {
        Version::parse(&format!("{raw}.0"))
    } else {
        Version::parse(raw)
    }
    .map_err(|_| INVALID)?;
    let installed = Version::parse(current).map_err(|_| INVALID)?;
    if latest.cmp_precedence(&installed).is_gt() {
        Ok(Update::Available { tag: tag_name })
    } else {
        Ok(Update::Current)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_get_has_no_body_credentials_or_local_version() {
        let (_, request) = request().unwrap();
        assert_eq!(request.method(), reqwest::Method::GET);
        assert_eq!(request.url().as_str(), LATEST);
        assert!(request.body().is_none());
        assert_eq!(request.headers().len(), 2);
        assert_eq!(request.headers()["User-Agent"], "RabSou");
    }

    #[test]
    fn compares_short_and_full_tags_by_precedence() {
        let release = |tag: &str| Response {
            status: 200,
            bytes: serde_json::to_vec(&serde_json::json!({"tag_name": tag, "assets": []})).unwrap(),
        };
        for tag in ["v0.2", "0.2.0", "v0.1.9", "0.2.0+build", "v0.2.0-rc.1"] {
            assert_eq!(compare("0.2.0", release(tag)), Ok(Update::Current));
        }
        for tag in ["v0.10", "0.2.1", "v1.0.0"] {
            assert_eq!(
                compare("0.2.0", release(tag)),
                Ok(Update::Available { tag: tag.into() })
            );
        }
        for tag in ["", "latest", "v0.2/other", "v1.2.3.4"] {
            assert!(compare("0.2.0", release(tag)).is_err());
        }
    }

    #[test]
    fn distinguishes_missing_release_from_errors() {
        let reply = |status| {
            compare(
                "0.2.0",
                Response {
                    status,
                    bytes: b"{}".to_vec(),
                },
            )
        };
        assert_eq!(reply(404), Ok(Update::Unpublished));
        for status in [200, 302, 403, 429, 500] {
            assert!(reply(status).is_err());
        }
    }
}
