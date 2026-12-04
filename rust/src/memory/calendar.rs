use std::collections::BTreeSet;

use chrono::{Datelike, NaiveDate, TimeDelta};

use super::input::{commitment, has};

const RELATIVE: &[(&str, i64, &str)] = &[
    ("day after tomorrow", 2, ""),
    ("day before yesterday", -2, ""),
    ("this morning", 0, " morning"),
    ("this afternoon", 0, " afternoon"),
    ("this evening", 0, " evening"),
    ("last night", -1, " evening"),
    ("tomorrow", 1, ""),
    ("yesterday", -1, ""),
    ("tonight", 0, " evening"),
    ("today", 0, ""),
    ("大后天", 3, ""),
    ("大前天", -3, ""),
    ("后天", 2, ""),
    ("後天", 2, ""),
    ("前天", -2, ""),
    ("明天", 1, ""),
    ("昨天", -1, ""),
    ("今天", 0, ""),
    ("明日", 1, ""),
    ("昨日", -1, ""),
    ("今日", 0, ""),
    ("明早", 1, "早上"),
    ("明晚", 1, "晚上"),
    ("昨晚", -1, "晚上"),
    ("昨夜", -1, "晚上"),
    ("昨早", -1, "早上"),
    ("昨晨", -1, "早上"),
    ("今晚", 0, "晚上"),
    ("今早", 0, "早上"),
    ("今晨", 0, "早上"),
];

const WEEKDAYS: [(&str, &str); 7] = [
    ("monday", "一"),
    ("tuesday", "二"),
    ("wednesday", "三"),
    ("thursday", "四"),
    ("friday", "五"),
    ("saturday", "六"),
    ("sunday", "日"),
];

pub(super) fn day(text: &str) -> Option<NaiveDate> {
    let day = NaiveDate::parse_from_str(text, "%Y-%m-%d").ok()?;
    (text.len() == 10 && day.to_string() == text).then_some(day)
}

pub(super) fn utc_day(ms: i64) -> Option<String> {
    let date = chrono::DateTime::from_timestamp_millis(ms)?.date_naive();
    (ms > 0 && (0..=9999).contains(&date.year())).then(|| date.to_string())
}

pub(super) fn shift(day: NaiveDate, offset: i64) -> Option<NaiveDate> {
    day.checked_add_signed(TimeDelta::days(offset))
        .filter(|date| (0..=9999).contains(&date.year()))
}

fn occurrences<'a>(text: &'a str, phrase: &'a str) -> impl Iterator<Item = usize> + 'a {
    let bounded = phrase.is_ascii();
    text.match_indices(phrase).filter_map(move |(at, _)| {
        (!bounded
            || (!text[..at].ends_with(|c: char| c.is_ascii_alphanumeric())
                && !text[at + phrase.len()..].starts_with(|c: char| c.is_ascii_alphanumeric())))
        .then_some(at)
    })
}

fn replace(
    text: &mut String,
    phrase: &str,
    date: NaiveDate,
    offset: i64,
    suffix: &str,
) -> Option<()> {
    let lower = text.to_ascii_lowercase();
    let matches = occurrences(&lower, phrase).collect::<Vec<_>>();
    if !matches.is_empty() {
        let replacement = format!("{}{suffix}", shift(date, offset)?);
        for at in matches.into_iter().rev() {
            text.replace_range(at..at + phrase.len(), &replacement);
        }
    }
    Some(())
}

pub(super) fn dates(text: &str) -> BTreeSet<&str> {
    text.as_bytes()
        .windows(10)
        .filter_map(|bytes| {
            if bytes[4] != b'-' || bytes[7] != b'-' {
                return None;
            }
            let text = std::str::from_utf8(bytes).ok()?;
            day(text).map(|_| text)
        })
        .collect()
}

pub(super) fn unresolved(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    RELATIVE
        .iter()
        .any(|(phrase, ..)| occurrences(&lower, phrase).next().is_some())
        || has(
            &lower,
            &[
                "上周",
                "下周",
                "本周",
                "这周",
                "上星期",
                "下星期",
                "上个月",
                "下个月",
                "这个月",
                "今年",
                "明年",
                "去年",
                "过几天",
                "天以后",
                "天后",
                "天前",
                "next week",
                "last week",
                "this week",
                "next month",
                "last month",
                "next year",
                "last year",
                "days from now",
                "days ago",
                "days later",
                "in a few days",
                "下个周末",
                "这个周末",
                "next weekend",
                "this weekend",
                "last weekend",
            ],
        )
        || (commitment(text)
            && has(&lower, &["周末", "weekend"])
            && !has(
                &lower,
                &[
                    "每周末",
                    "每个周末",
                    "周末经常",
                    "周末都会",
                    "通常周末",
                    "every weekend",
                ],
            ))
        || (commitment(text)
            && WEEKDAYS.iter().any(|(en, cn)| {
                occurrences(&lower, en).any(|at| !lower[..at].ends_with("every "))
                    || ["周", "星期", "礼拜"].iter().any(|prefix| {
                        lower
                            .match_indices(&format!("{prefix}{cn}"))
                            .any(|(at, _)| !lower[..at].ends_with('每'))
                    })
            }))
}

