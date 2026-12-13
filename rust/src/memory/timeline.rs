use chrono::{FixedOffset, NaiveDate};
use rusqlite::{named_params, Connection, OptionalExtension};
use serde::Serialize;

use super::calendar::{day, shift};
use super::store::DbResult;

pub(super) struct Timeline<'a> {
    pub card: &'a str,
    pub conversation: &'a str,
    pub today: &'a str,
    pub cutoff: i64,
    pub offset: Option<FixedOffset>,
    pub before_ms: i64,
}

pub(crate) fn asks_about_chat(text: &str) -> bool {
    recall_cue(text).is_some()
        || HistoryIntent::parse(text).is_some()
        || asks_about_recent_memory(text)
}

pub(super) fn recall_cue(text: &str) -> Option<&'static str> {
    let lower = text.to_ascii_lowercase();
    [
        "你还记得",
        "你记得我",
        "你记得上次",
        "还记得",
        "记不记得",
        "我之前说过",
        "我以前说过",
        "我上次说过",
        "我刚才说过",
        "我说过",
        "跟你说过",
        "跟你提过",
        "跟你提到过",
        "跟你聊过",
        "我上次提到",
        "我们之前聊",
        "我们上次聊",
        "回想一下",
        "do you remember",
        "what did i tell you",
        "did i tell you",
        "i told you earlier",
    ]
    .into_iter()
    .find(|cue| lower.contains(cue))
}

