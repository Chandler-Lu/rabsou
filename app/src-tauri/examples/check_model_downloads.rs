// SPDX-License-Identifier: AGPL-3.0-only
//! 显式运行时用正式下载通道访问两套固定公开权重，临时目录退出时清理。
use local_models::{BGE, E5, Kind, builtin, embedding, select};
use ocr::models::{self, Asset, Result, Stream};

fn main() -> Result<()> {
    egress::set_system_proxy(std::env::args().any(|s| s == "--system-proxy"));
    let temp = tempfile::tempdir().map_err(|_| "无法创建临时目录")?;
    let data = temp.path();
    for (id, dim) in [(BGE, 512), (E5, 384)] {
        let b = builtin(data, id)?;
        let mut resumed = 0;
        let mut fetch = |asset: Asset, offset: u64| {
            let (start, body) = egress::download::model(id, asset.name, offset, asset.size)?;
            resumed += start;
            Ok(Stream {
                offset: start,
                body: Box::new(body),
            })
        };
        let stop = models::download(&b.dir, &b.assets, &mut fetch, |p| p.done < 1_000_000);
        if stop != Err("已停止，重新下载时将继续") {
            return stop.and(Err("停止下载失败"));
        }
        models::download(&b.dir, &b.assets, fetch, |_| true)?;
        assert!(resumed >= 1_000_000, "服务器未按断点续传");
        select(data, Kind::Embedding, Some(id))?;
        let (key, mut model) = embedding(data)?.ok_or("模型未启用")?;
        assert_eq!(key, format!("local:{id}:int8:512"));
        assert_eq!(model.trial()?, dim);
        println!("{id} 续传偏移={resumed} 文件校验通过 维度={dim}");
    }
    Ok(())
}
