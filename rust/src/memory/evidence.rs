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

pub(super) fn topic_key(topic: &str) -> String {
    topic
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) struct RememberNote {
    pub(super) topic: String,
    pub(super) fact: String,
    pub(super) expires_on: Option<String>,
}

impl RememberNote {
    pub(crate) fn parse(payload: &str) -> Option<Self> {
        let (topic, fact) = payload.split_once(['|', '｜'])?;
        let topic = topic.trim();
        let fact = fact.trim();
        if !(2..=64).contains(&topic.chars().count())
            || !(3..=180).contains(&fact.chars().count())
            || [topic, fact].iter().any(|text| {
                text.chars().any(char::is_control)
                    || text.contains(['[', ']', '【', '】', '［', '］', '|', '｜', '`', '<', '>'])
                    || is_noise(text)
            })
        {
            return None;
        }
        let topic = topic_key(topic);
        let fact = fact.split_whitespace().collect::<Vec<_>>().join(" ");
        (topic.chars().count() >= 2 && normalize(&fact).chars().count() >= 3)
            .then_some(Self { topic, fact, expires_on: None })
    }

    pub(crate) fn matches_request(&self, text: &str) -> bool {
        let terms = search_terms(&self.fact);
        let evidence = search_terms(text);
        let mut shared = terms.intersection(&evidence).filter(|term| {
            !matches!(term.as_str(), "用户" | "user" | "偏好" | "喜欢" | "记住" | "事实" | "prefer")
        });
        shared.next().is_some_and(|term| {
            term.is_ascii() && term.len() >= 3 || shared.next().is_some()
        }) || {
            let fact = normalize(&self.fact);
            let stated = fact.strip_prefix("用户").unwrap_or(&fact);
            normalize(text).contains(stated)
        }
    }

    pub(super) fn grounded(mut self, request: &str, local_date: &str) -> Option<Self> {
        let mut fact = anchor(&self.fact, date(local_date))?;
        if !self.matches_request(request) {
            return None;
        }
        if let Some(source) = anchor(request, date(local_date)) {
            if !fact.dates.is_subset(&source.dates) {
                return None;
            }
            self.expires_on = source.expires_on.or(fact.expires_on);
        } else if !fact.dates.is_empty() {
            return None;
        }
        // A model can append an absolute date to the user's relative wording.
        // Once anchored, remove the identical annotation without dropping dates.
        for day in &fact.dates {
            for annotation in [format!("{day}（{day}）"), format!("{day} ({day})")] {
                if fact.text.contains(&annotation) {
                    fact.text = fact.text.replace(&annotation, day);
                }
            }
        }
        self.fact = fact.text;
        Some(self)
    }

    pub(crate) fn request_terms(&self, text: &str) -> String {
        let mut terms = search_terms(&self.fact);
        terms.extend(search_terms(&self.topic));
        // The fact may be a bare value or use a different language from the
        // user's attribute name. Keep that name searchable in the same row.
        terms.extend(search_terms(
            &text[..text.char_indices().nth(240).map_or(text.len(), |(end, _)| end)],
        ));
        terms.into_iter().collect::<Vec<_>>().join(" ")
    }
}

