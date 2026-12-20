// SPDX-License-Identifier: AGPL-3.0-only
//! 网页、邮件和电子书统一按可见段落定位。附件、脚本、宏、外部资源都不执行或加载。
mod chm;
mod kindle;
mod notes;
mod odf;
mod package;
mod rtf;
use crate::Source;
use crate::{Failure, Kind, plain};
use html5ever::tokenizer::{
    BufferQueue, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, states::RawKind,
};
use mail_parser::{MessageParser, PartType};
use std::{
    cell::RefCell,
    io::{Read, Seek},
};
use text::{CanonicalText, Loc, MAX_TEXT_BYTES, TextBuilder};

type Result<T> = std::result::Result<T, Failure>;

#[derive(Default)]
struct Paragraphs {
    out: TextBuilder,
    index: u32,
}
impl Paragraphs {
    fn add(&mut self, value: &str, heading: u8) {
        if value.trim().is_empty() || self.out.is_partial() {
            return;
        }
        self.out.boundary();
        self.out.push(
            Loc::Para {
                index: self.index,
                heading,
            },
            value.trim(),
        );
        self.index += 1;
    }

    fn html(&mut self, source: &str) {
        let sink = Html(RefCell::new(Block {
            out: self,
            heading: 0,
            hidden: 0,
            space: false,
            text: String::new(),
        }));
        let input = BufferQueue::default();
        input.push_back(source.into());
        let tokenizer = Tokenizer::new(sink, Default::default());
        let _ = tokenizer.feed(&input);
        tokenizer.end();
        tokenizer.sink.0.borrow_mut().finish();
    }
}

struct Block<'a> {
    out: &'a mut Paragraphs,
    heading: u8,
    hidden: usize,
    space: bool,
    text: String,
}
impl Block<'_> {
    fn finish(&mut self) {
        self.out.add(&self.text, self.heading);
        self.text.clear();
        self.space = false;
    }
}
struct Html<'a>(RefCell<Block<'a>>);
impl TokenSink for Html<'_> {
    type Handle = ();
    fn process_token(&self, token: Token, _: u64) -> TokenSinkResult<()> {
        let mut block = self.0.borrow_mut();
        match token {
            Token::CharacterTokens(value) if block.hidden == 0 => {
                for c in value.chars() {
                    if c.is_ascii_whitespace() {
                        block.space = !block.text.is_empty();
                    } else {
                        if block.space {
                            block.text.push(' ');
                            block.space = false
                        }
                        block.text.push(c);
                    }
                }
            }
            Token::TagToken(tag) => {
                let name = tag.name.as_ref();
                let start = tag.kind == TagKind::StartTag;
                if matches!(
                    name,
                    "script" | "style" | "noscript" | "template" | "iframe"
                ) {
                    if start && !tag.self_closing {
                        block.hidden += 1;
                        if name != "template" {
                            return TokenSinkResult::RawData(if name == "script" {
                                RawKind::ScriptData
                            } else {
                                RawKind::Rawtext
                            });
                        }
                    } else if !start {
                        block.hidden = block.hidden.saturating_sub(1)
                    }
                } else if block.hidden == 0 {
                    match name {
                        "p" | "div" | "hr" | "br" | "li" | "td" | "th" | "tr" | "section"
                        | "article" | "header" | "footer" | "pre" | "blockquote" | "figcaption"
                        | "dt" | "dd" | "body" => block.finish(),
                        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "title" => {
                            block.finish();
                            block.heading = if !start {
                                0
                            } else if name == "title" {
                                1
                            } else {
                                name.as_bytes()[1] - b'0'
                            };
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        TokenSinkResult::Continue
    }
}

fn email(bytes: &[u8], out: &mut Paragraphs) -> Result<()> {
    let message = MessageParser::default()
        .parse(bytes)
        .ok_or(Failure::Corrupt)?;
    if let Some(subject) = message.subject() {
        out.add(subject, 1)
    }
    // MIME 的替代版本只取一次。没有纯文本时按网页规则处理 HTML 正文。
    let parts = if message.text_body.is_empty() {
        &message.html_body
    } else {
        &message.text_body
    };
    for id in parts {
        let part = message.parts.get(*id as usize).ok_or(Failure::Corrupt)?;
        match &part.body {
            PartType::Text(value) => {
                for line in value.lines() {
                    out.add(line, 0)
                }
            }
            PartType::Html(value) => out.html(value),
            _ => {}
        }
    }
    Ok(())
}

pub(super) fn read(source: Source<'_>, kind: Kind) -> Result<CanonicalText> {
    if matches!(kind, Kind::Xmind | Kind::Ofd | Kind::Epub | Kind::Odf) {
        return package::read(source.reader()?, kind);
    }
    let limit = if kind == Kind::Mobi {
        128 << 20
    } else {
        MAX_TEXT_BYTES
    };
    let bytes = source.prefix(limit)?;
    if bytes.len() > limit {
        return Err(Failure::Unsupported);
    }
    let mut output = Paragraphs::default();
    match kind {
        Kind::Ipynb => notes::notebook(&bytes, &mut output)?,
        Kind::Mobi => kindle::read(&bytes, &mut output)?,
        Kind::Chm => chm::read(&bytes, &mut output)?,
        Kind::Html => output.html(&plain::decode(&bytes, false)?),
        Kind::Eml => email(&bytes, &mut output)?,
        Kind::Rtf => rtf::read(&bytes, &mut output)?,
        _ => return Err(Failure::Unsupported),
    }
    Ok(output.out.finish())
}

#[cfg(test)]
mod tests;
