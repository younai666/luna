use super::{ChatTurnInput, ReplyQuoteSource};
use crate::api::web_search::{
    current_date_ymd, is_international_news, is_weather_query, sanitize_search_query, SearchQuery,
    SocialPlatform,
};
use crate::memory::asks_about_chat;

pub(super) enum Lookup {
    Search(SearchQuery),
    MissingSubject,
}

const SEARCH_VERBS: &[&str] = &[
    "重新搜索",
    "重新搜",
    "再搜索",
    "再搜一下",
    "再搜",
    "搜索一下",
    "搜一下",
    "搜索",
    "搜搜",
    "搜",
    "交叉验证核实",
    "交叉验证",
    "核实一下",
    "核实",
    "查证一下",
    "查证",
    "核对一下",
    "核对",
    "查一下",
    "查查",
    "再查",
    "查",
    "search again",
    "search for",
    "web search",
    "look it up",
    "google it",
    "cross-check",
    "cross check",
    "double-check",
    "double check",
    "fact-check",
    "fact check",
    "verify",
    "search",
];
const PLATFORM_NAMES: &[(SocialPlatform, &[&str])] = &[
    (
        SocialPlatform::Bilibili,
        &["site:bilibili.com", "bilibili", "哔哩哔哩", "b站"],
    ),
    (
        SocialPlatform::X,
        &[
            "site:twitter.com",
            "site:x.com",
            "twitter",
            "x.com",
            "推特",
            "x上",
            "x 上",
        ],
    ),
    (
        SocialPlatform::Douyin,
        &["site:douyin.com", "douyin", "抖音"],
    ),
];
const MEME_SUFFIXES: &[&str] = &[
    "到底是什么梗",
    "是什么意思",
    "是什么梗",
    "是啥梗",
    "啥梗",
    "什么梗",
    "这个梗",
    "那个梗",
    "梗的出处",
    "梗的来源",
    "梗出处",
    "的出处",
    "出自哪里",
    "是哪里来的",
];

