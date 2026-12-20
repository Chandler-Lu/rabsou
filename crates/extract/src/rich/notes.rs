// SPDX-License-Identifier: AGPL-3.0-only
//! 笔记本按单元，思维导图按主题保留段落位置。
use super::{CanonicalText, Failure, Paragraphs, Result, package};
use quick_xml::events::Event;
use serde_json::Value;

fn append(cell: &mut String, part: &Value) {
    const LIMIT: usize = 64 << 10;
    let mut push = |text: &str| {
        let available = LIMIT - cell.len();
        cell.push_str(&text[..text.floor_char_boundary(available)]);
    };
    if let Some(s) = part.as_str() {
        push(s);
    } else if let Some(lines) = part.as_array() {
        for s in lines.iter().filter_map(Value::as_str) {
            push(s);
        }
    }
}

pub(super) fn notebook(bytes: &[u8], output: &mut Paragraphs) -> Result<()> {
    let json: Value = serde_json::from_slice(bytes).map_err(|_| Failure::Corrupt)?;
    let cells = json["cells"].as_array().ok_or(Failure::Corrupt)?;
    for (i, cell) in cells.iter().enumerate() {
        if output.out.is_partial() {
            break;
        }
        let mut text = String::new();
        append(&mut text, &cell["source"]);
        for item in cell["outputs"].as_array().into_iter().flatten() {
            let value = if item["output_type"] == "stream" {
                &item["text"]
            } else {
                &item["data"]["text/plain"]
            };
            if !value.is_null() && text.len() < 64 << 10 {
                text.push(' ');
                append(&mut text, value);
            }
        }
        output.index = i as u32;
        output.add(&text.replace(['\r', '\n'], " "), 0);
    }
    Ok(())
}

fn topic(node: &Value, output: &mut Paragraphs) {
    if output.out.is_partial() {
        return;
    }
    let mut parts = Vec::new();
    if let Some(title) = node["title"].as_str() {
        parts.push(title);
    }
    if let Some(note) = node["notes"]["plain"]["content"].as_str() {
        parts.push(note);
    }
    parts.extend(
        node["labels"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str),
    );
    output.add(&parts.join(" "), 0);
    if let Some(children) = node["children"].as_object() {
        for group in children.values().filter_map(Value::as_array) {
            for child in group {
                topic(child, output);
            }
        }
    }
}

// 先按起始标签登记主题，父主题的备注可能排在子主题之后。
fn old_map(input: &str, output: &mut Paragraphs) -> Result<()> {
    let mut topics = Vec::new();
    let mut stack = Vec::new();
    let mut tags = Vec::<String>::new();
    let mut field = None;
    package::xml(input, |event| {
        match event {
            Event::Start(tag) => {
                let name = tag.local_name();
                let parent = tags.last().map(String::as_str);
                let name = name.as_ref();
                if name == "topic" {
                    stack.push(topics.len());
                    topics.push(String::new());
                } else if let Some(&index) = stack.last()
                    && matches!(
                        (parent, name),
                        (Some("topic"), "title")
                            | (Some("labels"), "label")
                            | (Some("notes"), "plain")
                            | (Some("html"), "p")
                    )
                {
                    topics[index].push(' ');
                    field = Some(tags.len());
                }
                tags.push(name.to_owned());
            }
            Event::End(tag) => {
                tags.pop();
                if field == Some(tags.len()) {
                    field = None;
                }
                if tag.local_name().as_ref() == "topic" {
                    stack.pop();
                }
            }
            _ if field.is_some() => {
                let text = &mut topics[*stack.last().ok_or(Failure::Corrupt)?];
                match event {
                    Event::Text(s) => text.push_str(&s),
                    Event::CData(s) => text.push_str(&s),
                    Event::GeneralRef(r) => {
                        if let Some(c) = r.resolve_char_ref().map_err(|_| Failure::Corrupt)? {
                            text.push(c);
                        } else {
                            text.push_str(
                                quick_xml::escape::resolve_predefined_entity(&r)
                                    .ok_or(Failure::Corrupt)?,
                            );
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        Ok(())
    })?;
    for text in topics {
        output.add(&text.replace(['\r', '\n'], " "), 0);
    }
    Ok(())
}

pub(super) fn xmind(mut book: package::Book) -> Result<CanonicalText> {
    let mut output = Paragraphs::default();
    if book.contains("content.json") {
        let sheets: Value =
            serde_json::from_str(&book.part("content.json")?).map_err(|_| Failure::Corrupt)?;
        for sheet in sheets.as_array().ok_or(Failure::Corrupt)? {
            topic(&sheet["rootTopic"], &mut output);
        }
    } else {
        old_map(&book.part("content.xml")?, &mut output)?;
    }
    Ok(output.out.finish())
}
