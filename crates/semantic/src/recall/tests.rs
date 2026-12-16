// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use store::{Input, Writer, catalog};

#[test]
fn reciprocal_rank_fusion_and_exact_signed_dot() {
    assert_eq!(
        fuse(&[(1, 1), (2, 2), (3, 3)], &[(4, 4), (2, 2), (5, 5)])[0],
        (2, 2)
    );
    assert_eq!(dot(&[3, -4], &[4, 254]), Some(20));
    assert_eq!(dot(&[3, -4], &[4]), None);
    let all = (0..80).map(|id| (id, 0)).collect::<Vec<_>>();
    assert_eq!(fuse(&all, &[]), all[..50]);
}

#[test]
fn real_search_vector_only_keyword_only_and_filtered_recall() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let mut writer = Writer::create(dir)?;
    let root = catalog::register(dir, "卷", "/", "合成", 1)?;
    writer.transaction(|b| {
        for (i, body) in ["有关水务的规划", "河流综合治理", "河道工程草稿", "部门名单"]
            .iter()
            .enumerate()
        {
            let text = b.put(Input::plain(body))?;
            let name = format!("{i}.txt");
            b.save_file(
                &catalog::FileMeta {
                    root,
                    relative: name.clone(),
                    size: 10,
                    mtime: 42,
                    ctime: 42,
                },
                &name,
                Ok((text, false)),
                0,
            )?;
        }
        Ok(())
    })?;
    search::synchronize(dir)?;
    let db = Reader::open(dir)?;
    let engine = Engine::open(dir)?;
    let stored = db.files()?;
    let files = stored
        .iter()
        .take(3)
        .map(|file| FileRef {
            id: file.id,
            name: &file.name,
            text_id: file.text_id,
            mtime: 42,
        })
        .collect::<Vec<_>>();
    let query = search::parse("水务 -草稿", Default::default()).unwrap();
    let lexical = recall(&db, &engine, &files, &query, None)?;
    assert_eq!(lexical.len(), 1);
    let mut index = store::vectors::Index::open(dir)?;
    let mut cache = store::vectors::Cache::default();
    assert!(cache.load(dir, "sample")?.is_empty());
    for source in db.sources(root)? {
        let pending = index.prepare(source, "sample", &crate::split(&db.document(source.text)?))?;
        index.save(source, "sample", &pending, &[vec![source.file as i8, 127]])?;
    }
    let roots = BTreeSet::from([root]);
    let vectors = cache.load(dir, "sample")?;
    assert_eq!(vectors.len(), 4);
    let route = Semantic {
        roots: &roots,
        vectors,
        question: &[127, 0],
    };
    let combined = recall(&db, &engine, &files, &query, Some(route))?;
    assert_eq!(combined.len(), 2);
    assert_eq!(combined[0].body, "有关水务的规划");
    assert_eq!(combined[1].body, "河流综合治理");
    assert!(cache.load(dir, "another")?.is_empty());
    Ok(())
}