pub(super) struct Anchored {
    pub text: String,
    pub expires_on: Option<String>,
}

pub(super) fn anchor(raw: &str, local: Option<NaiveDate>) -> Option<Anchored> {
    let mut text = raw.trim().to_owned();
    let scheduled = commitment(raw);
    if let Some(local) = local {
        anchor_day_counts(&mut text, local)?;
        for &(phrase, delta, suffix) in RELATIVE {
            replace(&mut text, phrase, local, delta, suffix)?;
        }
        if text.contains(['周', '星', '礼']) || text.bytes().any(|ch| ch.is_ascii_alphabetic()) {
            let weekday = i64::from(local.weekday().num_days_from_monday());
            for (target, (english, chinese)) in WEEKDAYS.into_iter().enumerate() {
                let difference = target as i64 - weekday;
                for (prefix, offset) in [("last", -7), ("this", 0), ("next", 7)] {
                    replace(
                        &mut text,
                        &format!("{prefix} {english}"),
                        local,
                        difference + offset,
                        "",
                    )?;
                }
                for unit in ["周", "星期", "礼拜"] {
                    for digit in std::iter::once(chinese).chain((chinese == "日").then_some("天"))
                    {
                        for (prefix, offset) in [("上", -7), ("本", 0), ("这", 0), ("下", 7)] {
                            replace(
                                &mut text,
                                &format!("{prefix}{unit}{digit}"),
                                local,
                                difference + offset,
                                "",
                            )?;
                        }
                        if scheduled && !text.contains(&format!("每{unit}{digit}")) {
                            replace(
                                &mut text,
                                &format!("{unit}{digit}"),
                                local,
                                difference.rem_euclid(7),
                                "",
                            )?;
                        }
                    }
                }
                if scheduled
                    && !text
                        .to_ascii_lowercase()
                        .contains(&format!("every {english}"))
                {
                    replace(&mut text, english, local, difference.rem_euclid(7), "")?;
                }
            }
        }
    }
    if unresolved(&text) {
        return None;
    }
    let expires_on = if scheduled {
        dates(&text).last().map(|value| (*value).to_owned())
    } else {
        None
    };
    for date in dates(&text)
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>()
    {
        text = text
            .replace(&format!("{date}（{date}）"), &date)
            .replace(&format!("{date} ({date})"), &date);
    }
    Some(Anchored { text, expires_on })
}

fn anchor_day_counts(text: &mut String, local: NaiveDate) -> Option<()> {
    const CHINESE: &[char] = &[
        '零', '一', '两', '三', '四', '五', '六', '七', '八', '九', '十',
    ];
    let mut replacements = Vec::new();
    for (at, _) in text.match_indices('天') {
        let Some((suffix, sign)) = [("天以后", 1_i64), ("天后", 1), ("天前", -1)]
            .into_iter()
            .find(|(suffix, _)| text[at..].starts_with(suffix))
        else {
            continue;
        };
        let before = text[..at].trim_end();
        let rest = before.trim_end_matches(|c: char| c.is_ascii_digit());
        let digits = &before[rest.len()..];
        let (start, delta) = if digits.is_empty() {
            let Some((start, digit)) = before.char_indices().next_back() else {
                continue;
            };
            let Some(delta) = CHINESE
                .iter()
                .position(|c| *c == digit)
                .or((digit == '二').then_some(2))
            else {
                continue;
            };
            if before[..start]
                .ends_with(|c| CHINESE.contains(&c) || matches!(c, '二' | '百' | '千' | '万'))
            {
                continue;
            }
            (start, delta as i64)
        } else {
            let Ok(delta) = digits.parse::<i64>() else {
                continue;
            };
            (rest.len(), delta)
        };
        if (1..=365).contains(&delta) {
            replacements.push((
                start..at + suffix.len(),
                shift(local, delta * sign)?.to_string(),
            ));
        }
    }
    for (range, date) in replacements.into_iter().rev() {
        text.replace_range(range, &date);
    }
    Some(())
}
