// SPDX-License-Identifier: AGPL-3.0-only
//! 只终止此测试创建的子进程。让生产写入器在相同临时库里连续恢复五次。
#[path = "../../../tests/release/personal.rs"]
mod personal;
use anyhow::Result;
use index::{Candidates, Plan, synchronize};
use std::{
    fs,
    path::Path,
    process::Command,
    time::{Duration, Instant},
};
use store as database;

const TOTAL: i64 = 100_003;

fn rows(after: i64, stop: Option<i64>) -> impl Iterator<Item = Result<(i64, Option<String>)>> {
    (after + 1..=TOTAL).map(move |id| {
        if Some(id) == stop {
            fs::write("signal", after.to_string())?;
            fs::rename("signal", "ready")?;
            std::thread::sleep(Duration::from_secs(60));
        }
        Ok((id, Some(format!("测试正文{id}"))))
    })
}

#[test]
fn writes_until_interrupted() -> Result<()> {
    let Ok(value) = std::env::var("RABSOU_TEST_STOP_AT") else {
        return Ok(());
    };
    let next = value.parse()?;
    synchronize(Path::new("."), TOTAL, |since, after| {
        assert!(since.is_none());
        Ok(rows(after, Some(next)))
    })?;
    anyhow::bail!("子进程未按计划结束")
}

#[test]
fn resumes_five_times_without_reading_committed_rows() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    drop(store::Writer::create(root)?);
    let preserved = personal::seed(root)?;
    let ready = root.join("ready");
    for i in 1..=5 {
        let mut child = Command::new(std::env::current_exe()?)
            .args(["--exact", "writes_until_interrupted"])
            .env("RABSOU_TEST_STOP_AT", (20_000 * i + 2).to_string())
            .current_dir(root)
            .spawn()?;
        let start = Instant::now();
        while !ready.exists() {
            if child.try_wait()?.is_some() || start.elapsed() > Duration::from_secs(90) {
                let _ = child.kill();
                let _ = child.wait();
                anyhow::bail!("未到达预期断点");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        child.kill()?;
        assert!(!child.wait()?.success());
        assert_eq!(personal::snapshot(root)?, preserved);
        assert_eq!(fs::read_to_string(&ready)?, (20_000 * (i - 1)).to_string());
        fs::remove_file(&ready)?;
        let meta: serde_json::Value =
            serde_json::from_slice(&fs::read(root.join("index-next/meta.json"))?)?;
        let payload: serde_json::Value = serde_json::from_str(meta["payload"].as_str().unwrap())?;
        assert_eq!(payload["last_id"], 20_000 * i);
        assert!(Candidates::open(root, TOTAL).is_err());
    }
    let count = synchronize(root, TOTAL, |_, after| {
        assert_eq!(after, 100_000);
        Ok(rows(after, None))
    })?;
    assert_eq!(count, 3);
    assert!(!root.join("index-next").exists());
    assert_eq!(personal::snapshot(root)?, preserved);
    let index = Candidates::open(root, TOTAL)?;
    assert_eq!(
        index.ids(&Plan::Lit("测试正".into()))?,
        (1..=TOTAL).collect::<Vec<_>>()
    );
    assert_eq!(index.lengths()?.unwrap().len(), TOTAL as usize);
    Ok(())
}
