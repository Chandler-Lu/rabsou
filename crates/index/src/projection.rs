// SPDX-License-Identifier: AGPL-3.0-only
//! 同一批段文件和重建断点由 Tantivy 一次提交。切换前旧索引仍可读。
use super::*;
use serde::{Deserialize, Serialize};
use std::{io::Write, path::PathBuf};
use tantivy::merge_policy::NoMergePolicy;

const FORMAT: u32 = 2;
const CHECKPOINT: usize = 20_000;
const MARKER: &str = ".rabsou-rebuild";
const CURRENT: &str = "index.current";
const PRIMARY: &str = "index";
const ALTERNATE: &str = "index-alt";

// 未切换过的库沿用原目录。只接受两个固定名称，磁盘内容不能指定任意路径。
fn active_path(dir: &Path) -> Result<PathBuf> {
    let pointer = dir.join(CURRENT);
    if !pointer.try_exists()? {
        return Ok(dir.join(PRIMARY));
    }
    ensure!(pointer.symlink_metadata()?.is_file(), "索引目录标记异常");
    let name = fs::read_to_string(pointer)?;
    ensure!(
        matches!(name.as_str(), PRIMARY | ALTERNATE),
        "索引目录标记异常"
    );
    Ok(dir.join(name))
}

fn other_name(active: &Path) -> &'static str {
    if active.ends_with(PRIMARY) {
        ALTERNATE
    } else {
        PRIMARY
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct Payload {
    seq: i64,
    norm: u32,
    format: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_id: Option<i64>,
}

fn open(path: &Path) -> Result<(Index, Payload)> {
    ensure!(path.symlink_metadata()?.is_dir(), "索引目录异常");
    let index = Index::open_in_dir(path)?;
    ensure!(index.schema() == schema(false), "索引结构需要更新");
    let raw = index
        .load_metas()?
        .payload
        .ok_or_else(|| anyhow::anyhow!("索引缺少版本"))?;
    let meta: Payload = serde_json::from_str(&raw)?;
    ensure!(
        meta.seq >= 0
            && meta.norm == text::NORM_VERSION
            && meta.format == FORMAT
            && meta.last_id.is_none_or(|id| (0..=meta.seq).contains(&id)),
        "索引版本不匹配"
    );
    Ok((index, meta))
}

pub(super) fn readable(dir: &Path, seq: i64) -> Result<(Index, bool)> {
    let active = active_path(dir)?;
    // Windows 上打开暂存段会阻塞 index-next 改名。上次切换中断时，
    // 由写入进程先复用完整断点，发布后桌面端再打开第一份快照。
    let path = if cfg!(windows) || active.try_exists()? {
        active
    } else {
        dir.join("index-next")
    };
    if let Ok((index, meta)) = open(&path) {
        ensure!(
            meta.last_id.is_none() && meta.seq == seq,
            "原文库和索引版本不一致"
        );
        return Ok((index, false));
    }
    ensure!(path.symlink_metadata()?.is_dir(), "索引目录异常");
    let index = Index::open_in_dir(path)?;
    ensure!(
        index.schema() == schema(true) && index.load_metas()?.payload == Some(seq.to_string()),
        "旧索引版本不匹配"
    );
    Ok((index, true))
}

type Change = Result<(i64, Option<String>)>;

fn commit(writer: &mut IndexWriter, seq: i64, last_id: Option<i64>) -> Result<()> {
    let payload = serde_json::to_string(&Payload {
        seq,
        norm: text::NORM_VERSION,
        format: FORMAT,
        last_id,
    })?;
    let mut pending = writer.prepare_commit()?;
    pending.set_payload(&payload);
    pending.commit()?;
    Ok(())
}

fn write(
    index: Index,
    seq: i64,
    rows: impl IntoIterator<Item = Change>,
    after: Option<i64>,
    merge: bool,
) -> Result<usize> {
    index.tokenizers().register("tri", Trigram);
    let id = index.schema().get_field("id")?;
    let body = index.schema().get_field("body")?;
    let length = index.schema().get_field("char_len")?;
    let threads = (std::thread::available_parallelism().map_or(1, usize::from) / 2).clamp(1, 4);
    let mut writer: IndexWriter =
        index.writer_with_num_threads(threads, threads * 128 * 1024 * 1024)?;
    writer.set_merge_policy(Box::new(NoMergePolicy));
    let mut count = 0usize;
    let mut previous = after.unwrap_or(0);
    for row in rows {
        let (key, content) = row?;
        if after.is_some() {
            ensure!(
                key > previous && key <= seq && content.is_some(),
                "重建编号异常"
            );
            previous = key;
        } else {
            writer.delete_term(Term::from_field_i64(id, key));
        }
        if let Some(content) = content {
            let mut doc = TantivyDocument::default();
            doc.add_i64(id, key);
            doc.add_u64(length, content.chars().count() as u64);
            doc.add_text(body, content);
            writer.add_document(doc)?;
        }
        count += 1;
        if after.is_some() && count.is_multiple_of(CHECKPOINT) {
            commit(&mut writer, seq, Some(key))?;
        }
    }
    // 重建合并也可能被中断，合并成功后再发布完整标记。
    commit(&mut writer, seq, after.map(|_| previous))?;
    if after.is_some() {
        let ids = index.searchable_segment_ids()?;
        if merge && ids.len() > 1 {
            writer.merge(&ids).wait()?;
        }
        commit(&mut writer, seq, None)?;
    }
    writer.wait_merging_threads()?;
    Ok(count)
}

fn footprint(path: &Path) -> Result<u64> {
    if !path.try_exists()? {
        return Ok(0);
    }
    ensure!(path.symlink_metadata()?.is_dir(), "索引目录异常");
    let mut bytes = 0;
    for item in fs::read_dir(path)? {
        let meta = item?.metadata()?;
        if meta.is_file() {
            bytes += meta.len();
        }
    }
    Ok(bytes)
}

#[derive(Debug)]
pub struct SpaceNeeded(pub u64);

impl std::fmt::Display for SpaceNeeded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "重建索引还需要 {} 字节", self.0)
    }
}

