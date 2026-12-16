// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use regex::Regex;
use regex_syntax::hir::{ClassUnicode, ClassUnicodeRange};
use unicode_normalization::{UnicodeNormalization, is_nfc};

fn pdf(page: u32, char_start: u32) -> Loc {
    Loc::Pdf { page, char_start }
}

fn canonical(input: &str) -> String {
    let mut builder = TextBuilder::default();
    builder.push(Loc::Whole, input);
    builder.finish().text
}

fn indexed(input: &str) -> String {
    index_text(input).into_iter().collect()
}

#[test]
fn removes_forbidden_and_invisible_characters() {
    let raw = "\u{feff}零\0\u{200b}\u{200c}\u{200d}\u{2060}宽\u{ad}\r\n字\x0c符";
    assert_eq!(canonical(raw), "零宽字符");
    assert_eq!(canonical("AbＣ３①\t　 "), "AbＣ３①\t　 ");
}

#[test]
fn blank_fragments_have_no_spans_or_separators() {
    assert_eq!(
        CanonicalText::from_lines("\n\r\n\0\x0c\u{feff}"),
        CanonicalText::default()
    );
}

#[test]
fn hard_boundaries_preserve_source_line_numbers() {
    let doc = CanonicalText::from_lines("\n甲\r\n\r\n乙\r丙\x0c丁\n");
    assert_eq!(doc.text, "甲\n乙\n丙\n丁");
    for (start, line) in [(0, 1), (4, 3), (8, 4), (12, 5)] {
        assert_eq!(doc.loc_at(start), Some(Loc::Line { line }));
    }
    assert_eq!(doc.loc_at(3), Some(Loc::Whole));
    assert_eq!(doc.loc_at(1), None);
    assert_eq!(doc.loc_at(doc.text.len()), None);
}

#[test]
fn merges_wrapped_fragments_but_not_paragraphs() {
    let mut b = TextBuilder::default();
    let heading = Loc::Para {
        index: 0,
        heading: 2,
    };
    let para = Loc::Para {
        index: 1,
        heading: 0,
    };
    b.push(heading, "智慧水\r\n务");
    b.push(heading, "平台");
    b.boundary();
    b.boundary();
    b.push(para, "说明");
    let doc = b.finish();
    assert_eq!(doc.text, "智慧水务平台\n说明");
    assert_eq!(
        doc.spans,
        [
            Span {
                start: 0,
                loc: heading
            },
            Span {
                start: 18,
                loc: Loc::Whole
            },
            Span {
                start: 19,
                loc: para
            },
        ]
    );
}

#[test]
fn nfc_works_across_chunks_including_hangul_and_blocked_marks() {
    for s in [
        "Cafe\u{301}",
        "A\u{301}\u{30a}",
        "a\u{315}\u{300}",
        "\u{1100}\u{1161}\u{11a8}",
        "\u{315}\u{300}",
    ] {
        let mut builder = TextBuilder::default();
        for c in s.chars() {
            builder.push(Loc::Whole, &c.to_string());
        }
        let doc = builder.finish();
        assert!(is_nfc(&doc.text));
        assert_eq!(doc.text, s.nfc().collect::<String>());
    }
    assert_eq!(canonical("e\u{200b}\u{301}"), "é");
    assert_eq!(CanonicalText::from_lines("e\n\u{301}").text, "e\n\u{301}");
}

#[test]
fn converts_kangxi_radicals_compatibility_ideographs_and_ligatures() {
    assert_eq!(canonical("⼯豈\u{2f800}ﬀﬁﬂﬃﬄﬅﬆ"), "工豈丽fffiflffifflstst");
    let kangxi: String = ('\u{2f00}'..='\u{2fd5}').collect();
    assert_eq!(canonical(&kangxi), kangxi.nfkc().collect::<String>());
}

#[test]
fn handles_every_supplementary_radical_and_preserves_unassigned_points() {
    for c in '\u{2e80}'..='\u{2eff}' {
        let output = canonical(&c.to_string());
        let assigned = c <= '\u{2ef3}' && c != '\u{2e9a}';
        assert_eq!(output.chars().count(), 1);
        assert_eq!(output != c.to_string(), assigned, "U+{:04X}", c as u32);
    }
    assert_eq!(canonical("⺀⺁⺠⻅⻓⻔⻯⻰⻳"), "丶厂民见长门竜龙龟");
}

#[test]
fn pdf_spans_follow_source_indices_across_deletions_expansions_and_pages() {
    let mut b = TextBuilder::default();
    b.push(pdf(2, 7), "兔😀\u{200b}ﬃ");
    b.push(pdf(2, 12), "搜");
    b.push(pdf(3, 0), "éx");
    let doc = b.finish();
    assert_eq!(doc.text, "兔😀ffi搜éx");
    let positions = [
        pdf(2, 7),
        pdf(2, 8),
        pdf(2, 10),
        pdf(2, 10),
        pdf(2, 10),
        pdf(2, 12),
        pdf(3, 0),
        pdf(3, 1),
    ];
    for ((byte, _), loc) in doc.text.char_indices().zip(positions) {
        assert_eq!(doc.loc_at(byte), Some(loc));
    }
    let starts: Vec<_> = doc.spans.iter().map(|s| s.start).collect();
    assert_eq!(starts, [0, 7, 8, 9, 10, 13]);
}

