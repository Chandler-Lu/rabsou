// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use unicode_normalization::UnicodeNormalization;

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FieldKind {
    Text,
    Number,
    Money,
    Date,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Field {
    pub name: String,
    pub hint: String,
    pub kind: FieldKind,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Cell {
    pub value: Option<String>,
    pub id: Option<String>,
    pub quote: Option<String>,
    pub reason: Option<String>,
}
impl Cell {
    fn empty(reason: &str) -> Self {
        Self {
            value: None,
            id: None,
            quote: None,
            reason: Some(reason.chars().take(200).collect()),
        }
    }
}

pub fn validate_fields(fields: &[Field]) -> Result<()> {
    let mut names = BTreeSet::new();
    if !(1..=12).contains(&fields.len())
        || fields.iter().any(|f| {
            f.name.trim().is_empty()
                || f.name.trim() != f.name
                || f.name.chars().count() > 64
                || f.hint.chars().count() > 256
                || !names.insert(&f.name)
        })
    {
        return Err("请填写 1 至 12 个名称不同的字段");
    }
    Ok(())
}

fn verify(field: &Field, raw: &Value, sources: &[Reference]) -> Cell {
    let value = match &raw["value"] {
        Value::String(s) => s.trim().to_owned(),
        Value::Number(n) => n.to_string(),
        _ => {
            return Cell::empty(
                raw["reason"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("没有找到依据"),
            );
        }
    };
    if value.is_empty() || value.chars().count() > 2000 {
        return Cell::empty("没有找到依据");
    }
    let id = raw["id"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| raw["id"].to_string());
    let Some(quote) = sources
        .iter()
        .find(|s| s.id == id)
        .and_then(|source| review::original(&source.body, raw["quote"].as_str()?))
    else {
        return Cell::empty("引文未在原文中找到");
    };
    if !matches!(field.kind, FieldKind::Text) {
        let data = numbers::values(&value);
        let normalize = |s: &str| s.nfkc().filter(|c| !c.is_whitespace()).collect::<String>();
        if data.len() != 1
            || normalize(&data[0].0) != normalize(&value)
            || matches!(field.kind, FieldKind::Date) != data[0].1.starts_with("date:")
            || !numbers::keys(&quote).contains(&data[0].1)
        {
            return Cell::empty("数值与引文不一致");
        }
    }
    Cell {
        value: Some(value),
        id: Some(id),
        quote: Some(quote),
        reason: None,
    }
}

pub fn extract_cells(
    raw: &str,
    fields: &[Field],
    sources: &[Reference],
) -> Result<BTreeMap<String, Cell>> {
    validate_fields(fields)?;
    let data: Value = serde_json::from_str(raw).map_err(|_| BAD)?;
    let values = data["fields"].as_object().ok_or(BAD)?;
    Ok(fields
        .iter()
        .map(|field| {
            (
                field.name.clone(),
                verify(
                    field,
                    values.get(&field.name).unwrap_or(&Value::Null),
                    sources,
                ),
            )
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid_quotes_and_inconsistent_numbers_leave_empty_cells() {
        let fields:Vec<Field>=serde_json::from_value(json!([
            {"name":"金额","hint":"","kind":"money"},{"name":"日期","hint":"","kind":"date"},{"name":"比例","hint":"","kind":"number"},
            {"name":"名称","hint":"","kind":"text"},{"name":"其他","hint":"","kind":"text"}
        ])).unwrap();
        let body = "合同总价 125 万元，2026年3月5日，比例 12%。";
        let refs = [Reference {
            id: "1".into(),
            body: body.into(),
            ..Default::default()
        }];
        let json = json!({"fields":{"金额":{"value":1250000,"id":1,"quote":"总价125万元"},"日期":{"value":"2026-03-05","id":"1","quote":"2026年3月5日"},
        "比例":{"value":"12","id":1,"quote":"12%"},"名称":{"value":"乙","id":2,"quote":"合同"},"其他":{"value":null,"reason":"缺少条款"}}});
        let cells = extract_cells(&json.to_string(), &fields, &refs).unwrap();
        assert_eq!(cells["金额"].quote.as_deref(), Some("总价 125 万元"));
        assert_eq!(cells["日期"].value.as_deref(), Some("2026-03-05"));
        assert_eq!(cells["比例"].reason.as_deref(), Some("数值与引文不一致"));
        assert_eq!(cells["名称"].reason.as_deref(), Some("引文未在原文中找到"));
        assert_eq!(cells["其他"].reason.as_deref(), Some("缺少条款"));
        assert!(validate_fields(&[fields[0].clone(), fields[0].clone()]).is_err());
        assert!(extract_cells("[]", &fields, &refs).is_err());
    }
}