pub(super) fn plan(turns: &[ChatTurnInput]) -> Option<Lookup> {
    let mut user_turns = turns.iter().rev().filter(|turn| turn.role == "user");
    let latest = user_turns.next()?;
    let user = latest.content.trim();
    let command = search_command(user);
    if matches!(command, SearchCommand::Suppressed) {
        return None;
    }
    if asks_about_chat(user) {
        return clauses(user).rev().find_map(|clause| {
            let platform = find_platform(clause);
            let lower = clause.to_ascii_lowercase();
            let explicitly_online = platform.is_some()
                || ["联网", "上网", "网上", "web search", "google"]
                    .iter()
                    .any(|marker| lower.contains(marker));
            if !explicitly_online || asks_about_chat(clause) {
                return None;
            }
            let target = subject(search_command(clause).target()?)?;
            make_query(&target, platform, platform.is_some(), false).map(Lookup::Search)
        });
    }
    let command = command.target();
    let meme = is_meme_question(user);
    let correction = corrected_subject(user);
    let prior: Vec<_> = user_turns.take(6).collect();
    let correcting_search = correction.is_some()
        && prior.iter().any(|turn| {
            search_command(&turn.content).target().is_some() || is_meme_question(&turn.content)
        });
    let realtime = looks_like_high_confidence_realtime_query(user);
    let named_reference = user.starts_with("萌娘百科") || user.starts_with("维基百科")
        || user.get(..10).is_some_and(|prefix| prefix.eq_ignore_ascii_case("wikipedia "));
    if command.is_none() && !meme && !correcting_search && (!(realtime || named_reference) || !latest.images.is_empty())
    {
        return None;
    }

    let platform = find_platform(user);
    let direct = correction
        .filter(|_| correcting_search)
        .or_else(|| command.and_then(subject))
        .or_else(|| {
            clauses(user)
                .rev()
                .filter(|clause| {
                    is_meme_question(clause) && search_command(clause).target().is_none()
                })
                .find_map(subject)
        });
    let quoted = latest
        .reply_quotes
        .as_deref()
        .into_iter()
        .flatten()
        .rev()
        .find_map(|quote| {
            matches!(
                quote.source,
                ReplyQuoteSource::User | ReplyQuoteSource::Assistant
            )
            .then(|| subject(&quote.text))
            .flatten()
        });
    let prior_target = || {
        prior.iter().find_map(|turn| {
            let text = turn.content.trim();
            corrected_subject(text)
                .or_else(|| match search_command(text) {
                    SearchCommand::Request(target) => subject(target),
                    SearchCommand::Absent if leading_topic(text) => subject(text),
                    _ => None,
                })
                .map(|target| (target, text))
        })
    };
    let (target, inherited) = if let Some(direct) = direct {
        (direct, None)
    } else if let Some(quoted) = quoted {
        (quoted, None)
    } else if let Some(merged) = user
        .lines()
        .rev()
        .skip(1)
        .find_map(|line| leading_topic(line).then(|| subject(line)).flatten())
    {
        (merged, None)
    } else if (realtime || named_reference) && !meme {
        (user.to_owned(), None)
    } else if !latest.images.is_empty() {
        return None;
    } else if let Some((target, previous)) = prior_target() {
        (target, Some(previous))
    } else {
        return Some(Lookup::MissingSubject);
    };
    let platform = platform.or_else(|| inherited.and_then(find_platform));
    let fresh = command.is_some()
        && [
            "再搜",
            "重新搜",
            "搜错",
            "再查",
            "search again",
            "double-check",
        ]
        .iter()
        .any(|word| user.to_ascii_lowercase().contains(word));
    let prior_meme = inherited.is_some_and(is_meme_question);
    let strict = meme
        || prior_meme
        || platform.is_some()
        || correcting_search
        || (command.is_some()
            && !looks_like_high_confidence_realtime_query(&target)
            && compact_topic(&target));
    let mut lookup = make_query(&target, platform, strict, fresh || correcting_search)?;
    // Contextual corrections can add a user-supplied clue while retaining the exact subject.
    if lookup.exact_subject.is_some() && inherited.is_some() {
        if let Some(clue) = correction_clue(user) {
            lookup.keywords = sanitize_search_query(&format!("{} {clue}", lookup.keywords));
        }
    }
    Some(Lookup::Search(lookup))
}

#[cfg(test)]
pub(crate) fn query_for_live_test(turns: &[ChatTurnInput]) -> Option<SearchQuery> {
    match plan(turns)? {
        Lookup::Search(query) => Some(query),
        Lookup::MissingSubject => None,
    }
}

pub(super) fn from_directive(raw: &str, current: &str) -> Option<Lookup> {
    // A model continuation can select a public subject the user actually typed.
    // Search engines never receive terms sourced only from the persona or memory.
    let fold = |text: &str| -> String {
        text.chars().filter(|ch| ch.is_alphanumeric()).flat_map(char::to_lowercase).collect()
    };
    if private_search_text(current) || private_search_text(raw) {
        return None;
    }
    let platform = find_platform(raw);
    let target = subject(raw)?;
    let topic = fold(&target);
    if topic.chars().count() < 2 || !fold(current).contains(&topic) {
        return None;
    }
    let strict = platform.is_some() || is_meme_question(raw) || compact_topic(&target);
    make_query(&target, platform, strict, false).map(Lookup::Search)
}

fn make_query(
    target: &str,
    platform: Option<SocialPlatform>,
    strict: bool,
    refresh: bool,
) -> Option<SearchQuery> {
    if private_search_text(target) {
        return None;
    }
    let strict = strict && !is_weather_query(target) && !is_international_news(target);
    let keywords = if strict {
        sanitize_search_query(target)
    } else {
        clean_fallback_search_query(target)
    };
    (keywords.chars().count() >= 2).then(|| SearchQuery {
        keywords: keywords.clone(),
        exact_subject: strict.then_some(keywords),
        platform,
        refresh,
    })
}