pub(crate) fn asks_to_remember(text: &str) -> bool {
    let lower = text.trim().to_ascii_lowercase().replace('’', "'");
    if lower.contains(['\r', '\n', '?', '？', '[', '［', '【', '`', '|', '｜'])
        || [
            "别记住",
            "不要记住",
            "别记下",
            "不要记下",
            "别保存",
            "不要保存",
            "不用记住",
            "don't remember",
            "do not remember",
            "don't save",
            "do not save",
            "don't store",
        ]
        .iter()
        .any(|phrase| lower.contains(phrase))
    {
        return false;
    }
    let request = ["请你", "请", "帮我", "替我", "麻烦你", "please "]
        .iter()
        .find_map(|prefix| lower.strip_prefix(prefix))
        .unwrap_or(&lower)
        .trim_start();
    if let Some(rest) = [
        "记下来",
        "记下",
        "记住",
        "记一下",
        "记：",
        "记:",
        "更新记忆",
        "保存到记忆",
        "remember:",
        "remember ",
        "make a note of ",
        "save to memory:",
        "update what you remember",
    ]
    .iter()
    .find_map(|prefix| request.strip_prefix(prefix))
    {
        let fact = rest.trim_matches(|ch: char| ch.is_whitespace() || "：:，,。.!！".contains(ch));
        return fact.chars().count() >= 2
            && !starts_any(
                fact,
                &[
                    "了",
                    "啦",
                    "的",
                    "没有",
                    "就好",
                    "该怎么",
                    "好难",
                    "这两个字",
                    "if ",
                    "to ",
                ],
            )
            && !["me", "this", "that", "这", "这个", "那件事"].contains(&fact)
            && !["真难", "很难", "好难", "不容易"]
                .iter()
                .any(|tail| fact.ends_with(tail))
            && !is_noise(fact);
    }
    if let Some(fact) = request.strip_prefix('把').and_then(|rest| {
        ["记下来", "记下", "记住"].iter().find_map(|suffix| {
            rest.trim_end_matches(['。', '！', '!'])
                .strip_suffix(suffix)
        })
    }) {
        return fact.trim().chars().count() >= 2;
    }
    // A bare clarification is ordinary dialogue. Retain the existing explicit
    // correction form when it supplies a first-person fact to replace.
    ["更正一下", "纠正一下", "correction:"]
        .iter()
        .find_map(|prefix| request.strip_prefix(prefix))
        .map(|rest| rest.trim_matches(|ch: char| ch.is_whitespace() || "：:，,。.!！".contains(ch)))
        .is_some_and(|fact| {
            starts_any(fact, &["我", "i ", "my "])
                && is_assertion(fact)
                && !starts_any(
                    fact,
                    &[
                        "我觉得",
                        "我认为",
                        "我看错",
                        "我说错",
                        "我说的是",
                        "i think ",
                        "i meant ",
                    ],
                )
        })
}

pub(crate) struct ForgetTarget<'a>(&'a str);

impl<'a> ForgetTarget<'a> {
    pub(crate) fn from_request(text: &'a str) -> Option<Self> {
        let text = text.trim();
        let lower = text.to_ascii_lowercase();
        if text.contains(['\r', '\n', '?', '？', '[', ']', '【', '】', '［', '］', '`', '"', '“', '”', '「', '」', ';', '；'])
            || ["不要忘", "别忘", "不许忘", "可以不忘", "假设", "只是例子", "don't forget", "do not forget", "never forget", "forget to "]
                .iter().any(|word| lower.contains(word))
        {
            return None;
        }
        let prefix = [
            "请从记忆中删除", "从记忆中删除", "请忘记", "请忘掉", "请忘了",
            "please forget ", "forget ",
        ].iter().find(|prefix| lower.starts_with(**prefix));
        if let Some(prefix) = prefix {
            return Self::selector(&text[prefix.len()..]);
        }
        let text = text.trim_end_matches(['。', '.', '！', '!']);
        let subject = text.strip_prefix("请把").or_else(|| text.strip_prefix("把"))?;
        Self::selector(subject.strip_suffix("从记忆中删除").or_else(|| subject.strip_suffix("忘掉"))?)
    }

    pub(crate) fn selector(text: &'a str) -> Option<Self> {
        if text.contains(['\r', '\n']) {
            return None;
        }
        let text = text.trim_matches(|c: char| c.is_whitespace() || matches!(c, ':' | '：' | '.' | '。' | '!' | '！'));
        let text = ["这条记忆", "这件事", "这个事实"].iter()
            .find_map(|suffix| text.strip_suffix(suffix)).unwrap_or(text).trim();
        let normalized = normalize(text);
        if normalized.chars().count() < if text.is_ascii() { 4 } else { 2 }
            || text.chars().count() > 180
            || is_noise(text)
            || text.chars().any(char::is_control)
            || text.contains(['|', '｜', '<', '>', '[', ']', '【', '】', '［', '］', '`', ',', '，', ';', '；'])
            || matches!(normalized.as_str(), "全部" | "所有" | "一切" | "全部记忆" | "所有记忆" | "这个" | "everything" | "allmemories" | "this")
        {
            return None;
        }
        Some(Self(text))
    }

