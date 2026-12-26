// SPDX-License-Identifier: AGPL-3.0-only
//! 用公开模型验证自定义识别、字典不匹配和断点续传。
use ocr::{
    Recognizer,
    models::{self, Model, Stream},
};
use std::{
    fs::{self, File},
    io::{Seek, SeekFrom},
    path::PathBuf,
};

fn main() -> Result<(), &'static str> {
    let source = PathBuf::from(std::env::args_os().nth(1).ok_or("缺少模型目录")?);
    for model in [Model::Medium, Model::Small] {
        let [det, rec, dict] = model
            .assets()
            .map(|a| fs::read(source.join(a.name)).unwrap());
        Recognizer::custom(det.clone(), rec.clone(), &dict, true)?;
        assert_eq!(
            Recognizer::custom(det, rec, b"X\n", true).err(),
            Some("字典行数与识别模型不符")
        );
        println!("识别试运行 {model:?} 通过，错配字典已拒绝");
    }
    let tmp = tempfile::tempdir().map_err(|_| "无法建立临时目录")?;
    let dir = tmp.path();
    let model = Model::Small;
    let mut resumed = 0;
    let mut fetch = |asset: models::Asset, offset| {
        resumed += offset;
        let mut file = File::open(source.join(asset.name)).unwrap();
        file.seek(SeekFrom::Start(offset)).unwrap();
        Ok(Stream {
            offset,
            body: Box::new(file),
        })
    };
    let assets = model.assets();
    let dest = models::directory(dir);
    assert!(models::download(&dest, &assets, &mut fetch, |p| p.done < 1_000_000).is_err());
    assert!(model.verified(dir).is_none());
    models::download(&dest, &assets, fetch, |_| true)?;
    assert!(model.verified(dir).is_some());
    assert!(resumed >= 1_000_000);
    println!("恢复下载 Small 续传偏移={resumed} 校验通过");
    Ok(())
}