pub(super) fn asks_about_recent_memory(text: &str) -> bool {
    let text = text
        .trim()
        .trim_end_matches(['？', '?', '。', '.', '!'])
        .to_ascii_lowercase();
    matches!(
        text.as_str(),
        "你还记得吗"
            | "你还记得我吗"
            | "你记得吗"
            | "还记得吗"
            | "还记得我吗"
            | "你记得什么"
            | "你还记得什么"
            | "你记得我什么"
            | "你还记得我什么"
            | "do you remember"
            | "do you still remember"
            | "do you remember me"
            | "what do you remember about me"
            | "what did i ask you to remember"
    ) || [
        "我让你记住",
        "我请你记住",
        "让你记住的",
        "让你记下",
        "asked you to remember",
        "told you to remember",
    ]
    .iter()
    .any(|phrase| text.contains(phrase))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum HistoryDate {
    Relative(i64),
    PreviousConversation,
    CurrentConversation,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum HistoryPosition {
    First,
    Last,
    Both,
    Recent,
}

#[derive(Clone, Copy)]
pub(super) struct HistoryIntent {
    pub(super) date: HistoryDate,
    pub(super) period: Option<(u32, u32)>,
    pub(super) position: HistoryPosition,
}

impl HistoryIntent {
    pub(super) fn parse(text: &str) -> Option<Self> {
        let text = text.to_ascii_lowercase();
        let has = |phrases: &[&str]| phrases.iter().any(|phrase| text.contains(phrase));
        let first = has(&[
            "第一句",
            "开头",
            "起头",
            "最开始",
            "一开始",
            "first message",
            "first sentence",
            "first thing",
            "first line",
            "at the start",
            "at the beginning",
            "opening line",
            "how did we start",
        ]);
        let last = has(&[
            "最后一句",
            "最后一条",
            "最后聊",
            "最后说",
            "最后我说",
            "最后你说",
            "末尾",
            "结尾",
            "最后那句",
            "最后发",
            "last message",
            "last sentence",
            "last thing",
            "last line",
            "at the end",
            "how did we end",
        ]);
        let position = match (first, last) {
            (true, true) => HistoryPosition::Both,
            (true, false) => HistoryPosition::First,
            (false, true) => HistoryPosition::Last,
            (false, false) => HistoryPosition::Recent,
        };
        let question = text.contains(['?', '？'])
            || has(&[
                "什么",
                "哪句",
                "哪一",
                "哪条",
                "记得",
                "复述",
                "告诉我",
                "找出来",
                "what",
                "how did",
                "show me",
                "quote",
                "remember",
                "tell me",
            ]);
        let chat = has(&[
            "聊天",
            "对话",
            "会话",
            "聊了",
            "聊过",
            "聊的",
            "说了",
            "说过",
            "原话",
            "那句",
            "那一条",
            "消息",
            "conversation",
            "our chat",
            "we talked",
            "we talk",
            "we discussed",
            "did i say",
            "did you say",
            "did we say",
            "i said",
            "you said",
            "message",
        ]);
        if !question || (!chat && position == HistoryPosition::Recent) {
            return None;
        }
        let period = if has(&["凌晨", "early hours", "before dawn", "at dawn"]) {
            Some((0, 6 * 60))
        } else if has(&["早上", "今早", "昨早", "今晨", "昨晨", "early morning"]) {
            Some((6 * 60, 10 * 60))
        } else if has(&["上午", "morning"]) {
            Some((6 * 60, 12 * 60))
        } else if has(&["中午", "noon", "midday", "lunchtime"]) {
            Some((11 * 60, 13 * 60))
        } else if has(&["下午", "afternoon"]) {
            Some((12 * 60, 18 * 60))
        } else if has(&[
            "晚上",
            "昨晚",
            "昨夜",
            "今晚",
            "evening",
            "tonight",
            "last night",
        ]) {
            Some((18 * 60, 24 * 60))
        } else {
            None
        };
        let date = if has(&["前天", "day before yesterday"]) {
            HistoryDate::Relative(-2)
        } else if has(&[
            "昨天",
            "昨日",
            "昨晚",
            "昨夜",
            "昨早",
            "昨晨",
            "yesterday",
            "last night",
        ]) {
            HistoryDate::Relative(-1)
        } else if has(&[
            "今天",
            "今日",
            "今早",
            "今晨",
            "今晚",
            "today",
            "tonight",
            "this morning",
            "this afternoon",
            "this evening",
            "this noon",
        ]) {
            HistoryDate::Relative(0)
        } else if has(&[
            "上次",
            "上一段",
            "上段",
            "前一段",
            "上一个",
            "之前那个",
            "last time",
            "previous chat",
            "last chat",
            "previous conversation",
            "last conversation",
            "previous session",
        ]) {
            HistoryDate::PreviousConversation
        } else if chat && position != HistoryPosition::Recent {
            HistoryDate::CurrentConversation
        } else {
            return None;
        };
        Some(Self {
            date,
            period,
            position,
        })
    }

    pub(super) fn local_day(self, today: &str) -> Option<NaiveDate> {
        match self.date {
            HistoryDate::Relative(days) => shift(day(today)?, days),
            _ => None,
        }
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct DialogueQuotes {
    scope: &'static str,
    pub(super) lines: Vec<DialogueLine>,
}

#[derive(Debug, Serialize)]
pub(super) struct DialogueLine {
    position: &'static str,
    #[serde(skip_serializing_if = "String::is_empty")]
    at: String,
    speaker: &'static str,
    text: String,
}

type QuoteRow = (i64, bool, String, i64, String, Option<u32>);

const PRIOR_LINE_FILTER: &str = "m.recalled=0 AND NOT EXISTS(SELECT 1 FROM hidden_memory_sources h
    WHERE h.conversation_id=m.conversation_id AND h.message_id=m.message_id) AND (:cutoff=0 OR m.sent_at_ms>:cutoff)
    AND m.sent_at_ms<:before AND m.content<>'' AND (:day IS NULL OR m.local_date=:day)
    AND (:from IS NULL OR coalesce(m.local_minute, CASE WHEN :offset IS NOT NULL
        AND strftime('%Y-%m-%d',m.sent_at_ms/1000+:offset,'unixepoch')=m.local_date
        THEN ((m.sent_at_ms/1000+:offset) % 86400)/60 END) BETWEEN :from AND :through-1)";

#[derive(Clone, Copy)]
enum ConversationScope {
    Current,
    Others,
    All,
}

// Walk backwards from the question through visible messages. The first gap ends
// the current exchange; the next ends the previous one, even in a single chat.
fn previous_session(conn: &Connection, target: &Timeline<'_>) -> DbResult<Option<(i64, i64)>> {
    let mut stmt = conn.prepare_cached("SELECT m.sent_at_ms FROM chat_messages m JOIN conversations c USING(conversation_id)
        WHERE c.card_id=?1 AND c.conversation_id=?2 AND c.deleted=0 AND m.recalled=0 AND m.content<>''
        AND m.sent_at_ms>?3 AND m.sent_at_ms<?4 AND NOT EXISTS(SELECT 1 FROM hidden_memory_sources h
        WHERE h.conversation_id=m.conversation_id AND h.message_id=m.message_id) ORDER BY sent_at_ms DESC")?;
    let mut next = target.before_ms;
    let mut bounds = None;
    for at in stmt.query_map(
        rusqlite::params![
            target.card,
            target.conversation,
            target.cutoff,
            target.before_ms
        ],
        |r| r.get::<_, i64>(0),
    )? {
        let at = at?;
        if next.saturating_sub(at) >= 3 * 60 * 60 * 1000 {
            if bounds.is_some() {
                break;
            }
            bounds = Some((at, at));
        }
        if let Some((start, _)) = &mut bounds {
            *start = at;
        }
        next = at;
    }
    Ok(bounds)
}

pub(super) fn timeline_quotes(
    conn: &Connection,
    target: &Timeline<'_>,
    intent: HistoryIntent,
) -> DbResult<Option<DialogueQuotes>> {
    let day = intent.local_day(target.today).map(|day| day.to_string());
    let seconds = target.offset.map(|offset| offset.local_minus_utc());
    let (from, through) = intent.period.unzip();
    let scope = match intent.date {
        HistoryDate::CurrentConversation => ConversationScope::Current,
        HistoryDate::PreviousConversation => ConversationScope::Others,
        HistoryDate::Relative(_) => ConversationScope::All,
    };
    for (label, day, from, through) in [
        ("requested", day.as_deref(), from, through),
        (
            "same_day",
            if matches!(scope, ConversationScope::Current) {
                Some(target.today)
            } else {
                day.as_deref()
            },
            None,
            None,
        ),
        ("recent_conversation", None, None, None),
    ] {
        if (label == "same_day" && (day.is_none() || intent.period.is_none()))
            || (label == "recent_conversation"
                && intent.date == HistoryDate::PreviousConversation
                && intent.period.is_none())
        {
            continue;
        }
        let day = if matches!(scope, ConversationScope::Current) && from.is_some() {
            Some(target.today)
        } else {
            day
        };
        let mut bounds = None;
        let conversation = match scope {
            ConversationScope::Current => Some(target.conversation.to_owned()),
            ConversationScope::All if label != "recent_conversation" => None,
            // A request for the previous chat (or a fallback to the most recent
            // chat) refers to one exchange, even in a legacy multi-chat vault.
            _ => {
                let others = matches!(scope, ConversationScope::Others);
                let newest: Option<String> = conn.prepare_cached(&format!(
                    "SELECT c.conversation_id FROM conversations c JOIN chat_messages m ON m.row_id=(
                     SELECT row_id FROM chat_messages m WHERE m.conversation_id=c.conversation_id AND {PRIOR_LINE_FILTER}
                     ORDER BY sent_at_ms DESC LIMIT 1) WHERE c.card_id=:card AND c.deleted=0
                     AND (NOT :others OR c.conversation_id<>:current)
                     ORDER BY m.sent_at_ms DESC,c.changed_at_ms DESC,c.conversation_id LIMIT 1"))?
                    .query_row(named_params! {":card":target.card,":others":others,":current":target.conversation,
                        ":cutoff":target.cutoff,":before":target.before_ms,":day":day,":from":from,
                        ":through":through,":offset":seconds}, |row|row.get(0)).optional()?;
                match newest {
                    Some(id) => Some(id),
                    None if others && from.is_none() => {
                        bounds = previous_session(conn, target)?;
                        if bounds.is_none() {
                            continue;
                        }
                        Some(target.conversation.to_owned())
                    }
                    None => continue,
                }
            }
        };
        let position = if bounds.is_some() && intent.position == HistoryPosition::Recent {
            HistoryPosition::Both
        } else {
            intent.position
        };
        let mut rows = Vec::new();
        let (earliest, latest) = match position {
            HistoryPosition::First => (1, 0),
            HistoryPosition::Last => (0, 1),
            HistoryPosition::Both => (1, 1),
            HistoryPosition::Recent => (0, 3),
        };
        for (position, limit, order) in [("first", earliest, "ASC"), ("last", latest, "DESC")] {
            if limit == 0 {
                continue;
            }
            let mut statement = conn.prepare_cached(&format!(
                "SELECT m.row_id,is_user,substr(content,1,501),sent_at_ms,local_date,local_minute
                 FROM chat_messages m JOIN conversations c USING(conversation_id)
                 WHERE c.card_id=:card AND c.deleted=0 AND (:conversation IS NULL OR m.conversation_id=:conversation) AND {PRIOR_LINE_FILTER}
                 AND (:lo IS NULL OR m.sent_at_ms BETWEEN :lo AND :hi) ORDER BY m.sent_at_ms {order},m.row_id {order} LIMIT :limit"
            ))?;
            let messages = statement.query_map(
                named_params! { ":card":target.card, ":conversation": conversation, ":cutoff": target.cutoff,
                ":before": target.before_ms, ":day": day, ":from": from,
                ":through": through, ":offset": seconds, ":limit": limit, ":lo": bounds.map(|b| b.0), ":hi": bounds.map(|b| b.1) },
                |row| -> rusqlite::Result<QuoteRow> {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                    ))
                },
            )?;
            for row in messages {
                let (index, is_user, text, at_ms, local_day, minute) = row?;
                let text = crate::stickers::without_captions(&text);
                let mut text = if is_user {
                    text.trim().to_owned()
                } else {
                    crate::api::chat_completion::sanitize_assistant_history_content(&text)
                };
                if let Some((end, _)) = text.char_indices().nth(500) {
                    text.truncate(end);
                    text.push('…');
                }
                if text.is_empty() {
                    continue;
                }
                if let Some((_, previous)) = rows.iter_mut().find(|(key, _)| *key == (at_ms, index))
                {
                    let previous: &mut DialogueLine = previous;
                    previous.position = "first_and_last";
                    continue;
                }
                let at = quote_time(&local_day, minute, at_ms, target.offset);
                rows.push((
                    (at_ms, index),
                    DialogueLine {
                        position: if limit > 1 { "recent" } else { position },
                        at,
                        speaker: if is_user { "user" } else { "assistant" },
                        text,
                    },
                ));
            }
        }
        if !rows.is_empty() {
            rows.sort_by_key(|(position, _)| *position);
            if position == HistoryPosition::Recent {
                if let Some((_, last)) = rows.last_mut() {
                    last.position = "last";
                }
            }
            return Ok(Some(DialogueQuotes {
                scope: label,
                lines: rows.into_iter().map(|(_, quote)| quote).collect(),
            }));
        }
    }
    Ok(None)
}

fn quote_time(day: &str, minute: Option<u32>, at: i64, offset: Option<FixedOffset>) -> String {
    use chrono::Timelike;
    let estimated = offset.and_then(|offset| {
        chrono::DateTime::from_timestamp_millis(at).map(|time| time.with_timezone(&offset))
    });
    if let Some(minute) = minute {
        format!("{day} {:02}:{:02}", minute / 60, minute % 60)
    } else if let Some(local) =
        estimated.filter(|time| at > 0 && (day.is_empty() || time.date_naive().to_string() == day))
    {
        format!(
            "{} {:02}:{:02}",
            local.date_naive(),
            local.hour(),
            local.minute()
        )
    } else {
        day.to_owned()
    }
}
