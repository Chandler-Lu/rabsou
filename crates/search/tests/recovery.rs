// SPDX-License-Identifier: AGPL-3.0-only
use anyhow::Result;
use search::{Engine, Flags, Input, parse, synchronize};
use std::fs;
use store::{Reader, Writer};
use text::CanonicalText;

#[test]
fn replays_updates_and_deletions_without_duplicate_documents() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    drop(Engine::build(
        root,
        ["旧版内容", "保留内容", "删除内容"]
            .into_iter()
            .map(Input::plain),
    )?);
    let mut writer = Writer::open(root)?;
    writer.transaction(|batch| {
        let mut replacement = Input::plain("旧版内容");
        replacement.document = CanonicalText::from_lines("修订后的内容");
        replacement.version += 1;
        assert_eq!(batch.put(replacement)?, 1);
        batch.delete(3)?;
        assert_eq!(batch.put(Input::plain("新增内容"))?, 6);
        Ok(())
    })?;
    assert!(Engine::open(root).is_err());
    assert_eq!(synchronize(root)?, 3);
    assert_eq!(synchronize(root)?, 0);
    let engine = Engine::open(root)?;
    for (word, expected) in [
        ("旧版内容", vec![]),
        ("修订后的内容", vec![1]),
        ("删除内容", vec![]),
        ("新增内容", vec![6]),
        ("内容", vec![1, 2, 6]),
    ] {
        let query = parse(word, Flags::default()).unwrap();
        assert_eq!(engine.candidates(&query)?, expected);
        assert_eq!(engine.search(&query)?, engine.full_scan(&query)?);
    }
    drop(engine);
    writer.transaction(|batch| {
        for id in [1, 2, 6] {
            batch.delete(id)?;
        }
        Ok(())
    })?;
    assert_eq!(synchronize(root)?, 3);
    assert!(
        Engine::open(root)?
            .search(&parse("内容", Flags::default()).unwrap())?
            .is_empty()
    );
    assert_eq!(Reader::open(root)?.sequence()?, 9);
    Ok(())
}

#[test]
fn missing_or_broken_projection_rebuilds_from_sqlite() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    drop(Engine::build(root, [Input::plain("恢复验证")])?);
    let index = root.join("index");
    fs::remove_dir_all(&index)?;
    assert_eq!(synchronize(root)?, 1);
    fs::remove_file(index.join("meta.json"))?;
    assert_eq!(synchronize(root)?, 1);
    fs::write(index.join("meta.json"), b"broken")?;
    assert_eq!(synchronize(root)?, 1);
    let engine = Engine::open(root)?;
    assert_eq!(
        engine.search(&parse("恢复验证", Flags::default()).unwrap())?[0].id,
        1
    );
    Ok(())
}

#[test]
fn active_search_keeps_the_same_document_snapshot_after_reindex() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    drop(Engine::build(root, [Input::plain("原有文件")])?);
    let original = Engine::from_snapshot(root, Reader::open(root)?)?;
    Writer::open(root)?.transaction(|batch| {
        batch.delete(1)?;
        batch.put(Input::plain("替换内容"))?;
        Ok(())
    })?;
    synchronize(root)?;
    let new = Engine::open(root)?;
    let q = parse("原有文件", Flags::default()).unwrap();
    assert_eq!(original.search(&q)?.len(), 1);
    assert!(new.search(&q)?.is_empty());
    Ok(())
}