impl std::error::Error for SpaceNeeded {}

fn can_merge(size: u64, free: u64) -> Result<bool> {
    let minimum = size.saturating_add(size.div_ceil(2));
    if free < minimum {
        return Err(SpaceNeeded(minimum - free).into());
    }
    Ok(free >= size.saturating_mul(3))
}

fn stage(path: &Path, seq: i64) -> Result<(Index, Option<i64>)> {
    if let Ok(meta) = path.symlink_metadata() {
        ensure!(meta.is_dir(), "重建目录异常");
        if fs::read_dir(path)?.next().is_some() {
            ensure!(
                path.join(MARKER).symlink_metadata()?.is_file()
                    && fs::read(path.join(MARKER))? == b"RabSou",
                "重建目录已有其他数据"
            );
            if let Ok((index, meta)) = open(path)
                && meta.seq == seq
                && index.reader().is_ok()
            {
                return Ok((index, meta.last_id));
            }
            // 旧快照的断点无法复用，只清理带有本程序标记的临时索引。
            fs::remove_dir_all(path)?;
        }
    }
    fs::create_dir_all(path)?;
    // 标记随目录创建，不覆盖同名文件。
    fs::File::create_new(path.join(MARKER))?.write_all(b"RabSou")?;
    Ok((Index::create_in_dir(path, schema(false))?, Some(0)))
}

// 读者可能仍在使用旧段。先整体移出，再由临时目录回收，移动失败时完整保留。
fn retire(dir: &Path, path: &Path) -> Result<()> {
    ensure!(
        path.symlink_metadata()?.is_dir()
            && path.join(MARKER).symlink_metadata()?.is_file()
            && fs::read(path.join(MARKER))? == b"RabSou",
        "备用索引目录已有其他数据"
    );
    let staging = tempfile::Builder::new()
        .prefix(".rebuild-")
        .tempdir_in(dir)?;
    fs::rename(path, staging.path().join("previous"))?;
    Ok(())
}

