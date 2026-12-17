// SPDX-License-Identifier: AGPL-3.0-only
//! 三字索引只返回候选编号。排除词、全词和大小写留给原文核对。
mod initials;
use anyhow::{Result, ensure};
pub use initials::initial;
use std::{collections::BTreeSet, fs, path::Path};
use tantivy::{
    Index, IndexWriter, Searcher, TantivyDocument, Term,
    collector::DocSetCollector,
    query::{AllQuery, BooleanQuery, Occur, Query, RegexQuery, TermQuery},
    schema::{FAST, Field, INDEXED, IndexRecordOption, Schema, TextFieldIndexing, TextOptions},
    tokenizer::{BoxTokenStream, Token, TokenStream, Tokenizer},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Plan {
    All,
    Lit(String),
    And(Vec<Plan>),
    Or(Vec<Plan>),
}

#[derive(Clone)]
struct Trigram;

struct Stream<I> {
    grams: I,
    token: Token,
}

impl<I: Iterator<Item = [char; 3]>> TokenStream for Stream<I> {
    fn advance(&mut self) -> bool {
        let Some(gram) = self.grams.next() else {
            return false;
        };
        self.token.position = self.token.position.wrapping_add(1);
        self.token.text.clear();
        self.token.text.extend(gram);
        true
    }

    fn token(&self) -> &Token {
        &self.token
    }
    fn token_mut(&mut self) -> &mut Token {
        &mut self.token
    }
}

impl Tokenizer for Trigram {
    type TokenStream<'a> = BoxTokenStream<'a>;
    fn token_stream<'a>(&'a mut self, input: &'a str) -> Self::TokenStream<'a> {
        BoxTokenStream::new(Stream {
            grams: text::trigrams(input),
            token: Token::default(),
        })
    }
}

fn schema() -> Schema {
    let mut schema = Schema::builder();
    // 快速字段用于读取候选编号，倒排项用于按编号删除旧文档。
    schema.add_i64_field("id", FAST | INDEXED);
    let options = TextFieldIndexing::default()
        .set_tokenizer("tri")
        .set_fieldnorms(false)
        .set_index_option(IndexRecordOption::Basic);
    schema.add_text_field("body", TextOptions::default().set_indexing_options(options));
    schema.build()
}

fn open_projection(path: &Path) -> Result<(Index, i64)> {
    let index = Index::open_in_dir(path)?;
    ensure!(index.schema() == schema(), "索引结构需要更新");
    let seq: i64 = index
        .load_metas()?
        .payload
        .ok_or_else(|| anyhow::anyhow!("缺少提交序号"))?
        .parse()?;
    ensure!(seq >= 0, "索引序号错误");
    // 仅有 meta.json 不能保证所有段文件都可读。
    index.reader()?;
    Ok((index, seq))
}

type Change = Result<(i64, Option<String>)>;

fn write(
    index: Index,
    seq: i64,
    rows: impl IntoIterator<Item = Change>,
    replace: bool,
) -> Result<usize> {
    index.tokenizers().register("tri", Trigram);
    let id = index.schema().get_field("id")?;
    let body = index.schema().get_field("body")?;
    let mut writer: IndexWriter = index.writer_with_num_threads(1, 64 * 1024 * 1024)?;
    let mut count = 0;
    for row in rows {
        let (key, content) = row?;
        if replace {
            writer.delete_term(Term::from_field_i64(id, key));
        }
        if let Some(content) = content {
            let mut doc = TantivyDocument::default();
            doc.add_i64(id, key);
            doc.add_text(body, content);
            writer.add_document(doc)?;
        }
        count += 1;
    }
    let mut commit = writer.prepare_commit()?;
    commit.set_payload(&seq.to_string());
    commit.commit()?;
    writer.wait_merging_threads()?;
    Ok(count)
}

/// 仅索引进程调用。序号正常时只读增量，否则从同一原文快照重建。
pub fn synchronize<I: IntoIterator<Item = Change>>(
    dir: &Path,
    seq: i64,
    rows: impl FnOnce(Option<i64>) -> Result<I>,
) -> Result<usize> {
    let path = dir.join("index");
    if let Ok((index, since)) = open_projection(&path) {
        if since == seq {
            return Ok(0);
        }
        if since < seq {
            return write(index, seq, rows(Some(since))?, true);
        }
    }
    // 重建成功前保留现有索引。若切换时发生崩溃，下一次启动可从原文重建。
    let staging = tempfile::Builder::new()
        .prefix(".rebuild-")
        .tempdir_in(dir)?;
    let fresh = staging.path().join("next");
    fs::create_dir(&fresh)?;
    let index = Index::create_in_dir(&fresh, schema())?;
    let count = write(index, seq, rows(None)?, false)?;
    let previous = staging.path().join("previous");
    if path.try_exists()? {
        ensure!(path.symlink_metadata()?.is_dir(), "索引目录异常");
        ensure!(
            path.join("meta.json").is_file()
                || path.join(".managed.json").is_file()
                || fs::read_dir(&path)?.next().is_none(),
            "无法识别已有目录"
        );
        fs::rename(&path, &previous)?;
    }
    if let Err(err) = fs::rename(&fresh, &path) {
        if previous.exists() && fs::rename(&previous, &path).is_err() {
            let _ = staging.keep();
        }
        return Err(err.into());
    }
    Ok(count)
}

pub struct Candidates {
    body: Field,
    searcher: Searcher,
}

impl Candidates {
    pub fn open(dir: &Path, seq: i64) -> Result<Self> {
        let index = Index::open_in_dir(dir.join("index"))?;
        let meta = index.load_metas()?;
        ensure!(
            meta.payload == Some(seq.to_string()),
            "原文库和索引版本不一致"
        );
        Ok(Self {
            body: index.schema().get_field("body")?,
            searcher: index.reader()?.searcher(),
        })
    }

    fn compile(&self, plan: &Plan) -> Result<Box<dyn Query>> {
        match plan {
            Plan::All => Ok(Box::new(AllQuery)),
            Plan::And(parts) | Plan::Or(parts) => {
                let occur = if matches!(plan, Plan::And(_)) {
                    Occur::Must
                } else {
                    Occur::Should
                };
                let clauses = parts
                    .iter()
                    .map(|p| Ok((occur, self.compile(p)?)))
                    .collect::<Result<_>>()?;
                Ok(Box::new(BooleanQuery::new(clauses)))
            }
            Plan::Lit(s) => {
                let chars: Vec<_> = s.chars().collect();
                if chars.is_empty() {
                    return Ok(Box::new(AllQuery));
                }
                if chars.len() < 3 {
                    // 短词的片段可能含硬边界或结尾 NUL。
                    let pattern = format!("{}(.|\n)*", regex::escape(s));
                    return Ok(Box::new(RegexQuery::from_pattern(&pattern, self.body)?));
                }
                let words: BTreeSet<String> =
                    chars.windows(3).map(|w| w.iter().collect()).collect();
                let clauses = words
                    .iter()
                    .map(|word| {
                        let term = Term::from_field_text(self.body, word);
                        let query = TermQuery::new(term, IndexRecordOption::Basic);
                        (Occur::Must, Box::new(query) as Box<dyn Query>)
                    })
                    .collect();
                Ok(Box::new(BooleanQuery::new(clauses)))
            }
        }
    }

    pub fn ids(&self, plan: &Plan) -> Result<Vec<i64>> {
        let query = self.compile(plan)?;
        self.collect(&*query)
    }

    fn collect(&self, query: &dyn Query) -> Result<Vec<i64>> {
        let docs = self.searcher.search(query, &DocSetCollector)?;
        let ids = self
            .searcher
            .segment_readers()
            .iter()
            .map(|seg| seg.fast_fields().i64("id"))
            .collect::<tantivy::Result<Vec<_>>>()?;
        let mut result = Vec::with_capacity(docs.len());
        for doc in docs {
            let Some(id) = ids[doc.segment_ord as usize].first(doc.doc_id) else {
                anyhow::bail!("索引缺少文档编号");
            };
            result.push(id);
        }
        result.sort_unstable();
        Ok(result)
    }
}
