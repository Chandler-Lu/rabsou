// SPDX-License-Identifier: AGPL-3.0-only
//! 本机题只引用资料目录下的文件，摘录只在草稿中出现。
use super::*;
use std::{io::Write, path::Component};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Draft {
    lang: String,
    question: String,
    keywords: String,
    file: String,
    excerpt: String,
    occurrence: Option<usize>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Labels {
    hashes: BTreeMap<String, String>,
    cases: Vec<Case>,
}

fn extract(root: &Path, file: &str) -> Result<CanonicalText> {
    let relative = Path::new(file);
    ensure!(
        relative
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
    );
    let path = root.join(relative).canonicalize()?;
    ensure!(path.starts_with(root) && path.is_file());
    let ext = path
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    ensure!(matches!(ext.as_str(), "pdf" | "doc" | "docx"));
    let doc = indexer::extract_file(path)
        .map_err(|_| Issue(7, 0))?
        .document;
    ensure!(!doc.partial && !doc.text.trim().is_empty());
    Ok(doc)
}

fn locate(doc: &CanonicalText, draft: &Draft, row: usize) -> Result<Gold> {
    let text = CanonicalText::from_lines(draft.excerpt.trim());
    ensure!(!text.partial && !text.text.trim().is_empty(), Issue(6, row));
    let needle = &text.text;
    // 连续重复的短语也可能重叠。按字符起点计数，输出原文的字节位置。
    let mut positions = doc
        .text
        .char_indices()
        .map(|(p, _)| p)
        .filter(|&p| doc.text[p..].starts_with(needle));
    let n = draft.occurrence.unwrap_or(1);
    ensure!(n > 0, Issue(6, row));
    let start = positions.nth(n - 1).context(Issue(8, row))?;
    ensure!(
        draft.occurrence.is_some() || positions.next().is_none(),
        Issue(9, row)
    );
    let gold = Gold {
        file: draft.file.clone(),
        line: None,
        start: start as u32,
        end: (start + needle.len()) as u32,
    };
    ensure!(gold.valid(doc), Issue(4, row));
    Ok(gold)
}

fn hash(doc: &CanonicalText) -> String {
    blake3::hash(doc.text.as_bytes()).to_hex().to_string()
}

fn write_labels(output: &Path, labels: &Labels) -> Result<()> {
    ensure!(output.to_string_lossy().ends_with(".rabsou-private.json"));
    let mut temp = tempfile::NamedTempFile::new_in(output.parent().context("缺少目录")?)?;
    serde_json::to_writer_pretty(&mut temp, labels)?;
    temp.flush()?;
    temp.persist_noclobber(output)?;
    Ok(())
}

pub(super) fn annotate(root: &Path, input: &Path, output: &Path) -> Result<Value> {
    let root = root.canonicalize().context(Issue(7, 0))?;
    let drafts: Vec<Draft> =
        serde_json::from_slice(&fs::read(input).context(Issue(6, 0))?).context(Issue(6, 0))?;
    ensure!((1..=50).contains(&drafts.len()), Issue(6, 0));
    let mut corpus = Corpus::default();
    for (i, draft) in drafts.into_iter().enumerate() {
        let row = i + 1;
        if !corpus.docs.contains_key(&draft.file) {
            let doc = extract(&root, &draft.file).context(Issue(7, row))?;
            corpus.docs.insert(draft.file.clone(), doc);
        }
        let gold = locate(&corpus.docs[&draft.file], &draft, row)?;
        corpus.cases.push(Case {
            id: format!("P{row:03}"),
            lang: draft.lang,
            question: draft.question,
            keywords: draft.keywords,
            gold: Some(gold),
        });
    }
    corpus.check()?;
    let hashes = corpus
        .docs
        .iter()
        .map(|(k, d)| (k.clone(), hash(d)))
        .collect();
    let counts = json!({"private":corpus.cases.len(),"files":corpus.docs.len(),"remaining":50-corpus.cases.len()});
    write_labels(
        output,
        &Labels {
            hashes,
            cases: corpus.cases,
        },
    )
    .context(Issue(10, 0))?;
    Ok(counts)
}

pub(super) fn append(corpus: &mut Corpus, root: &Path, input: &Path) -> Result<()> {
    let root = root.canonicalize().context(Issue(7, 0))?;
    let labels: Labels =
        serde_json::from_slice(&fs::read(input).context(Issue(11, 0))?).context(Issue(11, 0))?;
    ensure!(labels.cases.len() == 50, Issue(11, 0));
    let mut loaded = BTreeSet::new();
    for (i, case) in labels.cases.into_iter().enumerate() {
        let row = i + 1;
        let g = case.gold.as_ref().context(Issue(11, row))?;
        ensure!(
            case.id == format!("P{row:03}") && g.line.is_none(),
            Issue(11, row)
        );
        if loaded.insert(g.file.clone()) {
            let doc = extract(&root, &g.file).context(Issue(7, row))?;
            ensure!(
                labels.hashes.get(&g.file) == Some(&hash(&doc))
                    && corpus.docs.insert(g.file.clone(), doc).is_none(),
                Issue(11, row)
            );
        }
        corpus.cases.push(case);
    }
    ensure!(loaded.len() == labels.hashes.len(), Issue(11, 0));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selects_overlapping_occurrence_after_normalization() {
        let doc = CanonicalText::from_lines("甲甲甲\nCafé");
        let mut d = Draft {
            lang: "zh".into(),
            file: "a.doc".into(),
            question: "问".into(),
            keywords: "甲".into(),
            excerpt: "甲甲".into(),
            occurrence: None,
        };
        assert!(locate(&doc, &d, 1).is_err());
        d.occurrence = Some(2);
        let g = locate(&doc, &d, 1).unwrap();
        assert_eq!((g.start, g.end), (3, 9));
        d.occurrence = Some(3);
        assert!(locate(&doc, &d, 1).is_err());
        d.occurrence = None;
        d.excerpt = "Cafe\u{301}".into();
        let g = locate(&doc, &d, 1).unwrap();
        assert_eq!((g.start, g.end), (10, 15));
    }

    #[test]
    fn refuses_overwrite_and_incomplete_sets() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let out = tmp.path().join("test.rabsou-private.json");
        let labels = Labels {
            hashes: BTreeMap::new(),
            cases: vec![],
        };
        write_labels(&out, &labels)?;
        assert!(write_labels(&out, &labels).is_err());
        assert!(write_labels(&tmp.path().join("test.json"), &labels).is_err());
        assert!(append(&mut Corpus::default(), tmp.path(), &out).is_err());
        Ok(())
    }
}
