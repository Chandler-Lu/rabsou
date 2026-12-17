// SPDX-License-Identifier: AGPL-3.0-only
//! 模型专用通道。只发固定版本的文件名和续传位置，无应用数据、API 密钥或本地路径。
use crate::Result;
use reqwest::{
    blocking::Response,
    header::{CONTENT_RANGE, RANGE},
    redirect::Policy,
};
use std::time::Duration;

pub const RELEASE_PAGE: &str = "https://github.com/GreatV/oar-ocr/releases/tag/v0.7.0";
const REPO: &str = "https://github.com/GreatV/oar-ocr/releases/download/v0.7.0";
const ERROR: &str = "无法下载模型，请检查网络或从本地导入";
const RANGE_ERROR: &str = "下载服务器返回的文件范围错误，请重试";

fn position(status: u16, range: Option<&str>, offset: u64, total: u64) -> Result<u64> {
    match status {
        200 => Ok(0),
        206 if offset < total
            && range == Some(format!("bytes {offset}-{}/{total}", total - 1).as_str()) =>
        {
            Ok(offset)
        }
        206 => Err(RANGE_ERROR),
        _ => Err(ERROR),
    }
}

pub(crate) fn client_builder(endpoint: &url::Url) -> reqwest::blocking::ClientBuilder {
    crate::network::builder(endpoint)
        .timeout(Duration::from_secs(600))
        .connect_timeout(Duration::from_secs(12))
        .redirect(Policy::custom(|attempt| {
            if attempt.url().scheme() != "https"
                || crate::is_loopback(attempt.url())
                || attempt.previous().len() > 6
            {
                attempt.stop()
            } else {
                attempt.follow()
            }
        }))
}

pub fn model(name: &str, offset: u64, total: u64) -> Result<(u64, Response)> {
    if !matches!(
        name,
        "pp-ocrv6_medium_det.onnx"
            | "pp-ocrv6_medium_rec.onnx"
            | "pp-ocrv6_small_det.onnx"
            | "pp-ocrv6_small_rec.onnx"
            | "ppocrv6_dict.txt"
    ) {
        return Err(ERROR);
    }
    let endpoint = crate::parse(&format!("{REPO}/{name}")).map_err(|_| ERROR)?;
    let client = client_builder(&endpoint).build().map_err(|_| ERROR)?;
    let mut request = client.get(endpoint);
    if offset > 0 {
        request = request.header(RANGE, format!("bytes={offset}-"));
    }
    let response = request.send().map_err(|_| ERROR)?;
    let start = position(
        response.status().as_u16(),
        response
            .headers()
            .get(CONTENT_RANGE)
            .and_then(|v| v.to_str().ok()),
        offset,
        total,
    )?;
    if response
        .content_length()
        .is_some_and(|len| len != total - start)
    {
        return Err(RANGE_ERROR);
    }
    Ok((start, response))
}

#[test]
fn validates_resume_and_accepts_full_restart() {
    assert_eq!(position(206, Some("bytes 20-99/100"), 20, 100), Ok(20));
    assert_eq!(position(200, None, 20, 100), Ok(0));
    assert!(position(206, Some("bytes 10-99/100"), 20, 100).is_err());
    assert!(position(206, None, 20, 100).is_err());
    assert!(position(416, None, 20, 100).is_err());
    assert!(model("../file", 0, 1).is_err());
}
