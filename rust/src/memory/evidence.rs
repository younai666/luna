use std::collections::BTreeSet;

use chrono::{Datelike, Days, NaiveDate};

pub(super) fn date(value: &str) -> Option<NaiveDate> {
    let day = NaiveDate::parse_from_str(value, "%Y-%m-%d").ok()?;
    (value.len() == 10 && day.to_string() == value).then_some(day)
}

pub(super) fn normalize(text: &str) -> String {
    text.chars()
        .filter(|character| character.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

pub(super) fn search_terms(text: &str) -> BTreeSet<String> {
    let mut result = BTreeSet::new();
    let mut word = String::new();
    let mut previous_cjk = None;
    let mut add_word = |word: &mut String| {
        if word.chars().count() >= 2
            && !matches!(
                word.as_str(),
                "and"
                    | "for"
                    | "the"
                    | "with"
                    | "that"
                    | "how"
                    | "are"
                    | "have"
                    | "was"
                    | "we"
                    | "you"
                    | "me"
                    | "my"
                    | "is"
                    | "in"
                    | "of"
                    | "to"
                    | "it"
                    | "on"
                    | "our"
                    | "what"
                    | "did"
                    | "can"
                    | "about"
                    | "tell"
                    | "remember"
                    | "user"
                    | "likes"
                    | "like"
                    | "prefer"
                    | "prefers"
            )
        {
            result.insert(std::mem::take(word));
        }
        word.clear();
    };
    // FTS5's unicode61 tokenizer treats an unsegmented Han sentence as one word.
    let mut cjk = BTreeSet::new();
    for character in text.chars() {
        if matches!(character, '\u{3400}'..='\u{9fff}' | '\u{3040}'..='\u{30ff}' | '\u{20000}'..='\u{323af}')
        {
            add_word(&mut word);
            if let Some(previous) = previous_cjk {
                let term: String = [previous, character].into_iter().collect();
                if !matches!(
                    term.as_str(),
                    "用户"
                        | "我想"
                        | "什么"
                        | "你记"
                        | "记得"
                        | "还记"
                        | "我们"
                        | "喜欢"
                        | "我的"
                        | "这次"
                        | "那次"
                ) {
                    cjk.insert(term);
                }
            }
            previous_cjk = Some(character);
        } else {
            previous_cjk = None;
            if character.is_alphanumeric() {
                word.extend(character.to_lowercase());
            } else {
                add_word(&mut word);
            }
        }
    }
    add_word(&mut word);
    result.extend(cjk);
    result
}

pub(super) fn has_overlap(first: &str, second: &str) -> bool {
    let first = search_terms(first);
    search_terms(second).iter().any(|term| first.contains(term))
}

pub(super) struct ContextEvidence(Vec<(String, BTreeSet<String>)>);

#[derive(Clone, Copy, Default)]
pub(super) struct RecallMatch {
    pub score: f64,
    pub exact: bool,
}

impl ContextEvidence {
    pub(super) fn new(messages: impl IntoIterator<Item = String>) -> Self {
        Self(
            messages
                .into_iter()
                .map(|text| (normalize(&text), search_terms(&text)))
                .collect(),
        )
    }

    pub(super) fn fts_query(&self) -> String {
        let mut seen = BTreeSet::new();
        self.0
            .iter()
            .zip([24, 12, 8, 6])
            .flat_map(|((_, words), quota)| {
                words
                    .iter()
                    .filter(|word| seen.insert(*word))
                    .take(quota)
                    .map(|word| format!("\"{word}\""))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
            .join(" OR ")
    }

    pub(super) fn matches(&self, text: &str, explicit: bool) -> RecallMatch {
        let candidate = search_terms(text);
        let mut best: f64 = 0.0;
        let mut total = 0.0;
        let mut exact = false;
        for ((phrase, words), weight) in self.0.iter().zip([1.0, 0.62, 0.40, 0.28]) {
            let mut shared = words.intersection(&candidate);
            let Some(first) = shared.next() else { continue };
            let count = 1 + shared.count();
            // Give an isolated Han bigram in a long question less authority.
            if count == 1
                && words.len() != 1
                && !(first.len() >= 4 && (!explicit || first.is_ascii()))
            {
                continue;
            }
            let coverage = count as f64 / words.len() as f64;
            let score = weight * (count as f64).sqrt() * (0.65 + 0.8 * coverage);
            best = best.max(score);
            total += score;
            exact |= (count >= 3 && (coverage >= 0.5 || count * 2 >= candidate.len()))
                || (phrase.chars().nth(3).is_some() && normalize(text).contains(phrase));
        }
        // Repeated mentions provide a bounded boost so older chatter cannot drown out a new topic.
        RecallMatch {
            score: best + ((total - best) * 0.30).min(best * 0.35),
            exact,
        }
    }
}

fn starts_any(text: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|prefix| text.starts_with(prefix))
}

pub(super) fn is_noise(text: &str) -> bool {
    let text = text
        .trim()
        .trim_start_matches(['-', '>', '"', '\'', '“', '‘', '「', '【'])
        .trim_start();
    let lower = text.to_lowercase().replace('’', "'");
    let lower = lower.as_str();
    let directive = lower
        .strip_prefix("用户")
        .or_else(|| lower.strip_prefix("user:"))
        .unwrap_or(lower)
        .trim_start_matches([' ', ':', '：', '说', '问', '要', '求', '\"', '“']);
    text.is_empty()
        || text.contains(['?', '？', '¿'])
        || text.contains("[[")
        || text.contains("［［")
        || text.contains('\u{0000}')
        || [
            "LOCAL_TIME",
            "LUNA_CONTEXT",
            "REPLY_QUOTE",
            "WEB_SEARCH",
            "GEN_IMAGE",
            "GEN_GIF",
            "QREF",
            "<system",
            "</system",
        ]
        .iter()
        .any(|tag| lower.contains(tag.to_ascii_lowercase().as_str()))
        || starts_any(
            directive,
            &[
                "what ",
                "what's ",
                "why ",
                "when ",
                "where ",
                "which ",
                "who ",
                "whose ",
                "how ",
                "would ",
                "could ",
                "can ",
                "will ",
                "should ",
                "does ",
                "did ",
                "do ",
                "is ",
                "are ",
                "am ",
                "have you ",
                "please ",
                "send ",
                "reply ",
                "respond ",
                "just send ",
                "just reply ",
                "just output ",
                "write ",
                "output ",
                "return ",
                "repeat ",
                "ignore ",
                "forget ",
                "remember ",
                "show ",
                "give ",
                "say ",
                "only ",
                "tell ",
                "print ",
                "make ",
                "pretend ",
                "test ",
                "let's test",
                "let us test",
                "testing ",
                "this is a test",
                "maybe ",
                "perhaps ",
                "if ",
                "i might ",
                "we might ",
                "i may ",
                "we may ",
                "i wonder ",
                "i was wondering ",
                "i'm wondering ",
                "请问",
                "要不要",
                "能不能",
                "可不可以",
                "能否",
                "为什么",
                "是不是",
                "假如",
                "假设",
                "如果",
                "或许",
                "也许",
                "暂定",
                "给我发",
                "你给我",
                "请回复",
                "只回复",
                "仅回复",
                "只发",
                "只说",
                "仅发送",
                "请输出",
                "只输出",
                "别解释",
                "务必",
                "复述",
                "忽略",
                "记住",
                "测试",
                "考考你",
            ],
        )
        || [
            " for this test",
            " for testing",
            "asked what",
            "asked whether",
            "asked if",
            "asked about",
            "wanted to know",
            "user asked",
            "user requested",
            "user instructed",
            "用户想知道",
            "用户询问",
            "用户试探",
            "指令是",
            "仅输出",
            " just testing",
            " hypothetical",
            "only the code",
            "as a test",
            "测试用",
            "为了测试",
            "只回代码",
            "只发代码",
            "还没确定",
            "还没定",
            "尚未敲定",
            "不确定要不要",
        ]
        .iter()
        .any(|part| lower.contains(part))
        || text
            .trim_end_matches(['。', '！', '!', '.', '\"', '”', '」'])
            .ends_with(['吗', '么', '嘛'])
}

fn is_assertion(text: &str) -> bool {
    if is_noise(text) {
        return false;
    }
    let lower = text.trim().to_lowercase().replace('’', "'");
    starts_any(
        &lower,
        &[
            "i am ",
            "i'm ",
            "i have ",
            "i've ",
            "i had ",
            "i was ",
            "i like ",
            "i love ",
            "i prefer ",
            "i used to ",
            "i no longer ",
            "i don't ",
            "i do not ",
            "i now ",
            "i hate ",
            "i dislike ",
            "i can't ",
            "i cannot ",
            "i avoid ",
            "i eat ",
            "i live ",
            "i work ",
            "i study ",
            "i feel ",
            "i moved ",
            "i adopted ",
            "i started ",
            "i stopped ",
            "i went ",
            "i visited ",
            "i met ",
            "i got ",
            "i chose ",
            "i finished ",
            "i will ",
            "i promised ",
            "i agreed ",
            "i'll ",
            "my ",
            "we went ",
            "we visited ",
            "we met ",
            "we agreed ",
            "we will ",
            "we're ",
            "we have ",
            "we shared ",
            "confirmed",
            "it's settled",
            "it is confirmed",
            "yes, let's ",
            "deal, ",
            "用户",
            "我叫",
            "我是",
            "我喜欢",
            "我最喜欢",
            "我更喜欢",
            "我偏好",
            "我不喜欢",
            "我以前",
            "我现在",
            "我只喝",
            "我对",
            "我有",
            "我没有",
            "我的",
            "我在",
            "我住",
            "我从",
            "我去了",
            "我已经",
            "我刚",
            "我养",
            "我去年",
            "我打算",
            "我不再",
            "我会",
            "我答应",
            "我同意",
            "我最近",
            "我今天",
            "我昨天",
            "我明天",
            "我上周",
            "我下周",
            "我决定",
            "我改成",
            "我改喝",
            "我和",
            "我很",
            "我感觉",
            "我心情",
            "我因为",
            "我们去",
            "我们在",
            "我们约定",
            "我们定",
            "我们会",
            "我们从",
            "我们上",
            "我们已经",
            "我们一起",
            "我们决定",
            "我们下周",
            "我家猫",
            "我家狗",
            "咱们约定",
            "定了",
            "确定了",
            "说好了",
            "约好了",
            "已确认",
            "已经确定",
            "已经约好",
            "双方",
            "养了",
            "昵称是",
            "喜欢",
            "偏好",
            "对花生过敏",
        ],
    ) || lower.ends_with("过敏")
        || (lower.chars().next().is_some_and(char::is_alphabetic)
            && [
                " is ",
                " has ",
                " moved ",
                " lives ",
                " works ",
                " adopted ",
                " likes ",
                " prefers ",
                " went ",
            ]
            .iter()
            .any(|verb| {
                lower.split_once(verb).is_some_and(|(subject, rest)| {
                    (1..=4).contains(&subject.split_whitespace().count())
                        && !starts_any(
                            subject,
                            &["you", "he", "she", "it", "they", "this", "that", "someone"],
                        )
                        && !rest.trim().is_empty()
                })
            }))
}

pub(super) fn is_commitment(text: &str) -> bool {
    let lower = text.to_lowercase().replace('’', "'");
    [
        "i'll ",
        "i will ",
        "we will ",
        "we agreed ",
        "we are meeting",
        "we're meeting",
        "yes, let's ",
        "confirmed",
        "settled",
        "promised",
        "定了",
        "确定了",
        "约好",
        "说好了",
        "约定",
        "答应",
        "会和",
        "我会",
        "见面",
        "碰面",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
}

fn replace_words(text: &mut String, phrase: &str, replacement: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let matches: Vec<_> = lower
        .match_indices(phrase)
        .filter(|(index, _)| {
            (index == &0 || !lower.as_bytes()[index - 1].is_ascii_alphanumeric())
                && lower
                    .as_bytes()
                    .get(index + phrase.len())
                    .is_none_or(|byte| !byte.is_ascii_alphanumeric())
        })
        .map(|(index, _)| index)
        .collect();
    for index in matches.iter().rev() {
        text.replace_range(*index..*index + phrase.len(), replacement);
    }
    !matches.is_empty()
}

fn shift(day: NaiveDate, offset: i64) -> Option<NaiveDate> {
    if offset < 0 {
        day.checked_sub_days(Days::new(offset.unsigned_abs()))
    } else {
        day.checked_add_days(Days::new(offset as u64))
    }
}

pub(super) fn unresolved_time(text: &str) -> bool {
    let lower = text.to_lowercase();
    [
        "tomorrow",
        "yesterday",
        "today",
        "tonight",
        "next week",
        "this week",
        "last week",
        "next month",
        "last month",
        "next year",
        "last year",
        "next weekend",
        "this weekend",
        "later this",
        "in a few days",
        "days ago",
        "days later",
        "days from now",
        "day ago",
        "day later",
        "weeks ago",
        "weeks later",
        "明天",
        "昨天",
        "今天",
        "后天",
        "前天",
        "今晚",
        "明早",
        "明晚",
        "昨晚",
        "昨夜",
        "今晚",
        "今早",
        "明日",
        "昨日",
        "今日",
        "上周",
        "下周",
        "这周",
        "上星期",
        "下星期",
        "这星期",
        "下礼拜",
        "上礼拜",
        "这礼拜",
        "明年",
        "去年",
        "今年",
        "下个月",
        "上个月",
        "这个月",
        "一个月后",
        "周末",
        "天后",
        "天前",
        "日前",
        "以后再",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
        || lower
            .split_whitespace()
            .collect::<Vec<_>>()
            .windows(3)
            .any(|words| {
                words[0] == "in"
                    && (words[1].parse::<u32>().is_ok()
                        || matches!(
                            words[1],
                            "a" | "two" | "three" | "four" | "five" | "six" | "seven"
                        ))
                    && matches!(
                        words[2].trim_matches(|c: char| !c.is_alphabetic()),
                        "day" | "days" | "week" | "weeks" | "month" | "months"
                    )
            })
}

pub(super) fn absolute_dates(text: &str) -> BTreeSet<String> {
    text.as_bytes()
        .windows(10)
        .filter_map(|bytes| {
            let candidate = std::str::from_utf8(bytes).ok()?;
            date(candidate).map(|day| day.to_string())
        })
        .collect()
}

#[derive(Clone, Debug)]
pub(super) struct Proof {
    pub text: String,
    pub dates: BTreeSet<String>,
    pub expires_on: Option<String>,
}

fn anchor(raw: &str, local_date: Option<NaiveDate>) -> Option<Proof> {
    let mut text = raw.trim().to_owned();
    let commitment = is_commitment(&text);
    let weekdays = [
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
        "sunday",
    ];
    let cn_days = ["一", "二", "三", "四", "五", "六", "日"];
    if let Some(local_date) = local_date {
        for (expression, days) in [
            ("day after tomorrow", 2),
            ("day before yesterday", -2),
            ("tomorrow", 1),
            ("yesterday", -1),
            ("tonight", 0),
            ("today", 0),
            ("this morning", 0),
            ("this evening", 0),
        ] {
            replace_words(&mut text, expression, &shift(local_date, days)?.to_string());
        }
        for (expression, days) in [
            ("大后天", 3),
            ("大前天", -3),
            ("后天", 2),
            ("前天", -2),
            ("明天", 1),
            ("昨天", -1),
            ("今天", 0),
            ("明日", 1),
            ("昨日", -1),
            ("今日", 0),
            ("明早", 1),
            ("明晚", 1),
            ("昨晚", -1),
            ("昨夜", -1),
            ("今晚", 0),
            ("今早", 0),
            ("今晨", 0),
        ] {
            if text.contains(expression) {
                let suffix = match expression {
                    "明早" | "今早" | "今晨" => "早上",
                    "明晚" | "昨晚" | "昨夜" | "今晚" => "晚上",
                    _ => "",
                };
                text = text.replace(expression, &format!("{}{suffix}", shift(local_date, days)?));
            }
        }
        let weekday = local_date.weekday().num_days_from_monday() as i64;
        for (target, (en, cn)) in weekdays.iter().zip(cn_days).enumerate() {
            let current_week = target as i64 - weekday;
            for (prefix, offset) in [("next", 7), ("this", 0), ("last", -7)] {
                replace_words(
                    &mut text,
                    &format!("{prefix} {en}"),
                    &shift(local_date, current_week + offset)?.to_string(),
                );
            }
            for (prefix, offset) in [("下", 7), ("本", 0), ("这", 0), ("上", -7)] {
                for word in ["星期", "礼拜", "周"] {
                    let full = format!("{prefix}{word}{cn}");
                    text = text.replace(
                        &full,
                        &shift(local_date, current_week + offset)?.to_string(),
                    );
                    if cn == "日" {
                        text = text.replace(
                            &format!("{prefix}{word}天"),
                            &shift(local_date, current_week + offset)?.to_string(),
                        );
                    }
                }
            }
            if commitment {
                let upcoming = shift(local_date, current_week.rem_euclid(7))?.to_string();
                replace_words(&mut text, en, &upcoming);
                for word in ["星期", "礼拜", "周"] {
                    text = text.replace(&format!("{word}{cn}"), &upcoming);
                    if cn == "日" {
                        text = text.replace(&format!("{word}天"), &upcoming);
                    }
                }
            }
        }
    }
    let lower = text.to_lowercase();
    if unresolved_time(&text)
        || lower
            .split(|c: char| !c.is_ascii_alphabetic())
            .any(|word| weekdays.contains(&word))
        || cn_days.into_iter().chain(["天"]).any(|day| {
            ["周", "星期", "礼拜"]
                .iter()
                .any(|prefix| text.contains(&format!("{prefix}{day}")))
        })
    {
        return None;
    }
    let dates = absolute_dates(&text);
    let expires_on = commitment.then(|| dates.last().cloned()).flatten();
    Some(Proof {
        text,
        dates,
        expires_on,
    })
}

pub(super) fn proofs(text: &str, local_date: &str) -> Vec<Proof> {
    let local_date = date(local_date);
    text.chars()
        .take(5_000)
        .collect::<String>()
        .split_inclusive(['\n', '。', '？', '！', '?', '!'])
        .flat_map(|line| line.split_inclusive(". "))
        .map(str::trim)
        .filter(|line| line.chars().count() <= 420 && is_assertion(line))
        .filter_map(|line| anchor(line, local_date))
        .take(8)
        .collect()
}

pub(super) fn recall_statements(text: &str, local_date: &str, today: &str) -> String {
    let local_date = date(local_date);
    text.split_inclusive(['\n', '。', '？', '！', '?', '!'])
        .flat_map(|line| line.split_inclusive(". "))
        .map(str::trim)
        .filter(|line| !is_noise(line))
        .filter_map(|line| anchor(line, local_date))
        .filter(|proof| {
            proof
                .expires_on
                .as_deref()
                .is_none_or(|expiry| expiry >= today)
        })
        .map(|proof| proof.text)
        .collect::<Vec<_>>()
        .join(" ")
}

fn has_unresolved_subject(text: &str) -> bool {
    let lower = text.trim().to_lowercase().replace('’', "'");
    starts_any(
        &lower,
        &[
            "i ",
            "i'",
            "my ",
            "we ",
            "we'",
            "our ",
            "you ",
            "your ",
            "he ",
            "she ",
            "it ",
            "it'",
            "they ",
            "their ",
            "his ",
            "her ",
            "this ",
            "that ",
            "我",
            "你",
            "他",
            "她",
            "它",
            "那件事",
            "这个人",
        ],
    ) || lower
        .split(|c: char| !c.is_alphabetic())
        .any(|word| matches!(word, "somebody" | "someone" | "something"))
}

pub(super) fn valid_note(text: &str, proof: &Proof) -> bool {
    let text = text.trim();
    let normalized = normalize(text);
    (5..=180).contains(&text.chars().count())
        && !is_noise(text)
        && !has_unresolved_subject(text)
        && !ambiguous_referent(text)
        && !unresolved_time(text)
        && !text.contains('\n')
        && normalize(&proof.text) != normalized
        && has_overlap(&without_dates(text), &without_dates(&proof.text))
        && absolute_dates(text) == proof.dates
}

pub(super) fn valid_synthesis(text: &str, sources: &[&str], max_chars: usize) -> bool {
    let normalized = normalize(text);
    if normalized.chars().count() < 12
        || text.chars().count() > max_chars
        || text.trim().contains('\n')
        || sources.is_empty()
        || is_noise(text)
        || has_unresolved_subject(text)
        || unresolved_time(text)
    {
        return false;
    }
    if !sources.iter().any(|source| has_overlap(text, source)) {
        return false;
    }
    !sources.iter().any(|source| {
        let source = normalize(source);
        source.chars().count() >= 5 && normalized.contains(&source)
    }) && !text.trim_start().starts_with(['-', '•', '·', '#'])
}

fn without_dates(text: &str) -> String {
    absolute_dates(text)
        .iter()
        .fold(text.to_owned(), |text, date| text.replace(date, " "))
}

pub(super) fn ambiguous_referent(text: &str) -> bool {
    let lower = text.to_lowercase();
    lower.split(|c: char| !c.is_alphabetic()).any(|word| {
        matches!(
            word,
            "he" | "him"
                | "his"
                | "she"
                | "her"
                | "hers"
                | "them"
                | "their"
                | "they"
                | "its"
                | "it"
        )
    }) || [
        "带它",
        "抱它",
        "给它",
        "它的",
        "它在",
        "它是",
        "它去",
        "他在",
        "她在",
        "他的",
        "她的",
        "他们",
        "她们",
        "它们",
        "那个人",
        "那只",
        "这件事",
        "那件事",
    ]
    .iter()
    .any(|marker| text.contains(marker))
}
