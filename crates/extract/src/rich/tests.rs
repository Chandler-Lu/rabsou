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

fn odf(body: &str) -> Result<CanonicalText> {
    let content = format!(
        r#"<o:document-content
        xmlns:o="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
        xmlns:t="urn:oasis:names:tc:opendocument:xmlns:text:1.0"
        xmlns:d="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0"
        xmlns:p="urn:oasis:names:tc:opendocument:xmlns:presentation:1.0"
        xmlns:s="urn:oasis:names:tc:opendocument:xmlns:table:1.0">
        <t:p>正文外文字</t:p><o:body>{body}</o:body></o:document-content>"#
    );
    book(Kind::Odf, &[("content.xml", &content)])
}

#[test]
fn odf_text_controls_nested_shapes_and_encryption() {
    let doc = odf(r#"<o:text><t:h t:outline-level="3">第三节</t:h>
        <t:p>甲<t:s t:c="3"/>乙<t:tab/>&amp;&#x6587;<t:line-break/>后文</t:p>
        <t:p>段落<o:annotation><t:p>批注</t:p></o:annotation><d:rect><t:p>图形</t:p></d:rect>正文</t:p>
        <s:table><s:table-row><s:table-cell><t:p>表格</t:p></s:table-cell></s:table-row></s:table>
        </o:text>"#).unwrap();
    assert_eq!(doc.text, "第三节\n甲   乙\t&文\n后文\n图形\n段落正文\n表格");
    assert_eq!(
        doc.loc_at(0),
        Some(Loc::Para {
            index: 0,
            heading: 3
        })
    );
    assert_eq!(
        book(
            Kind::Odf,
            &[(
                "META-INF/manifest.xml",
                "<manifest><encryption-data/></manifest>"
            )]
        ),
        Err(Failure::Password)
    );
    assert_eq!(
        book(Kind::Odf, &[("content.xml", "<!DOCTYPE x><x/>")]),
        Err(Failure::Corrupt)
    );
    assert_eq!(
        odf(r#"<t:p><t:s t:c="4294967295"/></t:p>"#),
        Err(Failure::Unsupported)
    );
}

#[test]
fn odf_repeated_empty_rows_advance_without_expansion() {
    let doc = odf(r#"<o:spreadsheet><s:table s:name="空表"/>
        <s:table s:name="清单&amp;预算">
        <s:table-row s:number-rows-repeated="1000000"><s:table-cell s:number-columns-repeated="9999999"/></s:table-row>
        <s:table-row s:number-rows-repeated="2"><s:covered-table-cell/><s:table-cell s:number-columns-repeated="26"/>
        <s:table-cell s:number-columns-repeated="2"><t:p>费用</t:p></s:table-cell></s:table-row>
        </s:table></o:spreadsheet>"#).unwrap();
    assert_eq!(doc.sheet_names, ["空表", "清单&预算"]);
    assert_eq!(doc.text, "费用\n费用\n费用\n费用");
    for (i, (offset, _)) in doc.text.match_indices("费用").enumerate() {
        assert_eq!(
            doc.loc_at(offset),
            Some(Loc::Cell {
                sheet: 1,
                row: 1_000_000 + i as u32 / 2,
                col: 27 + i as u32 % 2
            })
        );
    }
    assert_eq!(
        odf(
            r#"<o:spreadsheet><s:table><s:table-row><s:table-cell s:number-columns-repeated="4294967295"/><s:table-cell/></s:table-row></s:table></o:spreadsheet>"#
        ),
        Err(Failure::Corrupt)
    );
}

#[test]
fn odf_slide_frames_and_notes() {
    let doc = odf(
        r#"<o:presentation><d:page/><d:page><d:frame/><d:frame><t:p>标题</t:p></d:frame>
        <p:notes><d:frame><t:p>讲解</t:p></d:frame></p:notes></d:page></o:presentation>"#,
    )
    .unwrap();
    assert_eq!(doc.text, "标题\n讲解");
    assert_eq!(
        doc.loc_at(0),
        Some(Loc::Slide {
            slide: 1,
            shape: 1,
            notes: false
        })
    );
    assert_eq!(
        doc.loc_at(7),
        Some(Loc::Slide {
            slide: 1,
            shape: 2,
            notes: true
        })
    );
}

#[test]
fn notebook_skips_media_and_preserves_cell_offsets() {
    let input = serde_json::json!({"cells":[{"source":""},{"source":["代码","示例"],"outputs":[
        {"output_type":"stream","text":"标准输出"},
        {"data":{"text/plain":["文字","结果"],"image/png":"忽略","text/html":"忽略"}},
        {"output_type":"error","traceback":["忽略"]}]},{"source":"兔".repeat(22000)}]});
    let doc = parse(Kind::Ipynb, input.to_string().as_bytes()).unwrap();
    assert_eq!(
        doc.text,
        format!("代码示例 标准输出 文字结果\n{}", "兔".repeat(65536 / 3))
    );
    assert_eq!(
        doc.loc_at(0),
        Some(Loc::Para {
            index: 1,
            heading: 0
        })
    );
}

#[test]
fn xmind_both_containers_follow_topic_order() {
    let zen = r#"[{"rootTopic":{"title":"根","labels":["标签"],"notes":{"plain":{"content":"备注&详情"}},"children":{"attached":[{"title":"子主题"}]}}},{"rootTopic":{"title":"下一张"}}]"#;
    let old = r#"<xmap-content><sheet><topic><title>根</title><children><topics><topic><title>子主题</title></topic></topics></children><notes><plain>备注&amp;详情</plain></notes><labels><label>标签</label></labels></topic></sheet><sheet><topic><title>下一张</title></topic></sheet></xmap-content>"#;
    for (name, data) in [("content.json", zen), ("content.xml", old)] {
        let doc = book(Kind::Xmind, &[(name, data)]).unwrap();
        assert_eq!(doc.text, "根 备注&详情 标签\n子主题\n下一张");
        assert_eq!(
            doc.loc_at(doc.text.find("子主题").unwrap()),
            Some(Loc::Para {
                index: 1,
                heading: 0
            })
        );
    }
}

#[test]
fn truncated_book_and_help_headers_fail_closed() {
    for kind in [Kind::Mobi, Kind::Chm] {
        assert!(parse(kind, b"ITSF").is_err());
    }
}