#[test]
fn pdf_nfc_tracks_combined_and_reordered_characters() {
    let mut b = TextBuilder::default();
    b.push(pdf(0, 2), "e");
    b.push(pdf(0, 3), "\u{301}b\u{315}\u{300}X");
    let doc = b.finish();
    assert_eq!(doc.text, "éb\u{300}\u{315}X");
    let positions: Vec<_> = doc
        .text
        .char_indices()
        .map(|(i, _)| doc.loc_at(i).unwrap())
        .collect();
    assert_eq!(
        positions,
        [pdf(0, 2), pdf(0, 4), pdf(0, 6), pdf(0, 5), pdf(0, 7)]
    );
}

#[test]
fn sheet_names_and_other_locations_round_trip() {
    let mut b = TextBuilder::with_sheets(vec!["概览".into(), "清单".into()]);
    let cell = Loc::Cell {
        sheet: 1,
        row: 6,
        col: 1,
    };
    let slide = Loc::Slide {
        slide: 2,
        shape: 3,
        notes: true,
    };
    let ocr = Loc::Ocr {
        page: 7,
        box_index: 0,
    };
    for loc in [cell, slide, ocr, Loc::Whole] {
        b.push(loc, "x");
        b.boundary();
    }
    let doc = b.finish();
    assert_eq!(doc.sheet_names[1], "清单");
    assert_eq!(doc.text, "x\nx\nx\nx");
    assert_eq!(doc.loc_at(0), Some(cell));
    assert_eq!(doc.loc_at(2), Some(slide));
    assert_eq!(doc.loc_at(4), Some(ocr));
    assert_eq!(doc.loc_at(6), Some(Loc::Whole));
}

#[test]
fn fullwidth_ascii_is_folded_only_for_indexing() {
    for ascii in '!'..='~' {
        let full = char::from_u32(ascii as u32 + 0xfee0).unwrap();
        assert_eq!(halfwidth(full), ascii);
        assert_eq!(fold(full), fold(ascii));
        assert_eq!(canonical(&full.to_string()), full.to_string());
    }
    assert_eq!(indexed("Ａb３（ＳſK）"), "AB3(SSK)");
    assert_eq!(indexed("ßẞ"), "ßß");
}

#[test]
fn whitespace_depends_on_both_neighbors() {
    assert_eq!(
        indexed("  使用 \t Kubernetes　部署  "),
        "使用KUBERNETES部署"
    );
    assert_eq!(indexed(" a\t \u{a0}b  \n　 C "), "A B\nC");
    assert_eq!(indexed("か  な、 x 한 글"), "かな、X 한 글");
    assert_eq!(indexed("a  𠀀 b"), "A𠀀B");
    assert_eq!(indexed("水\n务"), "水\n务");
    assert_eq!(indexed(" \t　"), "");
}

#[test]
fn trigrams_deduplicate_and_pad_by_scalar_not_byte() {
    assert_eq!(trigrams("").count(), 0);
    assert_eq!(trigrams("兔").collect::<Vec<_>>(), [['兔', '\0', '\0']]);
    assert_eq!(
        trigrams("😀搜").collect::<Vec<_>>(),
        [['😀', '搜', '\0'], ['搜', '\0', '\0']]
    );
    assert_eq!(
        trigrams("aＡaa").collect::<Vec<_>>(),
        [['A', 'A', 'A'], ['A', 'A', '\0'], ['A', '\0', '\0']]
    );
    assert_eq!(trigrams("aＡaa").count(), 3);
}

#[test]
fn simple_fold_matches_regex_for_every_unicode_scalar() {
    // 用真实的 (?i) 对每个标量值检查等价类覆盖范围，另逐类核对代表字符。
    let mapped: String = (char::MIN..=char::MAX)
        .filter(|&c| simple_fold(c) != c)
        .collect();
    let regex = Regex::new(&format!("(?i)[{}]", regex::escape(&mapped))).unwrap();
    let mut checked = 0;
    let mut changed = 0;
    for c in char::MIN..=char::MAX {
        let mut class = ClassUnicode::new([ClassUnicodeRange::new(c, c)]);
        class.try_case_fold_simple().unwrap();
        let representative = simple_fold(c);
        let multiple = class.ranges().len() > 1 || class.ranges()[0].len() > 1;
        assert_eq!(
            regex.is_match(c.encode_utf8(&mut [0; 4])),
            multiple,
            "U+{:04X}",
            c as u32
        );
        assert_eq!(
            representative,
            class.ranges()[0].start(),
            "U+{:04X}",
            c as u32
        );
        for range in class.ranges() {
            for member in range.start()..=range.end() {
                assert_eq!(simple_fold(member), representative);
            }
        }
        if c != representative {
            let re = Regex::new(&format!(r"(?i)\A\x{{{:x}}}\z", c as u32)).unwrap();
            assert!(re.is_match(representative.encode_utf8(&mut [0; 4])));
            changed += 1;
        }
        checked += 1;
    }
    assert_eq!(checked, 0x110000 - 0x800);
    println!("已核对 {checked} 个 Unicode 标量值，非恒等映射 {changed} 个，差异 0");
}