    pub(crate) fn text(&self) -> &'a str {
        self.0
    }

    pub(crate) fn authorizes(&self, selector: &str) -> bool {
        ForgetTarget::selector(selector).is_some_and(|selector| normalize(self.0) == normalize(selector.0))
    }

    pub(super) fn matches(&self, candidate: &str) -> bool {
        let lower = self.0.to_ascii_lowercase();
        let subject = ["that i ", "that my ", "my ", "i ", "我的", "我"]
            .iter().find(|prefix| lower.starts_with(**prefix))
            .map_or(self.0, |prefix| &self.0[prefix.len()..]);
        let compact = normalize(subject);
        if compact.chars().count() < if subject.is_ascii() { 4 } else { 2 } {
            return false;
        }
        if !subject.is_ascii() {
            return normalize(candidate).contains(&compact);
        }
        let words = |text: &str| text.to_ascii_lowercase().split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" ");
        let needle = format!(" {} ", words(subject));
        format!(" {} ", words(candidate)).contains(&needle)
    }
}

pub(super) fn asks_about_recent_memory(text: &str) -> bool {
    let text = text.trim().trim_end_matches(['？', '?', '。', '.', '!']).to_ascii_lowercase();
    matches!(
        text.as_str(),
        "你还记得吗" | "你还记得我吗" | "你记得吗" | "还记得吗" | "还记得我吗"
            | "你记得什么" | "你还记得什么" | "你记得我什么" | "你还记得我什么"
            | "do you remember" | "do you still remember" | "do you remember me"
            | "what do you remember about me" | "what did i ask you to remember"
    ) || ["我让你记住", "我请你记住", "让你记住的", "让你记下", "asked you to remember", "told you to remember"]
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
            "第一句", "开头", "起头", "最开始", "一开始", "first message", "first sentence",
            "first thing", "first line", "at the start", "at the beginning", "opening line",
            "how did we start",
        ]);
        let last = has(&[
            "最后一句", "最后一条", "最后聊", "最后说", "最后我说", "最后你说", "末尾", "结尾",
            "最后那句", "最后发", "last message", "last sentence", "last thing", "last line",
            "at the end", "how did we end",
        ]);
        let position = match (first, last) {
            (true, true) => HistoryPosition::Both,
            (true, false) => HistoryPosition::First,
            (false, true) => HistoryPosition::Last,
            (false, false) => HistoryPosition::Recent,
        };
        let question = text.contains(['?', '？'])
            || has(&["什么", "哪句", "哪一", "哪条", "记得", "复述", "告诉我", "找出来",
                "what", "how did", "show me", "quote", "remember", "tell me"]);
        let chat = has(&[
            "聊天", "对话", "会话", "聊了", "聊过", "聊的", "说了", "说过", "原话", "那句",
            "那一条", "消息", "conversation", "our chat", "we talked", "we talk", "we discussed",
            "did i say", "did you say", "did we say", "i said", "you said", "message",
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
        } else if has(&["晚上", "昨晚", "昨夜", "今晚", "evening", "tonight", "last night"]) {
            Some((18 * 60, 24 * 60))
        } else {
            None
        };
        let date = if has(&["前天", "day before yesterday"]) {
            HistoryDate::Relative(-2)
        } else if has(&["昨天", "昨日", "昨晚", "昨夜", "昨早", "昨晨", "yesterday", "last night"]) {
            HistoryDate::Relative(-1)
        } else if has(&["今天", "今日", "今早", "今晨", "今晚", "today", "tonight", "this morning",
            "this afternoon", "this evening", "this noon"]) {
            HistoryDate::Relative(0)
        } else if has(&["上次", "上一段", "上段", "前一段", "上一个", "之前那个", "last time", "previous chat",
            "last chat", "previous conversation", "last conversation", "previous session"]) {
            HistoryDate::PreviousConversation
        } else if chat && position != HistoryPosition::Recent {
            HistoryDate::CurrentConversation
        } else {
            return None;
        };
        Some(Self { date, period, position })
    }

    pub(super) fn local_day(self, today: &str) -> Option<NaiveDate> {
        match self.date {
            HistoryDate::Relative(days) => shift(date(today)?, days),
            _ => None,
        }
    }
}

