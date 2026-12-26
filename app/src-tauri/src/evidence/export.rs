// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::backup::{on_main, picker};
use std::io::{Seek, Write};

const CONTENT: &str = r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/></Types>"#;
const ROOT: &str = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
const RELS: &str = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#;
const STYLES: &str = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:rPr><w:sz w:val="22"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Title"><w:name w:val="Title"/><w:basedOn w:val="Normal"/><w:rPr><w:b/><w:sz w:val="36"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Quote"><w:name w:val="Quote"/><w:basedOn w:val="Normal"/><w:pPr><w:pBdr><w:left w:val="single" w:sz="16" w:space="9" w:color="609381"/></w:pBdr><w:spacing w:before="280" w:after="100"/><w:ind w:left="260"/></w:pPr></w:style>
<w:style w:type="paragraph" w:styleId="Source"><w:name w:val="Source"/><w:basedOn w:val="Normal"/><w:rPr><w:color w:val="666666"/><w:sz w:val="18"/></w:rPr></w:style></w:styles>"#;

#[derive(Deserialize)]
pub struct Paragraph {
    style: String,
    text: String,
}

fn docx(out: impl Write + Seek, lines: &[Paragraph]) -> std::io::Result<()> {
    let mut zip = zip::ZipWriter::new(out);
    let mut doc = String::from(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>"#,
    );
    for p in lines {
        let style = match p.style.as_str() {
            "Title" | "Source" | "Quote" => p.style.as_str(),
            _ => "Normal",
        };
        doc.push_str(&format!(
            r#"<w:p><w:pPr><w:pStyle w:val="{style}"/></w:pPr><w:r>"#
        ));
        for (i, line) in p.text.split('\n').enumerate() {
            if i != 0 {
                doc.push_str("<w:br/>")
            }
            doc.push_str(r#"<w:t xml:space="preserve">"#);
            let safe = line.replace(
                |c: char| (c < ' ' && c != '\t') || matches!(c, '\u{fffe}' | '\u{ffff}'),
                " ",
            );
            doc.push_str(&quick_xml::escape::escape(&safe));
            doc.push_str("</w:t>");
        }
        doc.push_str("</w:r></w:p>");
    }
    doc.push_str("<w:sectPr/></w:body></w:document>");
    for (name, data) in [
        ("[Content_Types].xml", CONTENT),
        ("_rels/.rels", ROOT),
        ("word/_rels/document.xml.rels", RELS),
        ("word/styles.xml", STYLES),
        ("word/document.xml", &doc),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default())?;
        zip.write_all(data.as_bytes())?;
    }
    zip.finish()?;
    Ok(())
}

#[derive(Deserialize)]
#[serde(tag = "format", content = "body")]
pub enum Output {
    #[serde(rename = "md")]
    Markdown(String),
    #[serde(rename = "docx")]
    Docx(Vec<Paragraph>),
}

#[tauri::command]
pub async fn evidence_export(app: AppHandle, generation: u64, output: Output) -> Result<bool> {
    session(&app, generation)?;
    let (ext, name) = match output {
        Output::Markdown(_) => ("md", "证据包.md"),
        Output::Docx(_) => ("docx", "证据包.docx"),
    };
    let Some(mut path) = on_main(&app, move |_| picker::choose(Some(name)))? else {
        return Ok(false);
    };
    if path.extension().is_none() {
        path.set_extension(ext);
        if path.exists() {
            return Err("文件已存在，请重新选择文件名");
        }
    }
    if !path
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case(ext))
    {
        return Err("文件扩展名与导出格式不符");
    }
    tauri::async_runtime::spawn_blocking(move || {
        session(&app, generation)?;
        const ERROR: &str = "无法导出结果";
        let mut file =
            tempfile::NamedTempFile::new_in(path.parent().ok_or(ERROR)?).map_err(|_| ERROR)?;
        match output {
            Output::Markdown(text) => file.write_all(text.as_bytes()),
            Output::Docx(lines) => docx(&mut file, &lines),
        }
        .map_err(|_| ERROR)?;
        file.persist(&path).map_err(|_| ERROR)?;
        Ok(true)
    })
    .await
    .map_err(|_| FAILED)?
}

#[test]
fn five_parts_escaped_quote_and_source() {
    use std::io::{Cursor, Read};
    let mut out = Cursor::new(Vec::new());
    let lines = [
        ("Title", "证据包"),
        ("Quote", "中文 <测试> & 😀\n第二行"),
        ("Source", "资料 · 第 2 页 · 摘录于 2026-01-01"),
        ("Normal", "备注\u{0}已变化"),
    ]
    .map(|(style, text)| Paragraph {
        style: style.into(),
        text: text.into(),
    });
    docx(&mut out, &lines).unwrap();
    let mut zip = zip::ZipArchive::new(&mut out).unwrap();
    assert_eq!(zip.len(), 5);
    for i in 0..zip.len() {
        let mut part = zip.by_index(i).unwrap();
        let mut xml = String::new();
        part.read_to_string(&mut xml).unwrap();
        if part.name().unwrap() == "word/document.xml" {
            assert!(xml.contains("中文 &lt;测试&gt; &amp; 😀"));
            assert!(!xml.contains('\0'));
            assert!(xml.contains("<w:br/>"));
        }
        let mut reader = quick_xml::Reader::from_str(&xml);
        while !matches!(reader.read_event().unwrap(), quick_xml::events::Event::Eof) {}
    }
    if let Some(dir) = std::env::var_os("RABSOU_DOCX_TEST_DIR") {
        std::fs::File::create_new(std::path::Path::new(&dir).join("sample.docx"))
            .unwrap()
            .write_all(out.get_ref())
            .unwrap();
    }
}
