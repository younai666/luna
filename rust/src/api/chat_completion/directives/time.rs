use crate::api::chat_completion::ChatTimeContextDto;
use crate::chat_time::{parse_message_time, MessageGap, MessageTime};
use chrono::TimeDelta;
use serde::Serialize;

pub(super) const LOCAL_TIME_TAG: &str = "LOCAL_TIME";

pub(super) const HISTORY_TIME_TAG: &str = "CHAT_TIME";

// Matches the chat feed's separator for dated, forward-moving messages.
pub(in crate::api::chat_completion) const CHAT_SEPARATOR_GAP: TimeDelta = TimeDelta::minutes(20);

pub(in crate::api::chat_completion) const TIMELINE_GUIDANCE: &str = "[[CHAT_TIME:…]] 是紧随其后的气泡的本地发送时间。time_gap 表示上一条气泡发出到本轮第一条用户气泡发出的间隔。事情何时发生、持续多久，以对话中提到的线索为准。随语境接话或翻篇。";

pub(in crate::api::chat_completion) const LOCAL_TIME_GUIDANCE: &str =
    "[[LOCAL_TIME:…]] 是设备本地时间。聊到时间、日期或约定时才参考；对方的作息、所在地和天气另以对话线索为准。";

pub(in crate::api::chat_completion) fn local_time_note(local_time: &str) -> String {
    format!("[[{LOCAL_TIME_TAG}:{local_time}]]")
}

pub(in crate::api::chat_completion) fn history_time_note(time: MessageTime) -> String {
    format!("[[{HISTORY_TIME_TAG}:{}]]", absolute_local_minute(time))
}

fn absolute_local_minute(time: MessageTime) -> String {
    time.format("%Y-%m-%d %H:%M").to_string()
}

fn current_message_gap(context: &ChatTimeContextDto) -> Option<MessageGap> {
    if context.is_first_turn {
        return None;
    }
    MessageGap::between(
        parse_message_time(context.previous_message_at.as_deref()),
        parse_message_time(context.current_message_at.as_deref()),
    )
}

#[derive(Serialize)]
pub(in crate::api::chat_completion) struct TimeGapNote {
    pub(in crate::api::chat_completion::directives) previous_at: String,
    pub(in crate::api::chat_completion::directives) current_at: String,
    pub(in crate::api::chat_completion::directives) elapsed: String,
}

impl TimeGapNote {
    pub(in crate::api::chat_completion) fn elapsed_text(&self) -> &str {
        &self.elapsed
    }
}

pub(in crate::api::chat_completion) fn time_gap_note(
    context: &ChatTimeContextDto,
) -> Option<TimeGapNote> {
    let gap = current_message_gap(context).filter(|gap| gap.is_break(CHAT_SEPARATOR_GAP))?;
    Some(TimeGapNote {
        previous_at: absolute_local_minute(gap.previous),
        current_at: absolute_local_minute(gap.current),
        elapsed: format_elapsed(gap.elapsed),
    })
}

fn format_elapsed(elapsed: TimeDelta) -> String {
    let minutes = elapsed.num_minutes();
    if minutes == 0 {
        return "不到1分钟".into();
    }
    let (amount, unit, remainder, minor_unit) = if elapsed.num_days() > 0 {
        (elapsed.num_days(), "天", elapsed.num_hours() % 24, "小时")
    } else if elapsed.num_hours() > 0 {
        (elapsed.num_hours(), "小时", minutes % 60, "分钟")
    } else {
        (minutes, "分钟", 0, "")
    };
    if remainder == 0 {
        format!("{amount}{unit}")
    } else {
        format!("{amount}{unit}{remainder}{minor_unit}")
    }
}

pub(in crate::api::chat_completion) fn needs_local_time(context: &ChatTimeContextDto) -> bool {
    context.is_first_turn
        || mentions_calendar_time(&context.current_user_text)
        || current_message_gap(context).is_some_and(|gap| gap.is_break(TimeDelta::hours(2)))
}

