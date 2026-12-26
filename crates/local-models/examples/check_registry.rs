// SPDX-License-Identifier: AGPL-3.0-only
//! 使用公开权重和临时目录验证导入、断开、替换和删除，输出不含路径。
use local_models::{self as registry, BGE, CustomModel, E5, Kind, State, preset};
use std::{fs, path::PathBuf};

fn main() -> Result<(), &'static str> {
    let source = PathBuf::from(std::env::args_os().nth(1).ok_or("请指定公开模型目录")?)
        .canonicalize()
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    let model = data.join("test.onnx");
    let tokenizer = data.join("tokens.json");
    fs::copy(source.join("bge/model.onnx"), &model).unwrap();
    fs::copy(source.join("bge/tokenizer.json"), &tokenizer).unwrap();
    let input = |copy| CustomModel::Embedding {
        name: "本地测试".into(),
        model: model.clone(),
        tokenizer: tokenizer.clone(),
        copy,
        options: preset(BGE).unwrap(),
    };
    let id = registry::add(data, input(true))?;
    registry::select(data, Kind::Embedding, Some(&id))?;
    fs::rename(&model, data.join("moved")).unwrap();
    assert_eq!(registry::embedding(data)?.unwrap().1.trial()?, 512);
    registry::remove(data, Kind::Embedding, &id)?;
    assert_eq!(
        fs::read_dir(data.join("models/imported")).unwrap().count(),
        0
    );
    assert!(tokenizer.is_file());
    println!("BGE fp32 导入副本、移走原件和移除副本通过");
    fs::copy(source.join("mini/model_int8.onnx"), &model).unwrap();
    fs::copy(source.join("mini/tokenizer.json"), &tokenizer).unwrap();
    let mini = CustomModel::Embedding {
        name: "MiniLM".into(),
        model: model.clone(),
        tokenizer: tokenizer.clone(),
        copy: true,
        options: preset(E5).unwrap(),
    };
    let id = registry::add(data, mini)?;
    registry::select(data, Kind::Embedding, Some(&id))?;
    assert_eq!(registry::embedding(data)?.unwrap().1.trial()?, 384);
    registry::remove(data, Kind::Embedding, &id)?;
    println!("MiniLM 导入和试算通过");
    fs::copy(source.join("bge/model_int8.onnx"), &model).unwrap();
    fs::copy(source.join("bge/tokenizer.json"), &tokenizer).unwrap();
    let id = registry::add(data, input(false))?;
    registry::select(data, Kind::Embedding, Some(&id))?;
    let old = registry::embedding(data)?.unwrap().0;
    fs::rename(&model, data.join("offline")).unwrap();
    assert!(registry::embedding(data).is_err());
    let s = registry::status(data)?;
    assert_eq!(s.models.last().unwrap().state, State::Unreachable);
    assert_eq!(s.embedding.as_deref(), Some(id.as_str()));
    fs::rename(data.join("moved"), &model).unwrap();
    registry::initialize(data)?;
    let s = registry::status(data)?;
    let changed = s.models.last().unwrap();
    assert_eq!(changed.state, State::Changed);
    assert_ne!(changed.id, id);
    assert_eq!(s.embedding.as_ref(), Some(&changed.id));
    assert_ne!(registry::embedding(data)?.unwrap().0, old);
    registry::select(data, Kind::Embedding, Some(&changed.id))?;
    registry::remove(data, Kind::Embedding, &changed.id)?;
    assert!(model.is_file() && tokenizer.is_file());
    println!("自定义路径离线暂停、恢复、模型键更新和只移除记录通过");
    let mut invalid = fs::read(&model).unwrap();
    for i in 0..invalid.len() - 14 {
        if &invalid[i..i + 14] == b"attention_mask" {
            invalid[i] = b'b';
        }
    }
    fs::write(&model, invalid).unwrap();
    assert_eq!(
        registry::add(data, input(false)).unwrap_err(),
        "缺少 attention_mask 输入"
    );
    assert_eq!(registry::status(data)?.models.len(), 4);
    println!("缺少 attention_mask 的模型已拒绝");
    let ocr = source.join("ocr");
    let dict = data.join("dict.txt");
    fs::copy(ocr.join("ppocrv6_dict.txt"), &dict).unwrap();
    let input = |copy| CustomModel::Ocr {
        name: "识别测试".into(),
        det: ocr.join("pp-ocrv6_small_det.onnx"),
        rec: ocr.join("pp-ocrv6_small_rec.onnx"),
        dict: dict.clone(),
        copy,
    };
    let id = registry::add(data, input(true))?;
    registry::select(data, Kind::Ocr, Some(&id))?;
    registry::recognizer(data, &id)?;
    registry::remove(data, Kind::Ocr, &id)?;
    assert!(dict.is_file());
    println!("文字识别导入副本、选择、加载和移除通过");
    let id = registry::add(data, input(false))?;
    registry::select(data, Kind::Ocr, Some(&id))?;
    assert_eq!(registry::ocr_engine(data)?, (id.clone(), true));
    registry::recognizer(data, &id)?;
    fs::write(&dict, "X\n").unwrap();
    assert!(registry::ocr_engine(data).is_err());
    assert!(registry::recognizer(data, &id).is_err());
    registry::remove(data, Kind::Ocr, &id)?;
    assert_eq!(fs::read_to_string(dict).unwrap(), "X\n");
    println!("自定义识别引擎加载、字典损坏停用和原件保护通过");
    Ok(())
}
