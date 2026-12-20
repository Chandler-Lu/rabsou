// SPDX-License-Identifier: AGPL-3.0-only
//! 关键词与语义各取前五十块。分数只决定各自的顺序，不直接相加。
use anyhow::{Result, ensure};
use search::{Engine, FileRef, Query};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap},
};
use store::{
    Reader,
    vectors::{Source, Vector},
};

const TOP: usize = 50;
type Key = (i64, u32);

pub struct Passage {
    pub source: Source,
    pub name: String,
    pub start: u32,
    pub end: u32,
    pub heading: String,
    pub body: String,
}

pub struct Semantic<'a> {
    pub roots: &'a BTreeSet<i64>,
    pub vectors: &'a [Vector],
    pub question: &'a [i8],
}

fn top<T: Ord>(heap: &mut BinaryHeap<Reverse<T>>, item: T) {
    heap.push(Reverse(item));
    if heap.len() > TOP {
        heap.pop();
    }
}

pub fn dot(left: &[i8], right: &[u8]) -> Option<i32> {
    (left.len() == right.len() && !left.is_empty() && left.len() <= 65536).then(|| {
        left.iter()
            .zip(right)
            .map(|(&x, &y)| i32::from(x) * i32::from(y as i8))
            .sum()
    })
}

pub fn fuse(words: &[Key], dense: &[Key]) -> Vec<Key> {
    let mut scores = BTreeMap::new();
    for ranking in [words, dense] {
        for (i, &key) in ranking.iter().take(TOP).enumerate() {
            *scores.entry(key).or_insert(0.0_f64) += 1. / (61. + i as f64);
        }
    }
    let mut result = scores.into_iter().collect::<Vec<_>>();
    result.sort_by(|(a, x), (b, y)| y.total_cmp(x).then(a.cmp(b)));
    result.into_iter().map(|(key, _)| key).collect()
}

pub fn recall(
    db: &Reader,
    engine: &Engine,
    files: &[FileRef<'_>],
    query: &Query,
    semantic: Option<Semantic<'_>>,
) -> Result<Vec<Passage>> {
    let mut sources = db.file_sources()?;
    let selected: HashMap<_, _> = files
        .iter()
        .filter_map(|f| {
            let row = sources.remove(&f.id)?;
            (f.text_id == Some(row.text)).then_some((f.id, (row, f.name)))
        })
        .collect();
    let mut words = BinaryHeap::new();
    for (rank, hit) in engine.search_files(query, files)?.into_iter().enumerate() {
        let Some(&(source, _)) = selected.get(&hit.id) else {
            continue;
        };
        let doc = db.document(source.text)?;
        for (ord, chunk) in crate::split(&doc).into_iter().enumerate() {
            let text = &doc.text[chunk.start as usize..chunk.end as usize];
            let (groups, total) = query.passage_matches(text);
            if total != 0 || (ord == 0 && hit.name_hit) {
                top(
                    &mut words,
                    (
                        groups,
                        total,
                        Reverse(rank),
                        Reverse((source.file, ord as u32)),
                    ),
                );
            }
        }
    }
    let words = words
        .into_sorted_vec()
        .into_iter()
        .map(|Reverse((_, _, _, Reverse(key)))| key)
        .collect::<Vec<_>>();
    let mut dense = BinaryHeap::new();
    if let Some(route) = semantic {
        let mut by_text = HashMap::new();
        for &(src, name) in selected.values() {
            if route.roots.contains(&src.root) && !query.excluded(name) {
                by_text
                    .entry((src.text, src.seq))
                    .or_insert_with(Vec::new)
                    .push(src.file);
            }
        }
        let mut allowed = HashMap::new();
        for vector in route.vectors {
            let Some(ids) = by_text.get(&(vector.text, vector.seq)) else {
                continue;
            };
            let Some(score) = dot(route.question, &vector.data) else {
                continue;
            };
            if query.has_exclusions() {
                let ok = match allowed.get(&vector.text) {
                    Some(&flag) => flag,
                    None => {
                        let flag = !query.excluded_body(&db.body(vector.text)?);
                        allowed.insert(vector.text, flag);
                        flag
                    }
                };
                if !ok {
                    continue;
                }
            }
            for &id in ids {
                top(&mut dense, (score, Reverse((id, vector.ord))));
            }
        }
    }
    let dense = dense
        .into_sorted_vec()
        .into_iter()
        .map(|Reverse((_, Reverse(key)))| key)
        .collect::<Vec<_>>();
    let ordered = fuse(&words, &dense);
    // 同一原文只解压一次，最多保留一份完整正文。
    let mut by_text = BTreeMap::new();
    for (rank, (file, ord)) in ordered.into_iter().enumerate() {
        let (source, name) = selected[&file];
        by_text
            .entry(source.text)
            .or_insert_with(Vec::new)
            .push((rank, source, name, ord));
    }
    let mut result = Vec::new();
    for (text, items) in by_text {
        let doc = db.document(text)?;
        let chunks = crate::split(&doc);
        for (rank, source, name, ord) in items {
            let Some(chunk) = chunks.get(ord as usize) else {
                continue;
            };
            let body = &doc.text[chunk.start as usize..chunk.end as usize];
            ensure!(!body.is_empty(), "段落为空");
            result.push((
                rank,
                Passage {
                    source,
                    name: name.into(),
                    start: chunk.start,
                    end: chunk.end,
                    heading: chunk.heading.clone(),
                    body: body.into(),
                },
            ));
        }
    }
    result.sort_by_key(|(rank, _)| *rank);
    Ok(result.into_iter().map(|(_, p)| p).collect())
}

#[cfg(test)]
mod tests;