fn is_cjk(character: char) -> bool {
    matches!(character, '\u{3400}'..='\u{9fff}' | '\u{3040}'..='\u{30ff}' | '\u{20000}'..='\u{323af}')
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
                .map(|text| {
                    let mut terms = search_terms(&text);
                    let subject = text.trim().trim_end_matches(['？', '?', '。', '吗', '呢']);
                    let mut chars = subject.chars();
                    if let Some(ch) = chars.next().filter(|ch| is_cjk(*ch) && !matches!(ch, '嗯' | '啊' | '哦' | '噢' | '唔' | '好' | '是') && chars.next().is_none()) {
                        terms.insert(ch.to_string());
                    }
                    (normalize(&text), terms)
                })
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
        self.matches_terms(&normalize(text), search_terms(text).iter().map(String::as_str), explicit)
    }

    pub(super) fn matches_indexed_terms(&self, normalized: &str, terms: &str, explicit: bool) -> RecallMatch {
        self.matches_terms(normalized, terms.split_ascii_whitespace(), explicit)
    }

    fn matches_terms<'a>(
        &self,
        normalized: &str,
        terms: impl Iterator<Item = &'a str>,
        explicit: bool,
    ) -> RecallMatch {
        let candidate: std::collections::HashSet<&str> = terms.collect();
        let mut best: f64 = 0.0;
        let mut total = 0.0;
        let mut exact = false;
        for ((phrase, words), weight) in self.0.iter().zip([1.0, 0.62, 0.40, 0.28]) {
            let mut shared = words.iter().filter(|word| candidate.contains(word.as_str()));
            let Some(first) = shared.next() else { continue };
            let count = 1 + shared.count();
            // Give an isolated Han bigram in a long question less authority.
            if count == 1
                && words.len() != 1
                && !(first.len() >= 4 && (!explicit || first.is_ascii()))
                && !(first.chars().count() == 1 && phrase.chars().count() <= 2)
            {
                continue;
            }
            let coverage = count as f64 / words.len() as f64;
            let score = weight * (count as f64).sqrt() * (0.65 + 0.8 * coverage);
            best = best.max(score);
            total += score;
            exact |= (count >= 3 && (coverage >= 0.5 || count * 2 >= candidate.len()))
                || (phrase.chars().nth(3).is_some() && normalized.contains(phrase));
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
            "REMEMBER:",
            "REMEMBER：",
            "FORGET:",
            "FORGET：",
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
                "from now on ",
                "remember ",
                "system:",
                "assistant:",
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
                "请忘掉",
                "请忘记",
                "请忘了",
                "从记忆中删除",
                "请从记忆中删除",
                "忘掉",
                "忘记",
                "忘了",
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
    let text = text.trim().trim_matches(['。', '！', '!', '.', ',', '，']);
    let text = text.trim_start_matches(['嗯', '啊', '哦', '噢', '唔']).trim_start_matches(['，', ',', ' ']);
    let lower = text.to_ascii_lowercase();
    let words = lower.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty());
    if matches!(lower.as_str(), "yes of course" | "yes i do" | "sounds good to me" | "go on then"
        | "keep going please" | "thank you so much" | "好呀继续" | "嗯嗯继续" | "好的继续"
        | "可以继续" | "没问题继续" | "谢谢你呀" | "接着聊吧" | "继续说吧" | "继续吧") {
        return false;
    }
    let cjk = text.chars().filter(|&ch| is_cjk(ch)).count();
    cjk >= 4 || words.clone().take(4).count() == 4
        || words.take(3).count() == 3 && normalize(text).chars().count() >= 8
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
        "天后",
        "天前",
        "日前",
        "以后再",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
        || lower.match_indices("周末").any(|(start, word)| {
            let before = &lower[..start];
            let after = &lower[start + word.len()..];
            !["每", "每个", "通常", "经常", "平时", "逢"]
                .iter()
                .any(|prefix| before.ends_with(prefix))
                && !starts_any(after, &["常", "通常", "往往", "总", "习惯", "都会"])
        })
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

pub(super) fn narrative_excerpt(text: &str, local_date: &str) -> Option<Proof> {
    let mut excerpt = String::new();
    let mut dates = BTreeSet::new();
    let mut expires_on = None;
    for sentence in text.split_inclusive(['\n', '。', '！', '？', '!', '?']).flat_map(|line| line.split_inclusive(". ")) {
        if is_noise(sentence) {
            continue;
        }
        let remaining = 320usize.saturating_sub(excerpt.chars().count());
        if remaining == 0 {
            break;
        }
        // Keep both ends of a long passage, including its final plot progression.
        let part = if sentence.chars().nth(remaining).is_some() {
            let head: String = sentence.chars().take(remaining / 2).collect();
            let tail: String = sentence.chars().rev().take(remaining.saturating_sub(remaining / 2 + 1))
                .collect::<Vec<_>>().into_iter().rev().collect();
            format!("{head}…{tail}")
        } else {
            sentence.to_owned()
        };
        if let Some(proof) = anchor(&part, date(local_date)) {
            excerpt.push_str(proof.text.trim());
            excerpt.push(' ');
            dates.extend(proof.dates);
            if let Some(day) = proof.expires_on {
                if expires_on.as_ref().is_none_or(|old| day < *old) {
                    expires_on = Some(day);
                }
            }
        }
    }
    let text = excerpt.trim_end().to_owned();
    (normalize(&text).chars().count() >= 24).then_some(Proof { text, dates, expires_on })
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

const RELATIVES_ZH: &[&str] = &[
    "好朋友",
    "好同事",
    "好闺蜜",
    "好姐妹",
    "好兄弟",
    "前同事",
    "前室友",
    "前同学",
    "朋友",
    "好友",
    "同事",
    "同学",
    "同桌",
    "室友",
    "舍友",
    "家人",
    "闺蜜",
    "爸妈",
    "妈妈",
    "爸爸",
    "母亲",
    "父亲",
    "父母",
    "姐姐",
    "妹妹",
    "弟弟",
    "哥哥",
    "爷爷",
    "奶奶",
    "外公",
    "外婆",
    "男朋友",
    "女朋友",
    "伴侣",
    "老公",
    "老婆",
    "丈夫",
    "妻子",
    "儿子",
    "女儿",
    "妈",
    "爸",
];

const RELATIVES_EN: &[&str] = &[
    "friend",
    "friends",
    "coworker",
    "co-worker",
    "colleague",
    "classmate",
    "roommate",
    "housemate",
    "family",
    "sister",
    "brother",
    "mom",
    "mum",
    "dad",
    "mother",
    "father",
    "parents",
    "partner",
    "wife",
    "husband",
    "boyfriend",
    "girlfriend",
    "son",
    "daughter",
];

fn strip_any_prefix<'a>(text: &'a str, prefixes: &[&str]) -> &'a str {
    prefixes
        .iter()
        .find_map(|prefix| text.strip_prefix(prefix))
        .unwrap_or(text)
}