fn find_platform(text: &str) -> Option<SocialPlatform> {
    let lower = text.to_ascii_lowercase();
    PLATFORM_NAMES.iter().find_map(|(platform, names)| {
        names
            .iter()
            .any(|name| lower.contains(name))
            .then_some(*platform)
    })
}

fn clauses(text: &str) -> impl DoubleEndedIterator<Item = &str> {
    text.split(['，', '。', '！', '？', '；', '\n', ',', '!', '?', ';'])
        .map(str::trim)
        .filter(|part| !part.is_empty())
}

enum SearchCommand<'a> {
    Request(&'a str),
    Suppressed,
    Absent,
}

impl<'a> SearchCommand<'a> {
    fn target(self) -> Option<&'a str> {
        match self {
            Self::Request(target) => Some(target),
            _ => None,
        }
    }
}

pub(super) fn lookup_suppressed(turns: &[ChatTurnInput]) -> bool {
    turns
        .iter()
        .rev()
        .find(|turn| turn.role == "user")
        .is_some_and(|turn| matches!(search_command(&turn.content), SearchCommand::Suppressed))
}

fn search_command(text: &str) -> SearchCommand<'_> {
    for clause in clauses(text).rev() {
        let lower = clause.to_ascii_lowercase();
        let request = ["请你", "请", "先", "你", "please "]
            .into_iter()
            .find_map(|prefix| lower.strip_prefix(prefix))
            .unwrap_or(&lower)
            .trim_start();
        if [
            "别搜",
            "别再搜",
            "不要再搜",
            "不必搜",
            "不用搜",
            "不需要搜",
            "不要搜",
            "禁止搜索",
            "别查",
            "不用查",
            "不要查",
            "别联网",
            "不要联网",
            "不用上网",
            "didn't search",
            "don't search",
            "do not search",
            "don't look it up",
            "no web search",
        ]
        .iter()
        .any(|prefix| request.starts_with(prefix))
        {
            return SearchCommand::Suppressed;
        }
        // Exclude sentences merely mentioning a search feature. Imperatives start
        // a clause, or the verb follows a request wrapper or a platform name.
        for (index, _) in lower.char_indices() {
            let tail = &lower[index..];
            let prefix = lower[..index].trim();
            let request = index == 0
                || [
                    "去", "帮我", "给我", "请你", "请", "再", "网上", "联网", "上网", "please",
                    "you", "上",
                ]
                .iter()
                .any(|p| prefix.ends_with(p))
                || PLATFORM_NAMES
                    .iter()
                    .any(|(_, names)| names.iter().any(|p| prefix.ends_with(p)));
            if !request {
                continue;
            }
            let Some((verb, after)) = SEARCH_VERBS.iter().find_map(|&verb| {
                let after = tail.strip_prefix(verb)?;
                if verb.is_ascii() && after.starts_with(|c: char| c.is_ascii_alphabetic()) {
                    return None;
                }
                Some((verb, after))
            }) else {
                continue;
            };
            if [
                "框", "功能", "按钮", "栏", "记录", "页面", "逻辑", "算法", "引擎", "过", "错了",
                "到了",
            ]
            .iter()
            .any(|p| after.trim_start().starts_with(p))
            {
                continue;
            }
            return SearchCommand::Request(clause[index + verb.len()..].trim());
        }
    }
    SearchCommand::Absent
}

fn is_meme_question(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "什么梗",
        "啥梗",
        "梗出处",
        "梗的出处",
        "梗的来源",
        "这个梗是什么",
    ]
    .iter()
    .any(|part| text.contains(part))
        || (search_command(text).target().is_some()
            && (text.contains("这个梗") || text.contains("那个梗")))
        || lower.contains("this meme")
        || lower.contains("meme origin")
}

fn corrected_subject(text: &str) -> Option<String> {
    let after = text
        .split_once("我说的是")
        .or_else(|| text.split_once("我指的是"))?
        .1;
    let (affirmed, _) = after.split_once("不是")?;
    subject(affirmed)
}