fn mentions_calendar_time(text: &str) -> bool {
    if !text.is_ascii() {
        let bytes = text.as_bytes();
        for (idx, ch) in text.char_indices() {
            if matches!(ch, '点' | '點' | '时' | '時' | '月' | '日' | '号' | '號')
                && idx > 0
                && bytes[idx - 1].is_ascii_digit()
            {
                return true;
            }
            let candidates: &[&str] = match ch {
                '今' => &["今天", "今日", "今晚", "今早"],
                '昨' => &["昨天", "昨晚"],
                '前' => &["前天"],
                '明' => &["明天", "明早", "明晚"],
                '后' => &["后天"],
                '後' => &["後天"],
                '早' => &["早上"],
                '上' => &["上午", "上周", "上个月"],
                '中' => &["中午"],
                '下' => &["下午", "下周", "下个月"],
                '晚' => &["晚上"],
                '凌' => &["凌晨"],
                '半' => &["半夜"],
                '几' => &["几点", "几号"],
                '点' => &["点钟"],
                '时' => &["时间"],
                '日' => &["日期", "日程"],
                '什' => &["什么时候"],
                '哪' => &["哪天"],
                '星' => &["星期"],
                '周' => &[
                    "周几", "周末", "周一", "周二", "周三", "周四", "周五", "周六", "周日", "周天",
                ],
                '这' => &["这周", "这个月"],
                '礼' => &["礼拜"],
                '月' => &["月底"],
                '约' => &["约定", "约好", "预约"],
                '改' => &["改期", "改天"],
                _ => continue,
            };
            let rest = &text[idx..];
            if candidates.iter().any(|cue| rest.starts_with(cue)) {
                return true;
            }
        }
    }

    if text.bytes().any(|b| b.is_ascii_alphabetic()) {
        let mut previous = "";
        for word in text
            .split(|ch: char| !ch.is_ascii_alphanumeric())
            .filter(|word| !word.is_empty())
        {
            let is_hour = |digits: &str| {
                digits
                    .parse::<u8>()
                    .is_ok_and(|hour| (1..=12).contains(&hour))
            };
            let mut lower_buf = [0u8; 16];
            let lower = if word.len() <= lower_buf.len() {
                for (dst, &src) in lower_buf.iter_mut().zip(word.as_bytes()) {
                    *dst = src.to_ascii_lowercase();
                }
                std::str::from_utf8(&lower_buf[..word.len()]).unwrap_or("")
            } else {
                ""
            };
            let matched = matches!(
                lower,
                "today"
                    | "yesterday"
                    | "tomorrow"
                    | "tonight"
                    | "noon"
                    | "midnight"
                    | "weekend"
                    | "monday"
                    | "tuesday"
                    | "wednesday"
                    | "thursday"
                    | "friday"
                    | "saturday"
                    | "sunday"
                    | "appointment"
                    | "schedule"
                    | "reschedule"
                    | "calendar"
                    | "deadline"
                    | "timezone"
            ) || (matches!(
                lower,
                "time"
                    | "date"
                    | "day"
                    | "morning"
                    | "afternoon"
                    | "evening"
                    | "night"
                    | "week"
                    | "month"
                    | "year"
                    | "can"
                    | "could"
                    | "should"
                    | "will"
                    | "do"
                    | "did"
                    | "are"
                    | "is"
            ) && (matches!(lower, "time" | "date" | "day")
                && (previous.eq_ignore_ascii_case("what")
                    || previous.eq_ignore_ascii_case("which"))
                || matches!(
                    lower,
                    "morning" | "afternoon" | "evening" | "night" | "week" | "month" | "year"
                ) && (previous.eq_ignore_ascii_case("this")
                    || previous.eq_ignore_ascii_case("next")
                    || previous.eq_ignore_ascii_case("last"))
                || matches!(
                    lower,
                    "can" | "could" | "should" | "will" | "do" | "did" | "are" | "is"
                ) && previous.eq_ignore_ascii_case("when")))
                || (matches!(lower, "am" | "pm") && is_hour(previous))
                || (word.len() > 2
                    && (word[word.len() - 2..].eq_ignore_ascii_case("am")
                        || word[word.len() - 2..].eq_ignore_ascii_case("pm"))
                    && is_hour(&word[..word.len() - 2]));
            if matched {
                return true;
            }
            previous = word;
        }
    }

    if !text.bytes().any(|b| b.is_ascii_digit())
        || !text
            .bytes()
            .any(|b| matches!(b, b':' | b'-' | b'/') || b == 0xef)
    {
        return false;
    }
    const SEPARATORS: [char; 4] = [':', '：', '-', '/'];
    text.split(|ch: char| !ch.is_ascii_digit() && !SEPARATORS.contains(&ch))
        .map(|part| part.trim_matches(SEPARATORS))
        .filter(|part| !part.is_empty())
        .any(|part| {
            part.split_once([':', '：'])
                .is_some_and(|(hours, minutes)| {
                    hours.len() <= 2
                        && minutes.len() == 2
                        && hours.parse::<u8>().is_ok_and(|hour| hour < 24)
                        && minutes.parse::<u8>().is_ok_and(|minute| minute < 60)
                })
                || chrono::NaiveDate::parse_from_str(part, "%Y-%m-%d").is_ok()
                || part.split_once('/').is_some_and(|(month, day)| {
                    month
                        .parse::<u8>()
                        .is_ok_and(|month| (1..=12).contains(&month))
                        && day.parse::<u8>().is_ok_and(|day| (1..=31).contains(&day))
                })
        })
}
