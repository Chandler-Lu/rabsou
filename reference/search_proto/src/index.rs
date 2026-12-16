// SPDX-License-Identifier: AGPL-3.0-only
//! 三字索引（Tantivy，只存文档号）与原文库（SQLite + zstd）。
use crate::{norm::index_text, query::{Plan, Query as Ask, Term}};
use rayon::prelude::*;
use rusqlite::{Connection, OpenFlags};
use std::{collections::{BTreeSet, HashSet}, path::{Path, PathBuf}};
use tantivy::{collector::DocSetCollector, query::{AllQuery, BooleanQuery, Occur, Query, RegexQuery, TermQuery}, schema::{Field, IndexRecordOption, Schema, TextFieldIndexing, TextOptions, FAST}, tokenizer::{Token, TokenStream, Tokenizer}, Index, IndexWriter, Searcher, TantivyDocument, Term as TTerm};

pub struct VecStream { t: Vec<Token>, i: usize }
impl TokenStream for VecStream {
    fn advance(&mut self) -> bool { self.i += 1; self.i <= self.t.len() }
    fn token(&self) -> &Token { &self.t[self.i - 1] }
    fn token_mut(&mut self) -> &mut Token { &mut self.t[self.i - 1] }
}
/// 每个文档只输出去重后的三字片段。末尾补两个 NUL，保证结尾的一两个字也能按前缀查到。
#[derive(Clone)]
pub struct Trigram;
impl Tokenizer for Trigram {
    type TokenStream<'a> = VecStream;
    fn token_stream<'a>(&'a mut self, s: &'a str) -> VecStream {
        let mut v = index_text(s); v.extend(['\0', '\0']);
        let mut seen = HashSet::new();
        let t = v.windows(3).filter(|w| seen.insert([w[0], w[1], w[2]])).enumerate()
            .map(|(i, w)| Token { offset_from: 0, offset_to: 0, position: i, text: w.iter().collect(), position_length: 1 }).collect();
        VecStream { t, i: 0 }
    }
}

pub struct Store { db: PathBuf, s: Searcher, body: Field, pub lens: Vec<u32> }
#[derive(Clone, Debug)]
pub struct Hit { pub id: usize, pub count: usize, pub score: f64 }

