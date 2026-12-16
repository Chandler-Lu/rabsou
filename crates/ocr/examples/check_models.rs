// SPDX-License-Identifier: AGPL-3.0-only
//! 用公开模型文件验证断点续传和离线导入。只打印档位和字节数。
use ocr::models::{Model, Preferences, Stream};
use std::{
    fs::File,
    io::{Seek, SeekFrom},
    path::PathBuf,
};

fn main() -> Result<(), &'static str> {
    let source = PathBuf::from(std::env::args_os().nth(1).ok_or("缺少模型目录")?);
    let temp = tempfile::tempdir().map_err(|_| "无法建立临时目录")?;
    let data = temp.path();
    for model in [Model::Medium, Model::Small] {
        model.install(data, Some(&source), |_, _| panic!(), |_| true)?;
        assert!(model.verified(data).is_some());
        let total: u64 = model.assets().iter().map(|a| a.size).sum();
        println!("离线导入 {model:?} 字节={total} 校验通过");
    }
    let tmp = tempfile::tempdir().map_err(|_| "无法建立临时目录")?;
    let dir = tmp.path();
    let model = Model::Small;
    Preferences {
        model,
        download: true,
    }
    .save(dir)?;
    let mut resumed = 0;
    let mut fetch = |asset: ocr::models::Asset, offset| {
        resumed += offset;
        let mut file = File::open(source.join(asset.name)).unwrap();
        file.seek(SeekFrom::Start(offset)).unwrap();
        Ok(Stream {
            offset,
            body: Box::new(file),
        })
    };
    assert!(
        model
            .install(dir, None, &mut fetch, |p| p.done < 1_000_000)
            .is_err()
    );
    assert!(model.verified(dir).is_none());
    model.install(dir, None, fetch, |_| true)?;
    assert!(model.verified(dir).is_some());
    assert!(resumed >= 1_000_000);
    println!("恢复下载 Small 续传偏移={resumed} 校验通过");
    Ok(())
}
