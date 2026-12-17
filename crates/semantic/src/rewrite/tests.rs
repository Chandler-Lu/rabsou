// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use serde_json::json;

#[test]
fn model_output_cannot_supply_regex_paths_or_commands() {
    let mut row = json!({"must":[["OR","-起始"],["多 个词"]],"not":["-draft","待 审"],"exts":[".PDF","pdf"],"nameOnly":true});
    let plan = decode(&format!("```json\n{row}\n```")).unwrap();
    assert_eq!(plan.text, r#""OR" OR "-起始" "多 个词" -"-draft" -"待 审""#);
    assert_eq!(plan.exts, ["pdf"]);
    assert!(search::parse(&plan.text, search::Flags::default()).is_ok());
    for (name, bad) in [
        ("regex", json!(true)),
        ("rootIds", json!([9])),
        ("tool", json!("read")),
        ("must", json!([[]])),
        ("must", json!([["甲\" OR 乙"]])),
        ("exts", json!(["../doc"])),
        ("mtimeFrom", json!("2026-02-29")),
        ("nameOnly", json!("是")),
    ] {
        let mut invalid = row.clone();
        invalid[name] = bad;
        assert!(decode(&invalid.to_string()).is_none());
    }
    row["mtimeFrom"] = json!("2026-02-19");
    row["mtimeTo"] = json!("2026-01-31");
    assert!(decode(&row.to_string()).is_none());
    assert!(decode("无法生成").is_none());
    assert!(interpret("合成问题", "2026-03-01", |_, _| Ok("{}".to_owned())).is_err());
    assert!(interpret("问题", "2026-02-29", |_, _| panic!()).is_err());
}

#[test]
fn fifty_simulated_replies_compile_as_local_searches() {
    let topics = [
        "锂电池",
        "水务",
        "销售",
        "高温",
        "采购",
        "校园",
        "防汛",
        "季度",
        "预算",
        "验收",
    ];
    let mut n = 0;
    for topic in topics {
        let examples = [
            (
                format!("找有关{topic}的资料"),
                json!({"must":[[topic]],"not":[],"exts":[],"nameOnly":false}),
                topic.to_string(),
            ),
            (
                format!("仅文件名包含{topic}的 PDF，排除草稿"),
                json!({"must":[[topic]],"not":["草稿"],"exts":["pdf"],"nameOnly":true}),
                format!("{topic} -草稿"),
            ),
            (
                format!("上个月改过的{topic}方案或规划的演示文稿"),
                json!({"must":[[topic],["方案","规划"]],"not":[],"exts":["pptx","ppt"],"mtimeFrom":"2026-11-01","mtimeTo":"2026-11-30","nameOnly":false}),
                format!("{topic} 方案 OR 规划"),
            ),
            (
                format!("上周修改过的{topic}清单 Excel"),
                json!({"must":[[topic],["清单"]],"not":[],"exts":["xls","xlsx"],"mtimeFrom":"2026-12-07","mtimeTo":"2026-12-13","nameOnly":false}),
                format!("{topic} 清单"),
            ),
            (
                format!("在包含“Project A”的 Word 里找{topic}，不要内部版或测试版"),
                json!({"must":[["Project A"],[topic]],"not":["内部版","测试版"],"exts":["doc","docx"],"nameOnly":false}),
                format!("\"Project A\" {topic} -内部版 -测试版"),
            ),
        ];
        for (i, (question, reply, expected)) in examples.into_iter().enumerate() {
            let plan = interpret(&question, "2026-12-17", |instructions, input| {
                assert!(instructions.contains("2026-12-17"));
                assert_eq!(input, question);
                Ok(reply.to_string())
            })
            .unwrap();
            assert_eq!(plan.text, expected);
            assert_eq!(plan.name_only, i == 1);
            assert_eq!(plan.mtime_from.as_deref(), reply["mtimeFrom"].as_str());
            assert_eq!(plan.mtime_to.as_deref(), reply["mtimeTo"].as_str());
            assert_eq!(json!(plan.exts), reply["exts"]);
            search::parse(&plan.text, search::Flags::default()).unwrap();
            n += 1;
        }
    }
    assert_eq!(n, 50);
}

#[test]
fn smart_keeps_originals_and_queries_the_project_before_guessing() {
    let local = |text| {
        smart_query(text, "2026-12-01", |_, _| {
            panic!("常用词和缩写无需提前调用模型")
        })
        .unwrap()
    };
    for (text, expected) in [
        ("battery", "battery OR 电池"),
        ("BATTERY", "BATTERY OR 电池"),
        ("电池", "电池 OR battery"),
    ] {
        let plan = local(text);
        assert_eq!(plan.text, expected);
        assert!(plan.probe.is_none());
    }
    let plan = local(" dsth ");
    assert_eq!(plan.text, "dsth");
    assert_eq!(plan.probe.as_deref(), Some("dsth"));

    let other = smart_query("cathode", "2026-12-01", |instructions, q| {
        assert!(instructions.contains("中英文对译"));
        assert_eq!(q, "cathode");
        Ok(json!({"must":[["正极"]],"not":[],"exts":[],"nameOnly":false}).to_string())
    })
    .unwrap();
    assert_eq!(other.text, "cathode OR 正极");
    let reply =
        json!({"must":[["battery"],["DSTH"]],"not":["初稿"],"exts":["pdf"],"nameOnly":false});
    let scoped = smart_query(
        "找 dsth 项目的 battery PDF，排除初稿",
        "2026-12-01",
        |_, _| Ok(reply.to_string()),
    )
    .unwrap();
    assert_eq!(scoped.text, "DSTH battery OR 电池 -初稿");
    assert_eq!(scoped.probe.as_deref(), Some("DSTH"));
    assert_eq!(scoped.exts, ["pdf"]);
    let unsupported = smart_query("找 dsth 的文档", "2026-12-01", |_, _| {
        Ok(
            json!({"must":[["dsth","未经核对的全称"]],"not":[],"exts":[],"nameOnly":false})
                .to_string(),
        )
    })
    .unwrap();
    assert_eq!(unsupported.text, "dsth");
    assert_eq!(unsupported.probe.as_deref(), Some("dsth"));
    let unrelated = smart_query("其他资料", "2026-12-01", |_, _| Ok(reply.to_string())).unwrap();
    assert_eq!(unrelated.probe, None);
    let normal = interpret("dsth", "2026-12-01", |_, _| Ok(reply.to_string())).unwrap();
    assert_eq!(
        (normal.text.as_str(), normal.probe),
        ("battery DSTH -初稿", None)
    );
}
