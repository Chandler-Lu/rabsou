// SPDX-License-Identifier: AGPL-3.0-only
//! 一次调用只走已确认的地址。测试、找文件、问答和图片转录共用编解码。
use super::{BAD, FAILED, LIMIT, Result};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read};
use url::Url;

const TRUNCATED: &str = "模型回复被截断或未正常结束";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Protocol {
    Chat,
    Responses,
}

impl Protocol {
    pub(crate) fn from_url(url: &Url) -> Self {
        if url.path().trim_end_matches('/').ends_with("/responses") {
            Self::Responses
        } else {
            Self::Chat
        }
    }

    pub(crate) fn request(
        self,
        model: &str,
        instructions: Option<&str>,
        text: &str,
        png_base64: Option<&str>,
    ) -> Value {
        let content = match png_base64 {
            None => json!(text),
            Some(png) => {
                let url = format!("data:image/png;base64,{png}");
                match self {
                    Self::Chat => json!([
                        {"type":"text","text":text},
                        {"type":"image_url","image_url":{"url":url}}
                    ]),
                    Self::Responses => json!([
                        {"type":"input_text","text":text},
                        {"type":"input_image","image_url":url}
                    ]),
                }
            }
        };
        let user = json!({"role":"user","content":content});
        let mut body = json!({"model":model,"stream":true});
        match self {
            Self::Chat => {
                let mut messages = Vec::new();
                if let Some(system) = instructions {
                    messages.push(json!({"role":"system","content":system}));
                }
                messages.push(user);
                body["messages"] = Value::Array(messages);
            }
            Self::Responses => {
                body["input"] = Value::Array(vec![user]);
                body["store"] = Value::Bool(false);
                if let Some(system) = instructions {
                    body["instructions"] = json!(system);
                }
            }
        }
        body
    }

    /// 仅为已知支持采样参数的对话模型降低随机性。未知兼容接口和推理模型沿用服务端默认值。
    pub(crate) fn grounded(self, model: &str, instructions: &str, text: &str) -> Value {
        let mut body = self.request(model, Some(instructions), text, None);
        if ["gpt-4o", "gpt-4.1", "gpt-4-turbo", "gpt-3.5-turbo"]
            .iter()
            .any(|family| {
                model == *family
                    || model
                        .strip_prefix(family)
                        .is_some_and(|s| s.starts_with('-'))
            })
        {
            body["temperature"] = json!(0);
        }
        body
    }

    /// Flash 默认先长时间推理。资料总结只需要从已选段落中提取有出处的事实。
    /// 网关可能在模型名前加入路由前缀，保留请求中的原始名称。
    pub(crate) fn summary(self, model: &str, instructions: &str, text: &str) -> Value {
        let mut body = self.grounded(model, instructions, text);
        let name = model.to_ascii_lowercase();
        if ["deepseek-v4.1-flash", "deepseek-flash"]
            .iter()
            .any(|alias| {
                name.strip_suffix(alias).is_some_and(|prefix| {
                    prefix.is_empty() || prefix.ends_with(['/', '-', ':', '_'])
                })
            })
        {
            match self {
                Self::Responses => body["reasoning"] = json!({"effort": "none"}),
                Self::Chat => body["thinking"] = json!({"type": "disabled"}),
            }
        }
        body
    }

    // 有的兼容服务即使指定 stream 也返回普通 JSON，直接解析同一次请求的结果。
    pub(crate) fn read(
        self,
        reader: impl Read,
        mut emit: impl FnMut(&str) -> Result<()>,
    ) -> Result<()> {
        let mut reader = BufReader::new(reader.take(LIMIT + 1));
        let mut line = String::new();
        let mut total = 0;
        let mut received = String::new();
        let mut streaming = false;
        loop {
            line.clear();
            let n = reader.read_line(&mut line).map_err(|_| FAILED)?;
            total += n as u64;
            if n == 0 || total > LIMIT {
                return Err(BAD);
            }
            if !streaming && line.trim_start().starts_with('{') {
                total += reader.read_to_string(&mut line).map_err(|_| FAILED)? as u64;
                if total > LIMIT {
                    return Err(BAD);
                }
                let reply: Value = serde_json::from_str(&line).map_err(|_| BAD)?;
                let text = match self {
                    Self::Chat => chat_text(&reply, "message")?.ok_or(BAD)?.to_owned(),
                    Self::Responses => response_text(&reply)?,
                };
                if text.trim().is_empty() {
                    return Err(BAD);
                }
                return emit(&text);
            }
            let Some(data) = line.trim().strip_prefix("data:").map(str::trim) else {
                continue;
            };
            streaming = true;
            if self == Self::Chat && data == "[DONE]" {
                break;
            }
            let part: Value = serde_json::from_str(data).map_err(|_| BAD)?;
            if !part["error"].is_null() {
                return Err(BAD);
            }
            let delta = match self {
                Self::Chat => chat_text(&part, "delta")?,
                Self::Responses => match part["type"].as_str().ok_or(BAD)? {
                    "response.output_text.delta" => Some(part["delta"].as_str().ok_or(BAD)?),
                    "response.completed" => {
                        let final_text = response_text(&part["response"])?;
                        // 结束事件通常带有全文，不能再显示一遍。若丢过片段则拒收。
                        if received.is_empty() {
                            received = final_text;
                            if !received.is_empty() {
                                emit(&received)?;
                            }
                        } else if !final_text.is_empty() && received != final_text {
                            return Err(TRUNCATED);
                        }
                        break;
                    }
                    "response.failed"
                    | "response.incomplete"
                    | "response.cancelled"
                    | "response.refusal.delta"
                    | "response.refusal.done"
                    | "error" => return Err(TRUNCATED),
                    _ => None,
                },
            };
            if let Some(text) = delta {
                received.push_str(text);
                emit(text)?;
            }
        }
        if received.trim().is_empty() {
            Err(BAD)
        } else {
            Ok(())
        }
    }
}

fn chat_text<'a>(part: &'a Value, field: &str) -> Result<Option<&'a str>> {
    let choice = &part["choices"][0];
    if !part["error"].is_null()
        || !choice[field]["refusal"].is_null()
        || (!choice["finish_reason"].is_null() && choice["finish_reason"] != "stop")
    {
        return Err(TRUNCATED);
    }
    Ok(choice[field]["content"].as_str())
}

fn response_text(reply: &Value) -> Result<String> {
    if !reply.is_object()
        || !reply["error"].is_null()
        || !reply["incomplete_details"].is_null()
        || (!reply["status"].is_null() && reply["status"] != "completed")
    {
        return Err(TRUNCATED);
    }
    let mut text = String::new();
    if !reply["output"].is_null() && !reply["output"].is_array() {
        return Err(BAD);
    }
    for item in reply["output"].as_array().into_iter().flatten() {
        if item["type"] != "message" || (!item["role"].is_null() && item["role"] != "assistant") {
            continue;
        }
        if !item["status"].is_null() && item["status"] != "completed" {
            return Err(TRUNCATED);
        }
        for part in item["content"].as_array().ok_or(BAD)? {
            match part["type"].as_str() {
                Some("output_text") => text.push_str(part["text"].as_str().ok_or(BAD)?),
                Some("refusal") => return Err(TRUNCATED),
                _ => {}
            }
        }
    }
    Ok(text)
}
