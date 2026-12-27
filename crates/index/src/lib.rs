// SPDX-License-Identifier: AGPL-3.0-only
//! 三字索引只返回候选编号。排除词、全词和大小写留给原文核对。
mod bounds;
mod initials;
mod projection;
use anyhow::{Result, ensure};
pub use initials::initial;
pub use projection::{SpaceNeeded, merge_idle, rebuild, synchronize};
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
            grams: text::frequency_trigrams(input),
            token: Token::default(),
        })
    }
}

fn schema(legacy: bool) -> Schema {
    let mut schema = Schema::builder();
    // 快速字段用于读取候选编号，倒排项用于按编号删除旧文档。
    schema.add_i64_field("id", FAST | INDEXED);
    let options = TextFieldIndexing::default()
        .set_tokenizer("tri")
        .set_fieldnorms(false)
        .set_index_option(if legacy {
            IndexRecordOption::Basic
        } else {
            IndexRecordOption::WithFreqs
        });
    schema.add_text_field("body", TextOptions::default().set_indexing_options(options));
    if !legacy {
        schema.add_u64_field("char_len", FAST);
    }
    schema.build()
}

pub struct Candidates {
    body: Field,
    searcher: Searcher,
    legacy: bool,
}

impl Candidates {
    pub fn open(dir: &Path, seq: i64) -> Result<Self> {
        let (index, legacy) = projection::readable(dir, seq)?;
        Ok(Self {
            body: index.schema().get_field("body")?,
            searcher: index.reader()?.searcher(),
            legacy,
        })
    }

    /// 旧索引缺少长度字段，重建期间仍可回到原文库读取。
    pub fn validate(&self, expected: usize, checksums: bool) -> Result<()> {
        ensure!(
            self.searcher.num_docs() == expected as u64,
            "索引文档数不一致"
        );
        if checksums {
            ensure!(
                self.searcher.index().validate_checksum()?.is_empty(),
                "索引段校验失败"
            );
        }
        Ok(())
    }

    pub fn is_legacy(&self) -> bool {
        self.legacy
    }

    pub fn lengths(&self) -> Result<Option<Vec<(i64, u32)>>> {
        if self.legacy {
            return Ok(None);
        }
        let mut lengths = Vec::with_capacity(self.searcher.num_docs() as usize);
        for segment in self.searcher.segment_readers() {
            let ids = segment.fast_fields().i64("id")?;
            let lengths_col = segment.fast_fields().u64("char_len")?;
            for doc in segment.doc_ids_alive() {
                let id = ids
                    .first(doc)
                    .ok_or_else(|| anyhow::anyhow!("索引缺少文档编号"))?;
                let len = lengths_col
                    .first(doc)
                    .ok_or_else(|| anyhow::anyhow!("索引缺少正文长度"))?;
                lengths.push((id, u32::try_from(len)?));
            }
        }
        lengths.sort_unstable_by_key(|&(id, _)| id);
        ensure!(lengths.windows(2).all(|w| w[0].0 < w[1].0), "索引编号重复");
        Ok(Some(lengths))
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