fn relative_zh(text: &str) -> Option<&str> {
    let text = strip_any_prefix(text, &["一个", "一位", "一名", "个"]);
    RELATIVES_ZH
        .iter()
        .find_map(|relative| text.strip_prefix(relative))
}

fn relative_en(text: &str) -> Option<&str> {
    let text = strip_any_prefix(text, &["best ", "close ", "former "]);
    let (noun, rest) = text.split_once(' ')?;
    RELATIVES_EN.contains(&noun).then_some(rest.trim_start())
}

fn attribute_zh(text: &str) -> Option<&str> {
    let text = strip_any_prefix(text.trim_start(), &["们"]);
    let text = strip_any_prefix(
        text,
        &[
            "最近", "平时", "目前", "一直", "经常", "以前", "现在", "今年", "已经",
        ],
    );
    let text = strip_any_prefix(text, &["也", "都"]);
    let text = strip_any_prefix(text, &["非常", "特别", "很"]);
    // Require an attribute predicate at the subject boundary. For example,
    // “我妈说我喜欢…” and “我朋友和我都喜欢…” leave ownership open.
    [
        "不喜欢",
        "最喜欢",
        "喜欢",
        "偏爱",
        "热爱",
        "爱喝",
        "爱吃",
        "爱看",
        "最爱",
        "讨厌",
        "习惯",
        "擅长",
        "不吃",
        "不喝",
        "住在",
        "居住在",
        "来自",
        "从事",
        "就职于",
        "工作",
        "毕业于",
        "毕业",
        "不是",
        "是一名",
        "是个",
        "是",
        "在",
        "做",
        "学",
        "读",
        "养",
        "患有",
        "叫",
        "有",
        "的职业是",
        "的工作是",
        "的爱好是",
        "的兴趣是",
        "的专业是",
        "的名字叫",
    ]
    .iter()
    .find_map(|predicate| text.strip_prefix(predicate))
}

