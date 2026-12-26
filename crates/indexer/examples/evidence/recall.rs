// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use local_models::{Embedder, builtin, preset};
use search::{Engine, FileRef};
use semantic::recall::{Semantic, recall};
use store::{Input, Reader, Writer, catalog, egress, vectors};

#[derive(Default, Serialize)]
struct Hits {
    hits: usize,
    total: usize,
}
#[derive(Default, Serialize)]
pub(super) struct Recall {
    zh: Hits,
    en: Hits,
    all: Hits,
}

impl Recall {
    pub(super) fn compare(self, baseline: Self) -> Value {
        let met =
            (baseline.all.hits > 0).then(|| u8::from(self.all.hits * 10 >= baseline.all.hits * 9));
        json!({"local":self,"api":baseline,"relative_ge_90":met})
    }

    pub(super) fn record(&mut self, case: &Case, found: bool) {
        let lang = if case.lang == "zh" {
            &mut self.zh
        } else {
            &mut self.en
        };
        for count in [lang, &mut self.all] {
            count.total += 1;
            count.hits += usize::from(found);
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Model<'a> {
    pub id: &'static str,
    pub assets: &'a Path,
    pub omit_prefix: bool,
}

fn embed(dir: &Path, model: Model<'_>) -> Result<Embedder> {
    let Model {
        id,
        assets,
        omit_prefix,
    } = model;
    let config = builtin(assets, id).map_err(anyhow::Error::msg)?;
    for a in &config.assets {
        ensure!(a.valid(&assets.join(a.name)));
    }
    let mut options = preset(id).map_err(anyhow::Error::msg)?;
    if omit_prefix {
        options.query_prefix.clear();
    }
    let mut model = Embedder::new(
        &fs::read(assets.join("model_int8.onnx"))?,
        &fs::read(assets.join("tokenizer.json"))?,
        options,
    )
    .map_err(anyhow::Error::msg)?;
    let snapshot = egress::load(dir)?;
    egress::set_grant(
        dir,
        &snapshot,
        &snapshot.roots[0].identity,
        Some(egress::Grant {
            model: id.into(),
            paused: false,
        }),
    )?;
    let mut state = semantic::build::Progress::default();
    semantic::build::run(
        dir,
        |batch| {
            let texts = batch.texts.iter().map(String::as_str).collect::<Vec<_>>();
            model.documents(&texts).ok()
        },
        |p| state = p,
    )?;
    ensure!(!state.stopped && state.done == state.total && state.parts > 0);
    Ok(model)
}

pub(super) fn measure(corpus: Corpus, model: Option<Model<'_>>) -> Result<Recall> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let mut writer = Writer::create(dir)?;
    let root = catalog::register(dir, "评测", "/", "评测资料", 1)?;
    // 临时库只用编号。真实相对路径只在内存里用于匹配出处。
    let mut names = BTreeMap::new();
    writer.transaction(|w| {
        for (i, (name, document)) in corpus.docs.into_iter().enumerate() {
            let size = document.text.len() as i64;
            let hash = blake3::hash(&serde_json::to_vec(&document)?).into();
            let text = w.put(Input {
                hash,
                parser: "evidence",
                version: 1,
                document,
            })?;
            let alias = format!("{i:06}");
            w.save_file(
                &catalog::FileMeta {
                    root,
                    relative: alias.clone(),
                    size,
                    mtime: 1,
                    ctime: 1,
                },
                &alias,
                Ok((text, false)),
                0,
            )?;
            names.insert(alias, name);
        }
        Ok(())
    })?;
    search::synchronize(dir)?;
    let mut encoder = model
        .map(|m| embed(dir, m))
        .transpose()
        .context(Issue(5, 0))?;
    let db = Reader::open(dir)?;
    let engine = Engine::open(dir)?;
    let rows = db.files()?;
    let files = rows
        .iter()
        .map(|f| FileRef {
            id: f.id,
            name: &f.name,
            text_id: f.text_id,
            mtime: 1,
        })
        .collect::<Vec<_>>();
    let lookup = rows
        .iter()
        .map(|f| (f.id, &names[&f.name]))
        .collect::<BTreeMap<_, _>>();
    let roots = BTreeSet::from([root]);
    let mut cache = vectors::Cache::default();
    let vectors = if let Some(m) = model {
        let rows = cache.load(dir, m.id)?;
        ensure!(!rows.is_empty(), Issue(5, 0));
        rows
    } else {
        &[]
    };
    let mut stats = Recall::default();
    for (i, c) in corpus.cases.iter().enumerate() {
        let Some(gold) = &c.gold else { continue };
        let words = search::parse(&c.keywords, Default::default()).map_err(|_| Issue(3, i + 1))?;
        let question = if let Some(m) = &mut encoder {
            Some(
                m.query(&c.question)
                    .ok()
                    .and_then(|v| semantic::quantize(&v))
                    .context(Issue(5, i + 1))?,
            )
        } else {
            None
        };
        let route = question.as_ref().map(|q| Semantic {
            roots: &roots,
            vectors,
            question: q,
        });
        let passages = recall(&db, &engine, &files, &words, route)?;
        // 同问答发送前的选段规则，按原文和区间去重。
        let mut seen = BTreeSet::new();
        let hit = passages
            .iter()
            .filter(|p| seen.insert((p.source.text, p.start, p.end)))
            .take(8)
            .any(|p| gold.hit(lookup[&p.source.file], p.start, p.end));
        stats.record(c, hit);
    }
    Ok(stats)
}