fn correction_clue(text: &str) -> Option<&str> {
    let lower = text.to_ascii_lowercase();
    if !["搜错", "查错", "再搜", "重新查", "search again", "wrong result", "double-check"]
        .iter().any(|marker| lower.contains(marker))
    {
        return None;
    }
    clauses(text).find_map(|part| {
        let lower = part.to_ascii_lowercase();
        let prefix = ["这是", "它是", "线索是", "关键词是", "说的是", "context:", "clue:", "keyword:", "it's from "]
            .iter().find(|prefix| lower.starts_with(**prefix))?;
        let clue = part[prefix.len()..].trim();
        let clue = ["那一套", "那一类", "那种", "那个", "的梗"]
            .iter().find_map(|suffix| clue.strip_suffix(suffix)).unwrap_or(clue).trim();
        (compact_topic(clue) && !private_search_text(clue)).then_some(clue)
    })
}

fn private_search_text(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    ["我的住址", "家庭住址", "我住在", "我的地址", "我的手机号", "我的电话号码",
        "身份证号", "我的密码", "门禁编号", "聊天记录", "我跟你说过", "my address",
        "my password", "my phone number", "my api key", "our chat history", "private conversation"]
        .iter().any(|marker| lower.contains(marker))
        || text.contains(['\r', '\n'])
        || text.contains("[[")
        || text.contains("［［")
        || text.contains("【【")
        || text.split_whitespace().any(|word| {
            word.starts_with("sk-") && word.len() >= 20
                || word.contains('@') && word.split_once('@').is_some_and(|(local, domain)| {
                    !local.is_empty() && domain.contains('.')
                })
        })
}

fn leading_topic(text: &str) -> bool {
    let first = clauses(text).next().unwrap_or_default();
    !private_search_text(first) && (is_meme_question(text)
        || looks_like_high_confidence_realtime_query(text)
        || compact_topic(first))
        && ![
            "宝宝",
            "我觉得",
            "我今天",
            "你怎么",
            "你说的",
            "你搜",
            "再来",
            "帮我",
            "看一下",
            "拜托",
        ]
        .iter()
        .any(|p| first.starts_with(p))
}

fn compact_topic(text: &str) -> bool {
    let text = text.trim();
    (2..=24).contains(&text.chars().count())
        && text.split_whitespace().count() <= 3
        && !text
            .chars()
            .any(|c| matches!(c, '，' | '。' | '？' | ',' | '?' | '\n'))
}

fn subject(raw: &str) -> Option<String> {
    let mut candidate = clauses(raw).next()?;
    for (open, close) in [('「', '」'), ('“', '”'), ('"', '"'), ('《', '》')] {
        if let Some(quoted) = candidate
            .split_once(open)
            .and_then(|(_, tail)| tail.split_once(close))
        {
            candidate = quoted.0;
            break;
        }
    }
    let mut text = candidate.trim().to_owned();
    for (_, names) in PLATFORM_NAMES {
        for name in *names {
            text = strip_ascii_phrase_ci(&text, name);
        }
    }
    let mut tail = text.trim_matches(|c: char| c.is_whitespace() || matches!(c, ':' | '：'));
    while let Some(rest) = [
        "一下",
        "关于",
        "你知道",
        "你听过",
        "有没有听过",
        "网上说的",
        "上的",
        "上面",
        "上",
        "找找",
        "查查",
        "for ",
    ]
    .iter()
    .find_map(|prefix| tail.strip_prefix(prefix))
    {
        tail = rest.trim();
    }
    for suffix in MEME_SUFFIXES
        .iter()
        .chain(["是什么", "是啥", "的意思", "一下", "看看", "吧", "呗"].iter())
    {
        if let Some(rest) = tail.strip_suffix(suffix).or_else(|| {
            tail.strip_suffix(['吗', '呀'])
                .and_then(|text| text.strip_suffix(suffix))
        }) {
            tail = rest.trim();
        }
    }
    let cleaned = sanitize_search_query(trim_edge_punctuation_preserve_semver(tail));
    let placeholder = [
        "这",
        "这个",
        "那个",
        "这句",
        "那句话",
        "这是什么",
        "这个是什么",
        "那个是什么",
        "是什么",
        "是啥",
        "梗",
        "这是什么梗",
        "这句是什么梗",
        "去",
        "一下",
        "看",
        "看一下",
        "刚才那个",
        "刚刚那个",
        "再",
        "它",
        "it",
        "this",
        "that",
        "this meme",
        "that meme",
        "again",
        "and verify",
        "for",
    ]
    .iter()
    .any(|value| cleaned.eq_ignore_ascii_case(value));
    (!placeholder && cleaned.chars().count() >= 2).then_some(cleaned)
}

