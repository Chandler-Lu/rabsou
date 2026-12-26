// SPDX-License-Identifier: AGPL-3.0-only
use super::{Flags, Result};
use regex_syntax::hir::{Hir, HirKind};
use time::Date;
const DATE: &str = "请使用有效的 YYYY-MM-DD 本机日期。";
const COMPLEX: &str = "正则过于复杂";

fn date(s: &str) -> Result<Date> {
    if s.len() != 10
        || !s.is_ascii()
        || !s.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 4 | 7) {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
    {
        return Err(DATE);
    }
    let year = s[..4].parse().map_err(|_| DATE)?;
    let month = s[5..7]
        .parse::<u8>()
        .map_err(|_| DATE)?
        .try_into()
        .map_err(|_| DATE)?;
    let day = s[8..].parse().map_err(|_| DATE)?;
    Date::from_calendar_date(year, month, day).map_err(|_| DATE)
}

fn start(day: Date) -> Result<i64> {
    indexer::facets::midnight(day.year(), day.month() as i32, day.day() as i32).ok_or(DATE)
}

pub(super) fn dates(from: Option<&str>, to: Option<&str>) -> Result<(Option<i64>, Option<i64>)> {
    let first = from.map(|s| start(date(s)?)).transpose()?;
    let last = to
        .map(|s| start(date(s)?.next_day().ok_or(DATE)?).map(|value| value - 1))
        .transpose()?;
    if first.zip(last).is_some_and(|(a, b)| a > b) {
        return Err("开始日期晚于结束日期。");
    }
    Ok((first, last))
}

pub(super) fn modified(millis: u64) -> Result<String> {
    let [y, m, d, ..] = indexer::facets::local_time(millis).ok_or(DATE)?;
    Ok(format!("{y:04}-{m:02}-{d:02}"))
}

fn nested(hir: &Hir, inside: bool) -> bool {
    let repeat = matches!(hir.kind(), HirKind::Repetition(_));
    (repeat && inside)
        || hir
            .kind()
            .subs()
            .iter()
            .any(|h| nested(h, inside || repeat))
}

pub(super) fn query(input: &str, regex: bool) -> Result<search::Query> {
    if regex {
        let hir = regex_syntax::parse(input).map_err(|_| "请检查正则表达式。")?;
        if nested(&hir, false) {
            return Err(COMPLEX);
        }
    }
    search::parse(
        input,
        Flags {
            regex,
            ..Default::default()
        },
    )
    .map_err(|e| {
        if !regex {
            "请至少提供一个有效的非排除词。"
        } else if e.contains("size limit") {
            COMPLEX
        } else {
            "请检查正则表达式。"
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_dates_include_the_entire_last_day() {
        for day in ["2024-02-29", "2025-03-09", "2025-11-02", "2026-12-31"] {
            let (Some(a), Some(b)) = dates(Some(day), Some(day)).unwrap() else {
                panic!()
            };
            assert_eq!(modified(a as u64).unwrap(), day);
            assert_eq!(modified(b as u64).unwrap(), day);
            assert_ne!(modified(b as u64 + 1).unwrap(), day);
        }
        for bad in [
            "2026-2-02",
            "2025-02-29",
            "2026-04-31",
            "2026-12-+3",
            "xxxx-01-01",
        ] {
            assert!(dates(Some(bad), None).is_err());
        }
        assert!(dates(Some("2026-12-31"), Some("2026-01-01")).is_err());
    }

    #[test]
    fn nested_or_large_repetitions_are_rejected() {
        for s in ["(a+)+", "(a{999}){999}", "a{100000000}"] {
            assert_eq!(query(s, true).err(), Some(COMPLEX))
        }
        assert!(query("验收[0-9]{2}", true).is_ok());
    }
}
