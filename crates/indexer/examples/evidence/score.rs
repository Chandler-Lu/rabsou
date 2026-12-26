// SPDX-License-Identifier: AGPL-3.0-only
//! 接口模型的最终选段和人工逐句标记由本机文件提供。
use super::*;
use recall::Recall;

#[derive(Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
struct Passage {
    file: String,
    start: u32,
    end: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ranking {
    id: String,
    passages: Vec<Passage>,
}

pub(super) fn ranks(corpus: &Corpus, file: &Path) -> Result<Recall> {
    let raw = fs::read_to_string(file).context(Issue(12, 0))?;
    let cases = corpus
        .cases
        .iter()
        .filter(|c| c.gold.is_some())
        .map(|c| (c.id.as_str(), c))
        .collect::<BTreeMap<_, _>>();
    let mut seen = BTreeSet::new();
    let mut stats = Recall::default();
    let chunks = corpus
        .docs
        .iter()
        .map(|(file, doc)| {
            let ranges = semantic::split(doc)
                .into_iter()
                .map(|p| (p.start, p.end))
                .collect::<BTreeSet<_>>();
            (file, ranges)
        })
        .collect::<BTreeMap<_, _>>();
    for (i, line) in raw.lines().enumerate() {
        let r: Ranking = serde_json::from_str(line).context(Issue(12, i + 1))?;
        let c = cases.get(r.id.as_str()).context(Issue(12, i + 1))?;
        let g = c.gold.as_ref().context(Issue(12, i + 1))?;
        let mut unique = BTreeSet::new();
        ensure!(
            seen.insert(r.id)
                && r.passages.len() <= 8
                && r.passages.iter().all(|p| unique.insert(p)
                    && chunks
                        .get(&p.file)
                        .is_some_and(|ranges| ranges.contains(&(p.start, p.end)))),
            Issue(12, i + 1)
        );
        stats.record(c, r.passages.iter().any(|p| g.hit(&p.file, p.start, p.end)));
    }
    ensure!(seen.len() == cases.len(), Issue(12, 0));
    Ok(stats)
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Verdict {
    Supported,
    Partial,
    Unsupported,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Sentence {
    predicted: Verdict,
    human: Verdict,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Answer {
    id: String,
    abstained: bool,
    sentences: Vec<Sentence>,
}

#[derive(Default, Serialize)]
struct Scores {
    questions: usize,
    sentences: usize,
    negative: usize,
    negative_abstained: usize,
    missed_answers: usize,
    predicted_supported: usize,
    correct_supported: usize,
    human_unsupported: usize,
    detected_unsupported: usize,
}

fn ratio(n: usize, d: usize) -> Option<f64> {
    (d > 0).then(|| n as f64 / d as f64)
}

fn grade(cases: &[Case], raw: &str) -> Result<Value> {
    use Verdict::*;
    let mut remaining = cases
        .iter()
        .map(|c| (c.id.as_str(), c.gold.is_none()))
        .collect::<BTreeMap<_, _>>();
    let mut s = Scores::default();
    for (i, line) in raw.lines().enumerate() {
        let a: Answer = serde_json::from_str(line).context(Issue(13, i + 1))?;
        let negative = remaining.remove(a.id.as_str()).context(Issue(13, i + 1))?;
        ensure!(a.abstained == a.sentences.is_empty(), Issue(13, i + 1));
        s.questions += 1;
        s.negative += usize::from(negative);
        s.negative_abstained += usize::from(negative && a.abstained);
        s.missed_answers += usize::from(!negative && a.abstained);
        for sentence in a.sentences {
            s.sentences += 1;
            if sentence.predicted == Supported {
                s.predicted_supported += 1;
                s.correct_supported += usize::from(sentence.human == Supported);
            }
            if sentence.human == Unsupported {
                s.human_unsupported += 1;
                s.detected_unsupported += usize::from(sentence.predicted == Unsupported);
            }
        }
    }
    ensure!(remaining.is_empty(), Issue(13, 0));
    let mut value = serde_json::to_value(&s)?;
    value["precision"] = json!(ratio(s.correct_supported, s.predicted_supported));
    value["unsupported_recall"] = json!(ratio(s.detected_unsupported, s.human_unsupported));
    value["precision_ge_95"] = json!(
        (s.predicted_supported > 0)
            .then(|| u8::from(100 * s.correct_supported >= 95 * s.predicted_supported))
    );
    Ok(value)
}

pub(super) fn sentences(corpus: &Corpus, path: &Path) -> Result<Value> {
    grade(
        &corpus.cases,
        &fs::read_to_string(path).context(Issue(13, 0))?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example() -> Corpus {
        let mut data = Corpus::default();
        data.docs
            .insert("a".into(), CanonicalText::from_lines("甲乙丙"));
        let mut c: Case = serde_json::from_str(QUESTIONS.lines().next().unwrap()).unwrap();
        c.gold = Some(Gold {
            file: "a".into(),
            start: 3,
            end: 6,
            line: Some(1),
        });
        data.cases.push(c);
        data.cases
            .push(serde_json::from_str(QUESTIONS.lines().last().unwrap()).unwrap());
        data
    }

    #[test]
    fn rankings_require_real_chunks_once_per_positive_question() -> Result<()> {
        let set = example();
        let tmp = tempfile::NamedTempFile::new()?;
        let path = tmp.path();
        let valid = r#"{"id":"ZH001","passages":[{"file":"a","start":0,"end":9}]}"#;
        fs::write(path, valid)?;
        let score = serde_json::to_value(ranks(&set, path)?)?;
        assert_eq!(score["all"], json!({"hits":1,"total":1}));
        for bad in [
            String::new(),
            valid.replace('9', "8"),
            valid.replace("ZH001", "NA020"),
            format!("{valid}\n{valid}"),
        ] {
            fs::write(path, bad)?;
            assert!(ranks(&set, path).is_err());
        }
        Ok(())
    }

    #[test]
    fn partial_does_not_count_as_correct_or_detected() -> Result<()> {
        let cases = example().cases;
        let rows = r#"{"id":"ZH001","abstained":false,"sentences":[{"predicted":"supported","human":"supported"},{"predicted":"supported","human":"partial"},{"predicted":"partial","human":"unsupported"},{"predicted":"unsupported","human":"unsupported"}]}
{"id":"NA020","abstained":true,"sentences":[]}"#;
        let value = grade(&cases, rows)?;
        assert_eq!(value["precision"], 0.5);
        assert_eq!(value["unsupported_recall"], 0.5);
        assert_eq!(value["negative_abstained"], 1);
        assert_eq!(value["precision_ge_95"], 0);
        assert!(grade(&cases, &rows.replace("NA020", "ZH001")).is_err());
        assert!(grade(&cases, &rows.replace("true", "false")).is_err());
        assert!(grade(&cases, rows.lines().next().unwrap()).is_err());
        Ok(())
    }

    #[test]
    fn no_claims_leave_rates_undefined() -> Result<()> {
        let cases = example().cases;
        let value = grade(
            &cases[..1],
            r#"{"id":"ZH001","abstained":true,"sentences":[]}"#,
        )?;
        for field in ["precision", "precision_ge_95", "unsupported_recall"] {
            assert!(value[field].is_null())
        }
        assert_eq!(value["missed_answers"], 1);
        Ok(())
    }

    #[test]
    fn compares_unrounded_recall_with_same_denominator() {
        let case = &example().cases[0];
        let sample = |hits| {
            let mut r = Recall::default();
            for i in 0..100 {
                r.record(case, i < hits)
            }
            r
        };
        assert_eq!(sample(90).compare(sample(100))["relative_ge_90"], 1);
        assert_eq!(sample(89).compare(sample(100))["relative_ge_90"], 0);
        assert!(sample(90).compare(sample(0))["relative_ge_90"].is_null());
    }
}