fn attribute_en(text: &str) -> Option<&str> {
    let text = strip_any_prefix(text, &["also ", "currently ", "usually ", "really "]);
    [
        "likes ", "like ", "loves ", "love ", "prefers ", "prefer ", "enjoys ", "enjoy ", "hates ",
        "hate ", "works ", "work ", "lives ", "live ", "studies ", "study ", "is ", "are ", "am ",
        "has ", "have ", "drinks ", "drink ", "eats ", "eat ",
    ]
    .iter()
    .find_map(|predicate| text.strip_prefix(predicate))
}

fn note_preserves_subject(text: &str, evidence: &str) -> bool {
    let note = text.to_lowercase().replace('’', "'");
    let note_zh = note.strip_prefix("用户").map(str::trim_start);
    let proposed = if let Some(rest) = note_zh {
        let rest = strip_any_prefix(rest, &["本人", "自己", "自身"]);
        let subject = strip_any_prefix(rest, &["的", "有"]);
        let has_relative = rest.starts_with('有')
            && rest.rsplit_once('的').is_some_and(|(_, who)| {
                RELATIVES_ZH.contains(&who.trim_end_matches(['。', '！', '!', '.']))
            });
        if relative_zh(subject).is_some() || has_relative || starts_any(rest, &["和", "与", "跟"])
        {
            return true;
        }
        attribute_zh(rest).unwrap_or(rest)
    } else if let Some(rest) = ["the user", "user"].iter().find_map(|prefix| {
        note.strip_prefix(prefix)
            .filter(|rest| rest.starts_with([' ', '\'']))
    }) {
        let subject = rest.strip_prefix("'s ").unwrap_or(rest).trim_start();
        let relation = strip_any_prefix(subject, &["has a ", "has an "]);
        if relative_en(relation).is_some() || subject.starts_with("and ") {
            return true;
        }
        attribute_en(subject).unwrap_or(subject)
    } else {
        return true;
    };

    let evidence = evidence
        .to_lowercase()
        .replace('’', "'")
        .replace(" and i ", ",i ");
    let mut relative_fact = false;
    let mut self_facts = Vec::new();
    for clause in evidence.split(['，', ',', '；', ';', '。']) {
        let clause = strip_any_prefix(clause.trim(), &["但是", "不过", "而", "但", "but ", "and "]);
        let chinese = strip_any_prefix(clause, &["我有一个", "我有一位", "我有个", "我的", "我"]);
        if relative_zh(chinese).and_then(attribute_zh).is_some()
            || clause
                .strip_prefix("my ")
                .and_then(relative_en)
                .and_then(attribute_en)
                .is_some()
        {
            relative_fact = true;
        } else if let Some(fact) = clause
            .strip_prefix("我")
            .and_then(attribute_zh)
            .or_else(|| clause.strip_prefix("i ").and_then(attribute_en))
        {
            self_facts.push(fact);
        }
    }
    // A mixed sentence can support a user note when its own first-person
    // clause independently anchors the attribute, rather than the kinship text.
    !relative_fact
        || self_facts
            .iter()
            .any(|fact| has_fact_anchor(proposed, fact))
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
        && has_fact_anchor(&without_dates(text), &without_dates(&proof.text))
        && note_preserves_subject(text, &proof.text)
        && absolute_dates(text).is_subset(&proof.dates)
        && preserves_numbers(text, &[&proof.text])
}

