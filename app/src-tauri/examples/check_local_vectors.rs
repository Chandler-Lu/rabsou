// SPDX-License-Identifier: AGPL-3.0-only
//! 参数为包含 bge、e5 的模型目录。仅在临时项目里验证真实索引进程。
use egress::api::{VectorAction, set_embedding};
use indexer::{Control, Monitor, MonitorEvent};
use local_models::{BGE, E5, EmbeddingCache, Kind};
use std::{fs, path::PathBuf, process::ExitCode};

fn main() -> ExitCode {
    if let Some(code) = indexer::run_child() {
        return code;
    }
    let models = PathBuf::from(std::env::args_os().nth(1).unwrap());
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("db");
    let input = tmp.path().join("docs");
    fs::create_dir(&input).unwrap();
    fs::write(input.join("a.txt"), "兔搜合成文档测试。".repeat(150)).unwrap();
    let root = indexer::add_root(&data, &input).unwrap();
    let mut monitor = Monitor::start(&data).unwrap();
    let mut sender = monitor.take_sender().unwrap();
    monitor.next_report().unwrap();
    let mut cfg = egress::load(&data).unwrap();
    cfg.policy.global = egress::Mode::Off;
    cfg.roots[0].mode = Some(egress::Mode::Off);
    cfg.policy.embedding = egress::api::Spec {
        endpoint: "https://example.invalid/v1".into(),
        model: "测试".into(),
    };
    let cfg = egress::save(&data, cfg).unwrap();
    let identity = &cfg.roots[0].identity;
    let remote = cfg.embedding_id.unwrap();
    assert!(set_embedding(&data, identity, &remote, VectorAction::Enable).is_err());
    for (name, id) in [("bge", BGE), ("e5", E5)] {
        let spec = local_models::builtin(&data, id).unwrap();
        fs::create_dir_all(&spec.dir).unwrap();
        for asset in spec.assets {
            fs::copy(
                models.join(name).join(asset.name),
                spec.dir.join(asset.name),
            )
            .unwrap();
        }
    }
    let queries = EmbeddingCache::default();
    let mut keys = Vec::new();
    for (i, id) in [BGE, E5, BGE].into_iter().enumerate() {
        local_models::select(&data, Kind::Embedding, Some(id)).unwrap();
        let cfg = egress::load(&data).unwrap();
        let key = cfg.embedding_id.unwrap();
        assert!(key.starts_with("local:"));
        assert!(set_embedding(&data, identity, &remote, VectorAction::Enable).is_err());
        let cfg = set_embedding(&data, identity, &key, VectorAction::Enable).unwrap();
        sender.send(Control::RefreshVectors).unwrap();
        let mut batches = 0;
        let parts = loop {
            match monitor.next_event().unwrap() {
                MonitorEvent::Embed(_) => panic!("本地任务发送了正文"),
                MonitorEvent::VectorError => panic!("向量化失败"),
                MonitorEvent::VectorProgress(p) if p.model == key => {
                    assert_eq!(p.root, root);
                    assert!(!p.stopped);
                    if p.done == p.total {
                        break p.parts;
                    }
                    if p.rate.is_some() {
                        batches += 1
                    }
                }
                _ => {}
            }
        };
        assert_eq!(batches == 0, i == 2);
        let session = rabsou::Session::open(&data, 1, 0).unwrap();
        let found = session
            .retrieve(
                &data,
                rabsou::RetrievalQuery {
                    text: "不存在的关键字",
                    name_only: false,
                    filter: &Default::default(),
                },
                &cfg,
                |stamp| {
                    assert_eq!(stamp, key);
                    queries.with(&data, stamp, |m| m.query("兔搜合成文档"))
                },
            )
            .unwrap();
        assert!(found.semantic && !found.passages.is_empty());
        assert!(store::egress::list(&data, None).unwrap().is_empty());
        println!(
            "轮次={} 块数={parts} 新批次={batches} 语义召回={} 正文跨进程请求=0 外发=0",
            i + 1,
            found.passages.len()
        );
        keys.push(key);
    }
    assert_eq!(store::vectors::usage(&data).unwrap().len(), 2);
    for (i, key) in keys.iter().take(2).enumerate() {
        sender.send(Control::ClearVectors(key.clone())).unwrap();
        loop {
            match monitor.next_event().unwrap() {
                MonitorEvent::VectorsCleared(model, ok) => {
                    assert_eq!(&model, key);
                    assert_eq!(ok, i == 1);
                    break;
                }
                MonitorEvent::Embed(_) | MonitorEvent::VectorError => panic!(),
                _ => {}
            }
        }
    }
    assert_eq!(store::vectors::usage(&data).unwrap().len(), 1);
    let spec = local_models::builtin(&data, BGE).unwrap();
    fs::rename(spec.dir, tmp.path().join("missing")).unwrap();
    assert!(!egress::load(&data).unwrap().local_embedding.unwrap().ready);
    assert!(queries.with(&data, &keys[0], |m| m.query("提问")).is_err());
    assert!(set_embedding(&data, identity, &remote, VectorAction::Enable).is_err());
    println!("清理未使用模型=1 拦截使用中清理=1 缺失模型回落接口=0");
    ExitCode::SUCCESS
}
