// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use std::io::Write;

fn parse(kind: Kind, data: &[u8]) -> Result<CanonicalText> {
    let mut file = tempfile::NamedTempFile::new().unwrap();
    file.write_all(data).unwrap();
    let result = read(Source::Path(file.path()), kind);
    assert_eq!(
        result,
        read(
            Source::Bytes {
                name: "包内成员",
                data: data.to_vec()
            },
            kind
        )
    );
    result
}

#[test]
fn html_entities_inline_words_headers_and_script() {
    let html = "<h2>标题</h2><style>不索引</style><p>高温<b>电解</b>液 &amp; 性能</p><script>if (x<3) {隐藏}</script><p>正文</p>";
    let doc = parse(Kind::Html, html.as_bytes()).unwrap();
    assert_eq!(doc.text, "标题\n高温电解液 & 性能\n正文");
    assert_eq!(
        doc.loc_at(0),
        Some(Loc::Para {
            index: 0,
            heading: 2
        })
    );
    let (bytes, _, _) = encoding_rs::GBK.encode(html);
    assert_eq!(parse(Kind::Html, &bytes).unwrap(), doc);
}

#[test]
fn rtf_ansi_groups_unicode_fallback_and_surrogates() {
    let data = br#"{\rtf1\ansi\ansicpg936{\fonttbl ignored}{\*\generator ignored}{\pict\bin3 }{}}
\'d6\'d0\'ce\'c4{\b bold}\par\uc1\u27979?\u-29739?\u-10179?\u-8704?{\v private}\{ok\}}"#;
    let doc = parse(Kind::Rtf, data).unwrap();
    assert_eq!(doc.text, "中文bold\n测试😀{ok}");
    assert!(parse(Kind::Rtf, br"{\rtf1\bin500 bad}").is_err());
    assert!(parse(Kind::Rtf, br"{\rtf1\uc-1 bad}").is_err());
}

#[test]
fn mime_decodes_header_html_and_skips_attachments() {
    let data = concat!(
        "Subject: =?UTF-8?B?5Lit5paH?=\r\nMIME-Version: 1.0\r\n",
        "Content-Type: multipart/mixed; boundary=example\r\n\r\n--example\r\n",
        "Content-Type: text/html; charset=utf-8\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n",
        "<p>=E4=B8=AD=E6=96=87</p><script>hidden</script>\r\n",
        "--example\r\nContent-Disposition: attachment; filename=hidden.txt\r\n",
        "Content-Type: text/plain\r\n\r\nhidden\r\n--example--\r\n"
    );
    let doc = parse(Kind::Eml, data.as_bytes()).unwrap();
    assert_eq!(doc.text, "中文\n中文");
}

fn book(kind: Kind, parts: &[(&str, &str)]) -> Result<CanonicalText> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for &(name, value) in parts {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(value.as_bytes()).unwrap();
    }
    parse(kind, &zip.finish().unwrap().into_inner())
}

#[test]
fn epub_obeys_spine_ignores_external_resources_and_marks_missing_chapter() {
    let doc=book(Kind::Epub,&[
        ("META-INF/container.xml",r#"<container><rootfile full-path="OPS/book.opf"/></container>"#),
        ("OPS/book.opf",r#"<package><manifest>
        <item id="a" href="a.xhtml" media-type="application/xhtml+xml"/>
        <item id="b" href="b%20c.xhtml" media-type="application/xhtml+xml"/>
        <item id="c" href="https://example.invalid" media-type="text/html"/>
        </manifest><spine><itemref idref="b"/><itemref idref="a"/><itemref idref="c"/></spine></package>"#),
        ("OPS/a.xhtml","<p>下篇</p>"),("OPS/b c.xhtml","<h1>上篇</h1>"),
    ]).unwrap();
    assert_eq!(doc.text, "上篇\n下篇");
    assert!(doc.partial);
}

#[test]
fn ofd_reads_page_text_and_rejects_dtd() {
    let name = "Doc_0/Pages/Page_0/Content.xml";
    let doc=book(Kind::Ofd,&[(name,"<ofd:TextObject><ofd:TextCode>兔搜&amp;&#x6587;</ofd:TextCode><ofd:TextCode>本</ofd:TextCode></ofd:TextObject>")]).unwrap();
    assert_eq!(doc.text, "兔搜&文本");
    assert_eq!(doc.loc_at(0), Some(Loc::Whole));
    assert!(book(Kind::Ofd, &[(name, "<!DOCTYPE x><x/>")]).is_err());
}