// Windows 上只要有进程映射了旧段，就可能无法改名整个目录。
// 在另一目录放好已校验的新索引，原子替换小文件，让已打开的搜索继续使用原快照。
fn promote_alternate(dir: &Path, active: &Path, next: &Path) -> Result<()> {
    let name = other_name(active);
    let target = dir.join(name);
    if target.try_exists()? {
        retire(dir, &target)?;
    }
    // v0.7 的原目录尚无重建标记。仅为 promote 已确认的索引补上归属标记。
    let mark = active.join(MARKER);
    if !mark.try_exists()? {
        fs::File::create_new(mark)?.write_all(b"RabSou")?;
    }
    let mut pointer = tempfile::NamedTempFile::new_in(dir)?;
    pointer.write_all(name.as_bytes())?;
    pointer.as_file().sync_all()?;
    fs::rename(next, &target)?;
    if let Err(err) = pointer.persist(dir.join(CURRENT)) {
        let _ = fs::rename(&target, next);
        return Err(err.into());
    }
    Ok(())
}

fn promote(dir: &Path, active: &Path, next: &Path) -> Result<()> {
    let staging = tempfile::Builder::new()
        .prefix(".rebuild-")
        .tempdir_in(dir)?;
    let previous = staging.path().join("previous");
    if active.try_exists()? {
        ensure!(
            active.symlink_metadata()?.is_dir()
                && (active.join("meta.json").is_file()
                    || active.join(".managed.json").is_file()
                    || fs::read_dir(active)?.next().is_none()),
            "无法识别已有索引目录"
        );
        if let Err(err) = fs::rename(active, &previous) {
            // Windows 拒绝访问（5）或共享冲突（32）时尝试切换目录。
            if cfg!(windows) && matches!(err.raw_os_error(), Some(5 | 32)) {
                return promote_alternate(dir, active, next);
            }
            return Err(err.into());
        }
    }
    if let Err(err) = fs::rename(next, active) {
        if previous.exists() && fs::rename(&previous, active).is_err() {
            let _ = staging.keep();
        }
        return Err(err.into());
    }
    Ok(())
}

/// 增量按原文提交序号读取。完整重建按文档编号从已提交的断点之后继续。
pub fn synchronize<I: IntoIterator<Item = Change>>(
    dir: &Path,
    seq: i64,
    rows: impl FnOnce(Option<i64>, i64) -> Result<I>,
) -> Result<usize> {
    let path = active_path(dir)?;
    if let Ok((index, meta)) = open(&path)
        && meta.last_id.is_none()
        && meta.seq <= seq
        && index.reader().is_ok()
    {
        if dir.join(CURRENT).try_exists()? {
            let old = dir.join(other_name(&path));
            if old.exists() {
                // 已成功打开新索引，旧快照释放后可在下一次同步时回收。
                let _ = retire(dir, &old);
            }
        }
        if meta.seq == seq {
            return Ok(0);
        }
        return write(index, seq, rows(Some(meta.seq), 0)?, None, false);
    }
    rebuild(dir, seq, rows)
}

/// 调用者持有索引写入权。仅在增量任务已空闲且预留空间充足时整理已提交段。
pub fn merge_idle(dir: &Path) -> Result<bool> {
    let path = active_path(dir)?;
    let (index, payload) = open(&path)?;
    let ids = index.searchable_segment_ids()?;
    if payload.last_id.is_some()
        || ids.len() <= 8
        || fs4::available_space(dir)? < footprint(&path)?.saturating_mul(3)
    {
        return Ok(false);
    }
    index.tokenizers().register("tri", Trigram);
    let mut writer: IndexWriter = index.writer_with_num_threads(1, 32 << 20)?;
    writer.set_merge_policy(Box::new(NoMergePolicy));
    writer.merge(&ids).wait()?;
    writer.wait_merging_threads()?;
    Ok(true)
}