impl Store {
    pub fn build(dir: &Path, docs: &[String]) -> Store {
        let _ = std::fs::remove_dir_all(dir); std::fs::create_dir_all(dir.join("ix")).unwrap();
        let mut sb = Schema::builder();
        let id = sb.add_u64_field("id", FAST);
        let body = sb.add_text_field("body", TextOptions::default().set_indexing_options(
            TextFieldIndexing::default().set_tokenizer("tri").set_fieldnorms(false).set_index_option(IndexRecordOption::Basic)));
        let ix = Index::create_in_dir(dir.join("ix"), sb.build()).unwrap();
        ix.tokenizers().register("tri", Trigram);
        let mut w: IndexWriter = ix.writer(300_000_000).unwrap();
        let db = dir.join("main.db");
        let mut c = Connection::open(&db).unwrap();
        c.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE texts(id INTEGER PRIMARY KEY, body BLOB NOT NULL);").unwrap();
        let blobs: Vec<Vec<u8>> = docs.par_iter().map(|d| zstd::encode_all(d.as_bytes(), 3).unwrap()).collect();
        let tx = c.transaction().unwrap();
        for (i, b) in blobs.iter().enumerate() { tx.execute("INSERT INTO texts VALUES(?1,?2)", (i as i64, b)).unwrap(); }
        tx.commit().unwrap();
        for (i, d) in docs.iter().enumerate() {
            let mut x = TantivyDocument::default(); x.add_u64(id, i as u64); x.add_text(body, d); w.add_document(x).unwrap();
        }
        w.commit().unwrap(); w.wait_merging_threads().unwrap();
        Store { db, s: ix.reader().unwrap().searcher(), body, lens: docs.iter().map(|d| d.chars().count() as u32).collect() }
    }
    fn compile(&self, p: &Plan) -> Box<dyn Query> {
        match p {
            Plan::All => Box::new(AllQuery),
            Plan::And(v) => Box::new(BooleanQuery::new(v.iter().map(|p| (Occur::Must, self.compile(p))).collect())),
            Plan::Or(v) => Box::new(BooleanQuery::new(v.iter().map(|p| (Occur::Should, self.compile(p))).collect())),
            Plan::Lit(s) => {
                let v: Vec<char> = s.chars().collect();
                if v.len() < 3 { // 一两个字：取所有以它开头的片段
                    return Box::new(RegexQuery::from_pattern(&format!("{}(.|\n)*", regex::escape(s)), self.body).unwrap());
                }
                let u: BTreeSet<String> = v.windows(3).map(|w| w.iter().collect()).collect();
                Box::new(BooleanQuery::new(u.iter().map(|t| (Occur::Must,
                    Box::new(TermQuery::new(TTerm::from_field_text(self.body, t), IndexRecordOption::Basic)) as Box<dyn Query>)).collect()))
            }
        }
    }
    pub fn candidates(&self, q: &Ask) -> Vec<usize> {
        let p = Plan::And(q.must.iter().map(|g| Plan::Or(g.iter().map(|t| t.plan.clone()).collect())).collect());
        let set = self.s.search(&*self.compile(&p), &DocSetCollector).unwrap();
        let cols: Vec<_> = self.s.segment_readers().iter().map(|r| r.fast_fields().u64("id").unwrap()).collect();
        let mut v: Vec<usize> = set.iter().map(|a| cols[a.segment_ord as usize].first(a.doc_id).unwrap() as usize).collect();
        v.sort_unstable(); v
    }
    /// 核对原文并打分。排除词只能在这里判断：索引给的是超集，不能据此排除。
    pub fn verify(&self, q: &Ask, ids: &[usize]) -> Vec<Hit> {
        let terms: Vec<&Term> = q.must.iter().flatten().collect();
        let rows: Vec<(usize, Vec<usize>)> = ids.par_chunks(64).map_init(
            || Connection::open_with_flags(&self.db, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).unwrap(),
            |c, ch| {
                let mut st = c.prepare_cached("SELECT body FROM texts WHERE id=?1").unwrap();
                let mut out = vec![];
                for &i in ch {
                    let t = st.query_row([i as i64], |r| Ok(zstd::decode_all(r.get_ref(0)?.as_blob().unwrap()).unwrap())).unwrap();
                    let t = std::str::from_utf8(&t).unwrap();
                    let mut tf = vec![]; let mut ok = true;
                    for g in &q.must { let n = tf.len(); tf.extend(g.iter().map(|m| m.matches(t).len())); if tf[n..].iter().all(|x| *x == 0) { ok = false; break } }
                    if ok && !q.not.iter().any(|m| !m.matches(t).is_empty()) { out.push((i, tf)) }
                }
                out
            }).flatten().collect();
        let n = self.lens.len() as f64;
        let avg = self.lens.iter().map(|x| *x as f64).sum::<f64>() / n;
        let idf: Vec<f64> = (0..terms.len()).map(|k| { let d = rows.iter().filter(|r| r.1[k] > 0).count() as f64; (1.0 + (n - d + 0.5) / (d + 0.5)).ln() }).collect();
        let mut h: Vec<Hit> = rows.into_iter().map(|(id, tf)| {
            let l = self.lens[id] as f64;
            let score = tf.iter().zip(&idf).map(|(f, w)| { let f = *f as f64; w * f * 2.2 / (f + 1.2 * (0.25 + 0.75 * l / avg)) }).sum();
            Hit { id, count: tf.iter().sum(), score }
        }).collect();
        h.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.id.cmp(&b.id)));
        h
    }
}
