// SPDX-License-Identifier: AGPL-3.0-only
//! 离线评测。成功和失败都只输出数字，内部错误可能包含原文或路径。
mod private;
mod recall;
mod score;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    process::ExitCode,
};
use text::CanonicalText;

const SOURCES: &str = include_str!("../../../../tests/evidence/sources.json");
const QUESTIONS: &str = include_str!("../../../../tests/evidence/public.jsonl");

#[derive(Debug)]
struct Issue(usize, usize);
impl std::fmt::Display for Issue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.0, self.1)
    }
}
impl std::error::Error for Issue {}

#[derive(Deserialize)]
struct Source {
    file: String,
    blake3: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Gold {
    file: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    line: Option<u32>,
    start: u32,
    end: u32,
}

impl Gold {
    fn hit(&self, file: &str, start: u32, end: u32) -> bool {
        self.file == file && start <= self.start && self.end <= end
    }

    fn valid(&self, doc: &CanonicalText) -> bool {
        let start = self.start as usize;
        let end = self.end as usize;
        doc.text
            .get(start..end)
            .is_some_and(|s| !s.trim().is_empty())
            && self.line.is_none_or(
                |n| matches!(doc.loc_at(start), Some(text::Loc::Line {line}) if line + 1 == n),
            )
            && semantic::split(doc)
                .iter()
                .any(|c| self.hit(&self.file, c.start, c.end))
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Case {
    id: String,
    lang: String,
    question: String,
    keywords: String,
    gold: Option<Gold>,
}

#[derive(Default)]
struct Corpus {
    docs: BTreeMap<String, CanonicalText>,
    cases: Vec<Case>,
}

impl Case {
    fn keywords_in_question(&self) -> bool {
        self.keywords
            .split_whitespace()
            .all(|word| self.question.contains(word))
    }
}

impl Corpus {
    fn public(dir: &Path) -> Result<Self> {
        let mut corpus = Self::default();
        let sources: Vec<Source> = serde_json::from_str(SOURCES)?;
        for (i, s) in sources.into_iter().enumerate() {
            let raw = fs::read_to_string(dir.join(&s.file)).context(Issue(2, i + 1))?;
            ensure!(
                blake3::hash(raw.as_bytes()).to_hex().as_str() == s.blake3,
                Issue(2, i + 1)
            );
            let doc = CanonicalText::from_lines(&raw);
            ensure!(!doc.partial && corpus.docs.insert(s.file, doc).is_none());
        }
        ensure!(corpus.docs.len() == 40);
        for (i, line) in QUESTIONS.lines().enumerate() {
            let case: Case = serde_json::from_str(line).context(Issue(3, i + 1))?;
            let (prefix, number) = match i {
                0..100 => ("ZH", i + 1),
                100..130 => ("EN", i - 99),
                _ => ("NA", i - 129),
            };
            ensure!(
                case.id == format!("{prefix}{number:03}")
                    && case.keywords_in_question()
                    && match &case.gold {
                        Some(g) =>
                            prefix != "NA"
                                && g.line.is_some()
                                && g.file.starts_with(&case.lang)
                                && case.lang.eq_ignore_ascii_case(prefix),
                        None => prefix == "NA",
                    },
                Issue(3, i + 1)
            );
            corpus.cases.push(case);
        }
        ensure!(corpus.cases.len() == 150);
        Ok(corpus)
    }

    fn check(&self) -> Result<Value> {
        let mut ids = BTreeSet::new();
        let mut questions = BTreeSet::new();
        let mut private = 0;
        let (mut zh, mut en, mut negative) = (0, 0, 0);
        for (i, c) in self.cases.iter().enumerate() {
            ensure!(
                ids.insert(&c.id)
                    && questions.insert(c.question.trim())
                    && !c.question.trim().is_empty()
                    && c.question.chars().count() <= 2000
                    && matches!(c.lang.as_str(), "zh" | "en")
                    && !c.keywords.trim().is_empty()
                    && search::parse(&c.keywords, Default::default()).is_ok(),
                Issue(3, i + 1)
            );
            if let Some(g) = &c.gold {
                private += usize::from(g.line.is_none());
                ensure!(
                    self.docs.get(&g.file).is_some_and(|doc| g.valid(doc)),
                    Issue(4, i + 1)
                );
                if c.lang == "zh" { zh += 1 } else { en += 1 }
            } else {
                negative += 1
            }
        }
        Ok(json!({
            "files": self.docs.len(), "questions": self.cases.len(),
            "zh": zh, "en": en, "negative": negative, "private": private
        }))
    }
}

fn run(args: &[String]) -> Result<Value> {
    if let [op, root, draft, output] = args
        && op == "annotate"
    {
        return private::annotate(Path::new(root), Path::new(draft), Path::new(output));
    }
    let [op, public, rest @ ..] = args else {
        return Err(Issue(1, 0).into());
    };
    let mut corpus = Corpus::public(Path::new(public))?;
    let rest = if let [rest @ .., flag, root, input] = rest
        && flag == "--private"
    {
        private::append(&mut corpus, Path::new(root), Path::new(input))?;
        rest
    } else {
        rest
    };
    let counts = corpus.check()?;
    match (op.as_str(), rest) {
        ("check", []) => Ok(counts),
        ("keywords", []) => Ok(serde_json::to_value(recall::measure(corpus, None)?)?),
        ("rank", [file]) => Ok(serde_json::to_value(score::ranks(
            &corpus,
            Path::new(file),
        )?)?),
        ("grade", [file]) => score::sentences(&corpus, Path::new(file)),
        ("bge" | "bge-plain" | "e5", [dir, files @ ..]) => {
            let baseline = match files {
                [] => None,
                [file] => Some(score::ranks(&corpus, Path::new(file))?),
                _ => return Err(Issue(1, 0).into()),
            };
            let model = recall::Model {
                id: if op == "e5" {
                    local_models::E5
                } else {
                    local_models::BGE
                },
                assets: Path::new(dir),
                omit_prefix: op == "bge-plain",
            };
            let stats = recall::measure(corpus, Some(model))?;
            match baseline {
                Some(api) => Ok(stats.compare(api)),
                None => Ok(serde_json::to_value(stats)?),
            }
        }
        _ => Err(Issue(1, 0).into()),
    }
}

// 部分系统库会在错误流中打印缓存路径。父进程只转发可解析的统计结果。
fn collect() -> Result<Value> {
    use std::process::{Command, Stdio};
    let output = Command::new(std::env::current_exe()?)
        .arg("--stats-worker")
        .args(std::env::args_os().skip(1))
        .stderr(Stdio::null())
        .output()?;
    let value: Value = serde_json::from_slice(&output.stdout)?;
    ensure!(value.is_object() && output.status.success() == value.get("error").is_none());
    Ok(value)
}

fn main() -> ExitCode {
    std::panic::set_hook(Box::new(|_| {}));
    if let Some(code) = indexer::run_child() {
        return code;
    }
    let result = if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--stats-worker")
    {
        run(&std::env::args().skip(2).collect::<Vec<_>>())
    } else {
        collect()
    };
    let stats = result.unwrap_or_else(|error| {
        let Issue(code, row) = error.downcast_ref::<Issue>().unwrap_or(&Issue(99, 0));
        json!({"error":code,"row":row})
    });
    println!("{stats}");
    if stats.get("error").is_some() {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_distribution_references_and_ids() -> Result<()> {
        let sources: Vec<Source> = serde_json::from_str(SOURCES)?;
        let mut files = sources
            .into_iter()
            .map(|s| (s.file, 0))
            .collect::<BTreeMap<_, _>>();
        let mut questions = BTreeSet::new();
        let mut ids = BTreeSet::new();
        let mut counts = [0; 3];
        for raw in QUESTIONS.lines() {
            let c: Case = serde_json::from_str(raw)?;
            assert!(c.keywords_in_question());
            assert!(questions.insert(c.question) && ids.insert(c.id));
            assert!(search::parse(&c.keywords, Default::default()).is_ok());
            if let Some(g) = c.gold {
                assert!(g.start < g.end && g.line.is_some_and(|n| n > 0));
                *files.get_mut(&g.file).unwrap() += 1;
                counts[usize::from(c.lang == "en")] += 1;
            } else {
                counts[2] += 1
            }
        }
        assert_eq!(counts, [100, 30, 20]);
        assert_eq!(files.len(), 40);
        assert!(
            files
                .iter()
                .all(|(name, n)| *n == if name.starts_with("zh-") { 4 } else { 2 })
        );
        Ok(())
    }

    #[test]
    fn requires_exact_file_containment_and_valid_character_boundaries() {
        let doc = CanonicalText::from_lines("甲\n\n证据");
        let mut g = Gold {
            file: "a".into(),
            line: Some(3),
            start: 4,
            end: 10,
        };
        assert!(g.valid(&doc));
        assert!(g.hit("a", 0, 10));
        assert!(!g.hit("b", 0, 10) && !g.hit("a", 0, 9));
        assert!(!g.hit("a", 5, 10));
        g.start += 1;
        assert!(!g.valid(&doc));
        g.start = 4;
        g.line = Some(2);
        assert!(!g.valid(&doc));
        g.line = None;
        g.end = 4;
        assert!(!g.valid(&doc));
        g.start = 0;
        g.end = 1800;
        assert!(!g.valid(&CanonicalText::from_lines(&"词".repeat(600))));
    }
}