/// 主动修复时使用新段，不复用当前可能损坏的索引。
pub fn rebuild<I: IntoIterator<Item = Change>>(
    dir: &Path,
    seq: i64,
    rows: impl FnOnce(Option<i64>, i64) -> Result<I>,
) -> Result<usize> {
    let path = active_path(dir)?;
    let next = dir.join("index-next");
    let size = footprint(&path)?;
    let (index, after) = stage(&next, seq)?;
    let count = if let Some(start) = after {
        let free = fs4::available_space(dir)?.saturating_add(footprint(&next)?);
        let merge = can_merge(size, free)?;
        write(index, seq, rows(None, start)?, after, merge)?
    } else {
        drop(index);
        0
    };
    let (built, payload) = open(&next)?;
    ensure!(
        payload.seq == seq && payload.last_id.is_none(),
        "重建尚未完成"
    );
    built.reader()?;
    drop(built);
    promote(dir, &path, &next)?;
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tantivy::{DocSet, TERMINATED, postings::Postings};

    #[test]
    fn reads_buckets_and_scalar_lengths_after_merging() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let counts = [1, 2, 3, 4, 5, 8, 9, 16, 17, 65];
        synchronize(dir.path(), 10, |_, _| {
            Ok(counts
                .into_iter()
                .enumerate()
                .map(|(i, count)| Ok((i as i64 + 1, Some("ＡBç😀".repeat(count))))))
        })?;
        let candidates = Candidates::open(dir.path(), 10)?;
        assert_eq!(
            candidates.lengths()?.unwrap(),
            counts
                .iter()
                .enumerate()
                .map(|(i, &n)| (i as i64 + 1, (4 * n) as u32))
                .collect::<Vec<_>>()
        );
        let segments = candidates.searcher.segment_readers();
        assert_eq!(segments.len(), 1);
        let seg = &segments[0];
        let term = Term::from_field_text(candidates.body, "ABÇ");
        let mut postings = seg
            .inverted_index(candidates.body)?
            .read_postings(&term, IndexRecordOption::WithFreqs)?
            .unwrap();
        let ids = seg.fast_fields().i64("id")?;
        let mut buckets = [0; 10];
        while postings.doc() != TERMINATED {
            buckets[ids.first(postings.doc()).unwrap() as usize - 1] = postings.term_freq();
            postings.advance();
        }
        assert_eq!(buckets, [1, 2, 3, 3, 4, 4, 5, 5, 6, 8]);
        let (_, meta) = open(&dir.path().join("index"))?;
        assert_eq!(
            (meta.seq, meta.norm, meta.format, meta.last_id),
            (10, text::NORM_VERSION, FORMAT, None)
        );
        Ok(())
    }

    #[test]
    fn legacy_survives_failure_and_stale_checkpoint_is_replaced() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let old = root.join("index");
        fs::create_dir(&old)?;
        let index = Index::create_in_dir(&old, schema(true))?;
        index.tokenizers().register("tri", Trigram);
        let mut writer: IndexWriter = index.writer_with_num_threads(1, 32 << 20)?;
        let mut doc = TantivyDocument::default();
        doc.add_i64(index.schema().get_field("id")?, 1);
        doc.add_text(index.schema().get_field("body")?, "旧文档");
        writer.add_document(doc)?;
        let mut pending = writer.prepare_commit()?;
        pending.set_payload("1");
        pending.commit()?;
        writer.wait_merging_threads()?;
        let legacy = Candidates::open(root, 1)?;
        assert!(legacy.lengths()?.is_none());
        let fail = synchronize(root, 1, |_, _| Ok([Err(anyhow::anyhow!("测试中断"))]));
        assert!(fail.is_err());
        assert_eq!(
            Candidates::open(root, 1)?.ids(&Plan::Lit("旧文档".into()))?,
            [1]
        );
        synchronize(root, 2, |since, after| {
            assert_eq!((since, after), (None, 0));
            Ok([Ok((2, Some("新文档".into())))])
        })?;
        assert_eq!(Candidates::open(root, 2)?.ids(&Plan::All)?, [2]);
        assert_eq!(legacy.ids(&Plan::All)?, [1]);
        Ok(())
    }

    #[test]
    fn complete_checkpoint_without_active_index_can_be_promoted() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        synchronize(root, 1, |_, _| Ok([Ok((1, Some("恢复资料".into())))]))?;
        let next = root.join("index-next");
        fs::rename(root.join(PRIMARY), &next)?;
        let before = Candidates::open(root, 1);
        if cfg!(windows) {
            assert!(before.is_err());
        }
        assert_eq!(
            synchronize(root, 1, |_, _| -> Result<[Change; 0]> {
                panic!("应直接切换已完成的索引")
            })?,
            0
        );
        assert!(!next.exists());
        assert_eq!(Candidates::open(root, 1)?.ids(&Plan::All)?, [1]);
        Ok(())
    }

    #[test]
    fn alternate_promotion_preserves_readers_and_resumes_incremental_writes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let primary = root.join(PRIMARY);
        let alternate = root.join(ALTERNATE);
        let next = root.join("index-next");
        let build =
            |dir: &Path, id| synchronize(dir, id, |_, _| Ok([Ok((id, Some("测试正文".into())))]));
        build(root, 1)?;
        fs::remove_file(primary.join(MARKER))?; // 模拟没有归属标记的旧版目录。
        let old = Candidates::open(root, 1)?;
        let scratch = tempfile::tempdir_in(root)?;
        build(scratch.path(), 2)?;
        fs::rename(scratch.path().join(PRIMARY), &next)?;
        promote_alternate(root, &primary, &next)?;
        assert_eq!(active_path(root)?, alternate);
        assert_eq!(old.ids(&Plan::All)?, [1]);
        let current = Candidates::open(root, 2)?;
        assert_eq!(current.ids(&Plan::All)?, [2]);
        drop(old);
        synchronize(root, 3, |since, _| {
            assert_eq!(since, Some(2));
            Ok([Ok((3, Some("新增资料".into())))])
        })?;
        assert!(!primary.exists());
        assert_eq!(Candidates::open(root, 3)?.ids(&Plan::All)?, [2, 3]);
        assert!(!merge_idle(root)?);
        build(scratch.path(), 4)?;
        fs::rename(scratch.path().join(PRIMARY), &next)?;
        promote_alternate(root, &alternate, &next)?;
        assert_eq!(current.ids(&Plan::All)?, [2]);
        assert_eq!(active_path(root)?, primary);
        assert_eq!(Candidates::open(root, 4)?.ids(&Plan::All)?, [4]);
        Ok(())
    }

    #[test]
    fn alternate_promotion_rejects_foreign_directories_and_invalid_pointers() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        synchronize(root, 1, |_, _| Ok([Ok((1, Some("旧文件".into())))]))?;
        let alternate = root.join(ALTERNATE);
        fs::create_dir(&alternate)?;
        fs::write(alternate.join("keep"), b"keep")?;
        assert!(promote_alternate(root, &root.join(PRIMARY), &root.join("index-next")).is_err());
        assert_eq!(fs::read(alternate.join("keep"))?, b"keep");
        assert_eq!(Candidates::open(root, 1)?.ids(&Plan::All)?, [1]);
        fs::write(root.join(CURRENT), "../other")?;
        assert!(Candidates::open(root, 1).is_err());
        assert!(synchronize(root, 1, |_, _| Ok([])).is_err());
        Ok(())
    }

    #[test]
    fn incremental_segments_wait_for_idle_and_keep_both_snapshots() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        for id in 1..=9 {
            synchronize(root, id, |_, _| Ok([Ok((id, Some("测试资料".into())))]))?;
            if id == 8 {
                assert!(!merge_idle(root)?);
            }
        }
        let before = Candidates::open(root, 9)?;
        assert_eq!(before.searcher.segment_readers().len(), 9);
        assert!(merge_idle(root)?);
        let after = Candidates::open(root, 9)?;
        assert_eq!(after.searcher.segment_readers().len(), 1);
        for snapshot in [before, after] {
            assert_eq!(
                snapshot.ids(&Plan::Lit("测试资料".into()))?,
                (1..=9).collect::<Vec<_>>()
            );
        }
        assert!(!merge_idle(root)?);
        Ok(())
    }

    #[test]
    fn checks_storage_boundaries_and_preserves_foreign_directories() -> Result<()> {
        assert!(can_merge(100, 149).is_err());
        assert!(!can_merge(100, 150)?);
        assert!(!can_merge(100, 299)?);
        assert!(can_merge(100, 300)?);
        let dir = tempfile::tempdir()?;
        let next = dir.path().join("index-next");
        fs::create_dir(&next)?;
        fs::write(next.join("keep"), b"keep")?;
        assert!(synchronize(dir.path(), 0, |_, _| Ok([])).is_err());
        assert_eq!(fs::read(next.join("keep"))?, b"keep");
        Ok(())
    }
}