pub(super) fn no_evidence_text(lookup: &Lookup) -> String {
    match lookup {
        Lookup::MissingSubject => "你想查的是哪句？".into(),
        Lookup::Search(query)
            if query
                .keywords
                .chars()
                .any(|c| ('\u{3400}'..='\u{9fff}').contains(&c)) =>
        {
            if let Some(subject) = &query.exact_subject {
                format!("我没查到能对上「{subject}」的结果。")
            } else {
                "我暂时没查到能确认这件事的结果。".into()
            }
        }
        Lookup::Search(_) => "I couldn't find a reliable match for that.".into(),
    }
}

fn strip_ascii_phrase_ci(input: &str, phrase_lower: &str) -> String {
    if phrase_lower.is_empty() {
        return input.to_owned();
    }
    let mut out = String::with_capacity(input.len());
    let lower = input.to_ascii_lowercase();
    let lower_bytes = lower.as_bytes();
    let phrase_bytes = phrase_lower.as_bytes();
    let p_len = phrase_bytes.len();
    let mut i = 0usize;
    while i < input.len() {
        if i + p_len <= lower_bytes.len() && &lower_bytes[i..i + p_len] == phrase_bytes {
            let before_ok = i == 0 || !lower_bytes[i - 1].is_ascii_alphanumeric();
            let after_ok =
                i + p_len == lower_bytes.len() || !lower_bytes[i + p_len].is_ascii_alphanumeric();
            if before_ok && after_ok {
                out.push(' ');
                i += p_len;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn contains_four_digit_year(text: &str) -> bool {
    text.split(|c: char| !c.is_ascii_digit()).any(|tok| {
        tok.len() == 4
            && tok
                .parse::<u16>()
                .map(|y| (2000..=2099).contains(&y))
                .unwrap_or(false)
    })
}

fn trim_edge_punctuation_preserve_semver(tok: &str) -> &str {
    tok.trim_matches(|c: char| {
        matches!(
            c,
            '.' | ','
                | '?'
                | '!'
                | ';'
                | ':'
                | '"'
                | '\''
                | '('
                | ')'
                | '['
                | ']'
                | '，'
                | '。'
                | '？'
                | '！'
                | '；'
                | '：'
                | '“'
                | '”'
                | '（'
                | '）'
        )
    })
}

fn clean_fallback_search_query(raw: &str) -> String {
    let mut stripped = raw.to_string();
    for zh_phrase in [
        "交叉验证核实",
        "交叉验证",
        "核实一下",
        "核实",
        "查证一下",
        "查证",
        "核对一下",
        "核对",
        "你知道吗",
        "知道吗",
        "是什么版本",
        "是什么",
        "帮我搜索",
        "帮我查一下",
        "帮我查",
        "搜索一下",
        "搜一下",
        "查一下",
        "请问",
        "联网",
        "？",
        "?",
        "。",
        "，",
        ",",
        "！",
        "!",
    ] {
        let replacement = if zh_phrase == "是什么版本" {
            " 最新版本"
        } else {
            " "
        };
        stripped = stripped.replace(zh_phrase, replacement);
    }
    for en_phrase in [
        "cross-check and verify",
        "cross check and verify",
        "cross-check",
        "cross check",
        "double-check",
        "double check",
        "fact-check",
        "fact check",
        "search again",
        "web search",
        "look it up",
        "google it",
        "are you sure about",
        "are you sure",
        "when was it released",
        "what is the",
        "what's the",
        "what is",
        "right now",
        "please",
        "can you",
        "could you",
        "verify",
    ] {
        stripped = strip_ascii_phrase_ci(&stripped, en_phrase);
    }

    // Strip edge/stray punctuation per token without harming semver (e.g. 1.100.1) or domains (kernel.org).
    let mut tokens: Vec<String> = stripped
        .split_whitespace()
        .map(trim_edge_punctuation_preserve_semver)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect();

    // Trim trailing dangling conjunctions/prepositions left behind after phrase stripping (e.g. "... version and").
    const DANGLING_TAILS: &[&str] = &[
        "and", "or", "for", "of", "in", "on", "to", "the", "a", "an", "with",
    ];
    while tokens
        .last()
        .map(|t| DANGLING_TAILS.contains(&t.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
    {
        tokens.pop();
    }

    // Compact verbose English multi-clause questions (> 6 words) by removing low-signal interrogative filler
    // so long-lived software queries don't get hijacked by old CVE/forum threads.
    if tokens.len() > 6 {
        const VERBOSE_FILLER: &[&str] = &[
            "and", "what", "which", "who", "when", "where", "how", "did", "does", "do", "was",
            "were", "is", "are", "it", "its", "their", "they", "for", "of", "the", "a", "an",
            "that", "this", "recently",
        ];
        let compacted: Vec<String> = tokens
            .iter()
            .filter(|t| !VERBOSE_FILLER.contains(&t.to_ascii_lowercase().as_str()))
            .cloned()
            .collect();
        if compacted.len() >= 3 {
            tokens = compacted;
        }
    }

    let mut q = sanitize_search_query(&tokens.join(" "));
    if q.is_empty() {
        return q;
    }

    // Anchor timeless "latest/current" non-weather queries to the current calendar year
    // when no year or explicit semver is present, preventing decades-old archives from outranking 2026 releases.
    let q_low = q.to_ascii_lowercase();
    let asks_fresh_non_weather = (q.contains("最新")
        || q.contains("目前")
        || q.contains("当前")
        || q.contains("近期")
        || q_low.contains("latest")
        || q_low.contains("newest")
        || q_low.contains("current")
        || q_low.contains("recent"))
        && !(q.contains("天气")
            || q.contains("气温")
            || q_low.contains("weather")
            || q_low.contains("forecast"));
    if asks_fresh_non_weather && !contains_four_digit_year(&q) && !contains_semver_like_token(&q) {
        let today = current_date_ymd();
        if let Some(year) = today.get(0..4) {
            q = format!("{q} {year}");
        }
    }

    q
}

fn contains_semver_like_token(text: &str) -> bool {
    text.split(|c: char| !c.is_ascii_alphanumeric() && c != '.')
        .any(|tok| {
            let trimmed = tok.trim_start_matches(['v', 'V']);
            let mut parts = trimmed.split('.');
            let (Some(a), Some(b)) = (parts.next(), parts.next()) else {
                return false;
            };
            !a.is_empty()
                && !b.is_empty()
                && a.chars().all(|c| c.is_ascii_digit())
                && b.chars().all(|c| c.is_ascii_digit())
        })
}

fn looks_like_high_confidence_realtime_query(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 220 {
        return false;
    }
    let low = trimmed.to_ascii_lowercase();

    // 1. Live weather / temperature queries.
    if is_weather_query(trimmed) {
        return true;
    }

    // 2. Live software / product versions & release-note / patch-fix queries.
    let has_freshness = trimmed.contains("最新")
        || trimmed.contains("目前")
        || trimmed.contains("当前")
        || trimmed.contains("现在")
        || trimmed.contains("近期")
        || trimmed.contains("最近")
        || trimmed.contains("今日")
        || trimmed.contains("今天")
        || trimmed.contains("近一周")
        || trimmed.contains("本周")
        || trimmed.contains("刚刚")
        || low.contains("latest")
        || low.contains("newest")
        || low.contains("current")
        || low.contains("recent")
        || low.contains("right now");
    let has_release_entity = trimmed.contains("版本")
        || trimmed.contains("稳定版")
        || trimmed.contains("正式版")
        || trimmed.contains("测试版")
        || trimmed.contains("发布")
        || trimmed.contains("更新")
        || low.contains("version")
        || low.contains("release")
        || low.contains("stable")
        || low.contains("changelog")
        || low.contains("patch");
    if has_freshness && (has_release_entity || is_international_news(trimmed)) {
        return true;
    }
    let asks_version_fix = contains_semver_like_token(trimmed)
        && (trimmed.contains("修复")
            || trimmed.contains("修了")
            || trimmed.contains("更新")
            || trimmed.contains("改了")
            || trimmed.contains("什么")
            || low.contains("fix")
            || low.contains("bug")
            || low.contains("change")
            || low.contains("release"));
    if asks_version_fix {
        return true;
    }

    // 3. Live market quotes / breaking news / trending topics.
    trimmed.contains("汇率")
        || trimmed.contains("股价")
        || trimmed.contains("金价")
        || trimmed.contains("油价")
        || trimmed.contains("币价")
        || trimmed.contains("热搜")
        || trimmed.contains("今日新闻")
        || trimmed.contains("最新新闻")
        || low.contains("exchange rate")
        || low.contains("stock price")
        || low.contains("breaking news")
        || low.contains("latest news")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::chat_completion::{ChatImageInput, ReplyQuoteInput};

    fn turn(role: &str, text: &str) -> ChatTurnInput {
        ChatTurnInput {
            role: role.into(),
            content: text.into(),
            images: vec![],
            reply_targets: None,
            message_times: None,
            reply_quotes: None,
        }
    }

    fn query(turns: &[ChatTurnInput]) -> SearchQuery {
        let Some(Lookup::Search(query)) = plan(turns) else {
            panic!("expected a search")
        };
        query
    }

    #[test]
    fn screenshots_preserve_exact_terms_through_corrections_and_media() {
        let fish = turn("user", "去搜八股鱼");
        assert_eq!(
            query(&[fish.clone()]).exact_subject.as_deref(),
            Some("八股鱼")
        );
        let answer = turn("assistant", "八股文就是以前八股考试的文章");
        let corrected = turn("user", "我说的是八股鱼，不是八股文");
        let lookup = query(&[fish, answer, corrected]);
        assert_eq!(lookup.keywords, "八股鱼");
        assert!(lookup.refresh);

        let mut photo = turn("assistant", "给你看刚才那张图");
        photo.images.push(ChatImageInput {
            mime_type: "image/png".into(),
            base64_data: "YQ==".into(),
        });
        let meme = turn("user", "冷崩冷崩一冷崩，我这窝囊的前半生");
        let ask = turn("user", "你跟不上时代了我看，你去搜一下这是什么梗");
        let lookup = query(&[meme.clone(), photo.clone(), ask.clone()]);
        assert_eq!(lookup.exact_subject.as_deref(), Some("冷崩冷崩一冷崩"));
        let merged = turn("user", "冷崩冷崩一冷崩，我这窝囊的前半生\n帮我搜这个梗");
        assert_eq!(
            query(&[merged]).exact_subject.as_deref(),
            Some("冷崩冷崩一冷崩")
        );
        let question = turn("user", "你知道冷崩冷崩一冷崩是什么梗吗？");
        assert_eq!(
            query(&[question]).exact_subject.as_deref(),
            Some("冷崩冷崩一冷崩")
        );
        let fabricated = turn("assistant", "汽修师傅干活那种视频");
        let correction = turn("user", "你搜错了，这是东北人那一套，再搜索");
        let lookup = query(&[meme, photo, ask, fabricated, correction]);
        assert_eq!(lookup.exact_subject.as_deref(), Some("冷崩冷崩一冷崩"));
        assert_eq!(lookup.keywords, "冷崩冷崩一冷崩 东北人");
        assert!(lookup.refresh);
    }

    #[test]
    fn scoped_search_uses_quoted_subject_and_ignores_ordinary_chat() {
        let older = turn("user", "八股鱼");
        let mut ask = turn("user", "去推特搜这个梗");
        ask.reply_quotes = Some(vec![ReplyQuoteInput {
            source: ReplyQuoteSource::User,
            after_bytes: 0,
            text: "冷崩冷崩一冷崩".into(),
            image_count: 0,
        }]);
        let lookup = query(&[older, ask]);
        assert_eq!(lookup.exact_subject.as_deref(), Some("冷崩冷崩一冷崩"));
        assert_eq!(lookup.platform, Some(SocialPlatform::X));
        assert_eq!(
            query(&[turn("user", "B站搜八股鱼")]).platform,
            Some(SocialPlatform::Bilibili)
        );
        assert_eq!(
            query(&[turn("user", "去抖音搜我这窝囊的前半生")]).platform,
            Some(SocialPlatform::Douyin)
        );
        for text in ["我今天好累想抱抱", "搜索功能怎么用", "不要搜索这个梗"] {
            assert!(plan(&[turn("user", text)]).is_none(), "{text}");
        }
        assert!(matches!(
            plan(&[turn("user", "查一下这个梗")]),
            Some(Lookup::MissingSubject)
        ));
    }

    #[test]
    fn a_later_negation_stops_earlier_searches_and_realtime_fallback() {
        for text in [
            "搜一下六花什么梗，别搜了",
            "今天北京天气，不用搜",
            "Search for AI news, please don't search after all",
        ] {
            let turns = [turn("user", text)];
            assert!(plan(&turns).is_none(), "{text}");
            assert!(lookup_suppressed(&turns), "{text}");
        }
        let resumed = [turn("user", "别搜旧消息，搜八股鱼")];
        assert_eq!(query(&resumed).keywords, "八股鱼");
        assert!(!lookup_suppressed(&resumed));
    }

    #[test]
    fn stripping_an_empty_ascii_phrase_leaves_all_bytes_untouched() {
        assert_eq!(
            strip_ascii_phrase_ci("中 word - MIXED", ""),
            "中 word - MIXED"
        );
    }

    #[test]
    fn private_recall_does_not_send_a_lookup_without_an_explicit_public_subject() {
        for text in [
            "我之前跟你说过，谁拿走了那张绿色公交票？",
            "帮我查一下我跟你提过的那张车票。",
            "你还记得我之前跟你聊过的那个梗吗？",
        ] {
            assert!(plan(&[turn("user", text)]).is_none(), "{text}");
        }
        let mixed = turn("user", "你还记得我的车票吗？另外，去B站搜八股鱼");
        let search = query(&[mixed]);
        assert_eq!(search.platform, Some(SocialPlatform::Bilibili));
        assert_eq!(search.keywords, "八股鱼");
    }

    #[test]
    fn recent_international_news_is_routed_even_without_a_search_imperative() {
        let planned = query(&[turn("user", "近期外网 Anthropic AI 热点新闻")]);
        assert!(planned.keywords.contains("Anthropic"));
        assert!(planned.exact_subject.is_none());
        let Some(Lookup::Search(planned)) = from_directive("最近AI新闻", "最近AI新闻怎么样？") else {
            panic!("expected news query")
        };
        assert!(planned.exact_subject.is_none());
    }

    #[test]
    fn live_version_questions_keep_their_subject_and_crosscheck_follows_user_turn() {
        let first = turn("user", "What is the latest stable Python version and when was it released? Cross-check and verify.");
        let query_text = query(&[first]).keywords;
        assert!(query_text.contains("Python"));
        assert!(query_text.contains(&current_date_ymd()[..4]));
        assert!(!query_text.to_ascii_lowercase().contains("cross-check"));
        let older = turn("user", "Rust 最新稳定版本是什么？");
        let answer = turn("assistant", "我不太确定");
        let again = turn("user", "Search again and verify");
        assert!(query(&[older, answer, again]).keywords.contains("Rust"));
    }
}