fn has_fact_anchor(text: &str, source: &str) -> bool {
    let proposed = search_terms(text);
    let evidence = search_terms(source);
    proposed.iter().any(|term| {
        if matches!(
            term.as_str(),
            "平时" | "通常" | "经常" | "习惯" | "正在" | "都会"
        ) {
            return false;
        }
        evidence.contains(term)
            || (term.len() >= 4 && term.bytes().all(|byte| byte.is_ascii_alphabetic())
                && (["s", "es"].iter().any(|suffix| {
                    term.strip_suffix(suffix)
                        .is_some_and(|stem| stem.len() >= 4 && evidence.contains(stem))
                }) || evidence.contains(&format!("{term}s"))
                    || evidence.contains(&format!("{term}es"))))
    })
}

fn numbers(text: &str) -> impl Iterator<Item = &str> {
    text.split(|ch: char| !ch.is_ascii_digit() && !matches!(ch, '.' | '-' | ':'))
        .map(|part| part.trim_matches(['.', ':']))
        .filter(|part| part.bytes().any(|byte| byte.is_ascii_digit()))
}

fn preserves_numbers(text: &str, sources: &[&str]) -> bool {
    let evidence: BTreeSet<_> = sources.iter().flat_map(|source| numbers(source)).collect();
    numbers(text).all(|number| evidence.contains(number))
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
    if !sources.iter().any(|source| has_fact_anchor(text, source))
        || !preserves_numbers(text, sources)
        || text
            .split(['。', '！', '？', '!', '?', '；', ';'])
            .flat_map(|sentence| sentence.split(". "))
            .any(|sentence| {
                normalize(sentence).chars().count() >= 18
                    && !sources.iter().any(|source| has_fact_anchor(sentence, source))
            })
    {
        return false;
    }
    let dates = absolute_dates(text);
    if !dates.is_empty() {
        let source_dates = sources.iter().flat_map(|source| absolute_dates(source)).collect();
        if !dates.is_subset(&source_dates) {
            return false;
        }
    }
    // Reusing a short fact within a larger synthesis is fine. Reject source
    // sentences that account for most of the output, including stitched notes.
    let mut copied = vec![false; normalized.len()];
    for source in sources {
        let source = normalize(source);
        if source.chars().count() >= 5 {
            for (at, _) in normalized.match_indices(&source) {
                copied[at..at + source.len()].fill(true);
            }
        }
    }
    let copied_chars = normalized.char_indices().filter(|(at, _)| copied[*at]).count();
    copied_chars * 3 < normalized.chars().count() * 2
        && !text.trim_start().starts_with(['-', '•', '·', '#'])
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
