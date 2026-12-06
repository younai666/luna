use super::{ChatTurnInput, ReplyQuoteSource};
use crate::api::web_search::{
    asks_for_weather, contains_detailed_location, currency_code, current_date_ymd,
    has_known_weather_place, is_international_news, public_weather_place, sanitize_search_query,
    SearchQuery, SocialPlatform,
};
use crate::memory::{asks_about_chat, DialogueContext};

pub(super) enum Lookup {
    Explicit(SearchQuery),
    Automatic(SearchQuery),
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

pub(super) fn plan(turns: &[ChatTurnInput], current: &str) -> Option<Lookup> {
    let (latest, history) = turns.split_last()?;
    if latest.role != "user" {
        return None;
    }
    let user = current.trim();
    let command = search_command(user);
    if matches!(command, SearchCommand::Suppressed) {
        return None;
    }
    let detailed_location = contains_detailed_location(user);
    if asks_about_chat(user) {
        // Do not let clause splitting turn half of an address into a search term.
        if detailed_location {
            return None;
        }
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
            make_query(&target, platform, platform.is_some(), false).map(Lookup::Explicit)
        });
    }
    let command = command.target();
    let meme = clauses(user).rev().find_map(meme_subject);
    let coalesced_history = latest
        .content
        .trim_end()
        .strip_suffix(user)
        .unwrap_or_default();
    let prior: Vec<_> = std::iter::once(coalesced_history.trim_end())
        .chain(
            history
                .iter()
                .rev()
                .filter(|turn| turn.role == "user")
                .map(|turn| turn.content.as_str()),
        )
        .filter(|text| !text.is_empty())
        .take(6)
        .collect();
    let correction = corrected_subject(user).filter(|affirmed| {
        let rejected = user.split_once("不是").map(|(_, tail)| tail.trim());
        prior
            .iter()
            .find_map(|text| {
                search_command(text)
                    .target()
                    .and_then(subject)
                    .or_else(|| clauses(text).find_map(meme_subject))
            })
            .is_some_and(|previous| {
                mentions(&previous, affirmed)
                    || rejected.is_some_and(|target| mentions(target, &previous))
            })
    });
    if command.is_none() && meme.is_none() && correction.is_none() {
        if !latest.images.is_empty() || private_search_text(user) {
            return None;
        }
        let target = realtime_target(user).or_else(|| reference_target(user))?;
        return make_query(target, None, false, false).map(Lookup::Automatic);
    }

    if command.is_some_and(private_search_text)
        || (detailed_location && command.and_then(public_weather_place).is_none())
    {
        return None;
    }
    let correcting = correction.is_some();
    let direct = correction
        .or_else(|| command.and_then(subject))
        .or(meme.clone());
    let quoted = || {
        latest
            .reply_quotes
            .as_deref()?
            .iter()
            .rev()
            .find_map(|quote| {
                (matches!(
                    quote.source,
                    ReplyQuoteSource::User | ReplyQuoteSource::Assistant
                ) && quote.after_bytes as usize >= coalesced_history.len())
                .then(|| context_subject(&quote.text))
                .flatten()
        })
    };
    let inherited = || {
        let mut referring_to_meme = command.is_some_and(refers_to_meme);
        clauses(user)
            .rev()
            .skip(1)
            .chain(prior.iter().copied())
            .find_map(|text| {
                let previous_command = search_command(text).target();
                let target = previous_command
                    .and_then(subject)
                    .or_else(|| clauses(text).rev().find_map(meme_subject))
                    .or_else(|| realtime_target(text).and_then(subject))
                    .or_else(|| referring_to_meme.then(|| context_subject(text)).flatten());
                referring_to_meme |= previous_command.is_some_and(refers_to_meme);
                target.map(|target| (target, Some(text)))
            })
    };
    let Some((target, previous)) = direct
        .or_else(quoted)
        .map(|target| (target, None))
        .or_else(|| latest.images.is_empty().then(inherited).flatten())
    else {
        return latest.images.is_empty().then_some(Lookup::MissingSubject);
    };
    let command_clause = clauses(user)
        .rev()
        .find(|clause| search_command(clause).target().is_some());
    let platform = command_clause
        .and_then(find_platform)
        .or_else(|| previous.and_then(find_platform));
    let fresh = command_clause.is_some_and(|clause| {
        ["再搜", "重新搜", "再查", "search again", "double-check"]
            .iter()
            .any(|word| clause.to_ascii_lowercase().contains(word))
    });
    let strict = meme.is_some()
        || platform.is_some()
        || correcting
        || previous.is_some_and(|text| clauses(text).any(|clause| meme_subject(clause).is_some()))
        || (compact_topic(&target) && realtime_target(&target).is_none());
    let mut query = make_query(&target, platform, strict, fresh || correcting)?;
    if query.exact_subject.is_some() && previous.is_some() {
        if let Some(clue) = correction_clue(user) {
            query.keywords = sanitize_search_query(&format!("{} {clue}", query.keywords));
        }
    }
    Some(Lookup::Explicit(query))
}

#[cfg(test)]
pub(crate) fn query_for_live_test(turns: &[ChatTurnInput]) -> Option<SearchQuery> {
    match plan(turns, &turns.last()?.content)? {
        Lookup::Explicit(query) | Lookup::Automatic(query) => Some(query),
        Lookup::MissingSubject => None,
    }
}

pub(super) fn from_directive(
    raw: &str,
    current: &str,
    turns: &[ChatTurnInput],
    memory: &DialogueContext,
) -> Option<Lookup> {
    if [raw, current]
        .iter()
        .any(|text| private_search_text(text) || contains_detailed_location(text))
        || raw.chars().count() > 140
        || clauses(raw).count() != 1
    {
        return None;
    }
    let platform = find_platform(raw);
    let target = subject(raw)?;
    let recent = turns
        .iter()
        .rev()
        .filter(|turn| turn.role == "user")
        .take(6);
    let memory_sources = memory.observations.iter().chain(&memory.earlier_user_words);
    if let Some(place) = public_weather_place(&target) {
        // Authorize the verified public slot, never the sentence or memory it came from.
        let sources = std::iter::once(current)
            .chain(recent.map(|turn| turn.content.as_str()))
            .chain(memory_sources.map(String::as_str));
        if !(weather_question(current) || is_weather_followup(current, turns, &place))
            || !sources
                .filter(|source| {
                    !private_search_text(source) && !contains_detailed_location(source)
                })
                .flat_map(clauses)
                .any(|source| names_place(source, &place))
        {
            return None;
        }
    } else {
        let lower = target.to_ascii_lowercase();
        if asks_for_weather(&target)
            || !asks_for_public_fact(current)
            || target.ends_with(['吗', '呢', '啊', '呀'])
            || matches!(target.as_str(), "下雨" | "雨天" | "rain")
            || strip_prefix(&lower, &["我", "你", "宝宝", "今天我", "刚才我", "i ", "i'm ", "my ", "you ", "your "])
                .is_some()
        {
            return None;
        }
        let exact = mentions(current, &target);
        let entity = release_entity(&target).or_else(|| news_entity(&target));
        let from_current = entity.is_some_and(|entity| mentions(current, entity));
        let from_prior_search = recent.clone().skip(1).any(|turn| {
            if private_search_text(&turn.content) || contains_detailed_location(&turn.content) {
                return false;
            }
            search_command(&turn.content)
                .target()
                .or_else(|| realtime_target(&turn.content))
                .or_else(|| {
                    clauses(&turn.content).find_map(|clause| {
                        let topic = context_subject(clause)?;
                        (refers_to_meme(current) && topic.eq_ignore_ascii_case(&target))
                            .then_some(clause)
                    })
                })
                .filter(|source| {
                    !private_search_text(source) && !contains_detailed_location(source)
                })
                .is_some_and(|source| mentions(source, entity.unwrap_or(&target)))
        });
        let from_public_reference = entity.is_some_and(|entity| {
            recent
                .skip(1)
                .map(|turn| turn.content.as_str())
                .chain(memory_sources.map(String::as_str))
                .filter(|source| {
                    !private_search_text(source) && !contains_detailed_location(source)
                })
                .any(|source| identifies_public_entity(source, entity))
        });
        if !(exact || from_current || from_prior_search || from_public_reference) {
            return None;
        }
    }
    let strict = platform.is_some()
        || meme_subject(current).is_some()
        || (compact_topic(&target) && realtime_target(&target).is_none());
    make_query(&target, platform, strict, false).map(Lookup::Automatic)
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
    let weather = platform
        .is_none()
        .then(|| public_weather_place(target))
        .flatten();
    let (keywords, strict) = if let Some(place) = weather {
        // Store only the public location in the shared search query and cache.
        let keywords = if place.is_ascii() {
            format!("weather in {place}")
        } else {
            format!("{place} 天气")
        };
        (keywords, false)
    } else {
        if contains_detailed_location(target) || (platform.is_none() && asks_for_weather(target)) {
            return None;
        }
        let strict = strict && !is_international_news(target);
        let keywords = if strict {
            sanitize_search_query(target)
        } else {
            clean_fallback_search_query(target)
        };
        (keywords, strict)
    };
    (keywords.chars().count() >= 2).then(|| SearchQuery {
        exact_subject: strict.then(|| keywords.clone()),
        keywords,
        platform,
        refresh,
    })
}

fn find_platform(text: &str) -> Option<SocialPlatform> {
    PLATFORM_NAMES.iter().find_map(|(platform, names)| {
        names
            .iter()
            .any(|name| mentions(text, name))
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

pub(super) fn lookup_suppressed(current: &str) -> bool {
    matches!(search_command(current), SearchCommand::Suppressed)
}

fn search_command(text: &str) -> SearchCommand<'_> {
    for clause in clauses(text).rev() {
        let lower = clause.to_ascii_lowercase();
        let request = strip_prefix(&lower, &["请你", "请", "先", "你", "please "])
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
        let mut request = lower.as_str();
        while let Some(rest) = strip_prefix(
            request,
            &[
                "你能不能",
                "能不能",
                "你能",
                "能否",
                "可以",
                "麻烦你",
                "麻烦",
                "请你",
                "你帮我",
                "你给我",
                "你去",
                "你再",
                "帮我",
                "给我",
                "请",
                "先",
                "去",
                "到",
                "上网",
                "联网",
                "网上",
                "上",
                "please ",
                "can you ",
                "could you ",
                "would you ",
            ],
        )
        .or_else(|| {
            PLATFORM_NAMES
                .iter()
                .flat_map(|(_, names)| *names)
                .find_map(|name| request.strip_prefix('在').unwrap_or(request).strip_prefix(name))
        }) {
            request = rest.trim_start();
        }
        let Some(after) = SEARCH_VERBS.iter().find_map(|&verb| {
            let after = request.strip_prefix(verb)?;
            (!verb.is_ascii() || !after.starts_with(|ch: char| ch.is_ascii_alphanumeric()))
                .then_some(after.trim_start())
        }) else {
            continue;
        };
        if [
            "框", "功能", "按钮", "栏", "记录", "页面", "逻辑", "算法", "引擎", "过", "错了", "到",
            "起来", "不到", "不出", "出来", "了", "的", "is ", "was ", "results ",
        ]
        .iter()
        .any(|prefix| after.starts_with(prefix))
        {
            continue;
        }
        return SearchCommand::Request(&clause[lower.len() - after.len()..]);
    }
    SearchCommand::Absent
}

fn strip_prefix<'a>(text: &'a str, prefixes: &[&str]) -> Option<&'a str> {
    prefixes.iter().find_map(|prefix| text.strip_prefix(prefix))
}

fn strip_suffix<'a>(text: &'a str, suffixes: &[&str]) -> Option<&'a str> {
    suffixes.iter().find_map(|suffix| text.strip_suffix(suffix))
}

fn meme_subject(text: &str) -> Option<String> {
    if search_command(text).target().is_some() {
        return None;
    }
    let text = text.trim().trim_end_matches(['吗', '呢', '呀', '啊']);
    let lower = text.to_ascii_lowercase();
    let chinese = strip_suffix(
        text,
        &[
            "到底是什么梗",
            "是什么梗",
            "是啥梗",
            "什么梗",
            "啥梗",
            "梗的出处",
            "梗的来源",
            "梗出处",
            "这个梗出自哪里",
            "这个梗是哪里来的",
        ],
    );
    let english = strip_prefix(
        &lower,
        &[
            "what is the origin of ",
            "what's the origin of ",
            "where did ",
            "what is the ",
            "what's the ",
        ],
    )
    .and_then(|rest| {
        let start = lower.len() - rest.len();
        let topic = strip_suffix(rest, &[" meme come from", " meme"])?;
        Some(&text[start..start + topic.len()])
    });
    let topic = chinese.or(english)?;
    let subject = subject(topic)?;
    (subject.chars().count() <= 48
        && ![
            "这是",
            "那是",
            "这是个",
            "那是个",
            "这又是",
            "那又是",
            "这句是",
            "那句是",
            "这个是",
            "那个是",
            "我觉得",
            "你说的",
        ]
        .contains(&subject.as_str())
        && !contains_detailed_location(&subject))
    .then_some(subject)
}

fn refers_to_meme(text: &str) -> bool {
    let lower = text
        .trim()
        .trim_end_matches(['吗', '呢', '呀', '啊', '？', '?', '。'])
        .to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "这是什么梗"
            | "这是啥梗"
            | "这啥梗"
            | "这个梗"
            | "那个梗"
            | "这句是什么梗"
            | "这个梗出自哪里"
            | "this meme"
            | "that meme"
            | "what is this meme"
            | "what meme is this"
            | "where did this meme come from"
    )
}

fn corrected_subject(text: &str) -> Option<String> {
    let after = strip_prefix(text.trim(), &["我说的是", "我指的是"])?;
    let (affirmed, _) = after.split_once("不是")?;
    context_subject(affirmed)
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
        (compact_topic(clue) && !private_search_text(clue) && !contains_detailed_location(clue))
            .then_some(clue)
    })
}

fn private_search_text(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "住址",
        "家庭地址",
        "我住在",
        "我的地址",
        "我的手机号",
        "我的电话号码",
        "身份证号",
        "密码",
        "门禁编号",
        "聊天记录",
        "我跟你说过",
        "私密",
        "保密",
        "代号",
        "my address",
        "home address",
        "street address",
        "my password",
        "my phone number",
        "my api key",
        "our chat history",
        "private conversation",
        "private project",
        "access_token=",
        "api_key=",
        "password=",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
        || text.chars().any(char::is_control)
        || text.contains("[[")
        || text.contains("［［")
        || text.contains("【【")
        || text.split_whitespace().any(|word| {
            word.contains("sk-") && word.len() >= 20
                || word.contains('@') && word.split_once('@').is_some_and(|(local, domain)| {
                    !local.is_empty() && domain.contains('.')
                })
        })
        || text
            .split(|ch: char| !ch.is_ascii_digit() && !matches!(ch, '０'..='９'))
            .any(|digits| digits.chars().count() >= 7)
}

fn context_subject(text: &str) -> Option<String> {
    let first = clauses(text).next()?;
    if !compact_topic(first)
        || contains_detailed_location(text)
        || [
            "宝宝",
            "今天",
            "刚刚",
            "我",
            "你",
            "他",
            "她",
            "再来",
            "帮我",
            "看一下",
            "拜托",
            "i ",
            "my ",
            "you ",
        ]
        .iter()
        .any(|prefix| first.to_ascii_lowercase().starts_with(prefix))
        || ["好烦", "好累", "哈哈", "烦死了", "还不错"]
            .iter()
            .any(|suffix| first.ends_with(suffix))
    {
        return None;
    }
    subject(first)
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
    if private_search_text(raw) {
        return None;
    }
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
    if !asks_for_weather(raw) {
        tail = tail.trim_end_matches(['吗', '么']).trim_end();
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

fn realtime_target(text: &str) -> Option<&str> {
    let text = text.trim().trim_end_matches(['?', '？', '。']).trim_end();
    if text.chars().count() > 140 || clauses(text).count() != 1 || private_search_text(text) {
        return None;
    }
    (has_known_weather_place(text)
        || release_entity(text).is_some()
        || news_entity(text).is_some()
        || market_query(text)
        || matches!(
            text,
            "微博热搜榜" | "今日微博热搜" | "今天微博热搜" | "微博热搜有哪些"
        ))
    .then_some(text)
}

fn reference_target(text: &str) -> Option<&str> {
    let text = text.trim().trim_end_matches(['?', '？', '。']);
    let lower = text.to_ascii_lowercase();
    let after = strip_prefix(&lower, &["萌娘百科", "维基百科", "wikipedia"])?;
    if !after.starts_with(|ch: char| ch.is_whitespace() || matches!(ch, ':' | '：')) {
        return None;
    }
    let topic = text[text.len() - after.len()..]
        .trim_start_matches(|ch: char| ch.is_whitespace() || matches!(ch, ':' | '：'));
    let named = if topic.is_ascii() {
        named_technical_subject(topic)
    } else {
        context_subject(topic).is_some()
    };
    (named && !contains_detailed_location(text)).then_some(text)
}

fn is_registry_subject(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    ["github ", "pypi ", "npm ", "crates.io "]
        .iter()
        .any(|prefix| {
            lower.strip_prefix(prefix).is_some_and(|name| {
                !name.is_empty()
                    && name.bytes().all(|b| {
                        b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'/' | b'@')
                    })
                    && (*prefix != "github "
                        || name.split_once('/').is_some_and(|(owner, repo)| {
                            !owner.is_empty() && !repo.is_empty() && !repo.contains('/')
                        }))
            })
        })
}

fn named_technical_subject(text: &str) -> bool {
    is_registry_subject(text)
        || (text.split_whitespace().count() <= 3
            && !text.is_empty()
            && text.split_whitespace().all(|word| {
                word.starts_with(|ch: char| ch.is_ascii_uppercase() || ch.is_ascii_digit())
                    && word.bytes().all(|b| {
                        b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+')
                    })
            }))
}

fn release_entity(text: &str) -> Option<&str> {
    let text = text
        .trim()
        .trim_end_matches(['?', '？', '。', '.'])
        .trim_end();
    let lower = text.to_ascii_lowercase();
    let zh = strip_suffix(
        text,
        &[
            "是什么版本",
            "是什么",
            "是多少",
            "多少",
            "是哪个",
            "什么时候发布",
        ],
    )
    .unwrap_or(text)
    .trim_end();
    let zh = strip_suffix(
        zh,
        &[
            "最新稳定版本",
            "最新正式版本",
            "最新稳定版",
            "最新正式版",
            "最新版本",
            "当前版本",
            "目前版本",
            "最新 release",
            "最新发布",
            "最新版",
            "最新更新",
        ],
    );
    let tail = strip_prefix(
        &lower,
        &["what is the ", "what's the ", "what is ", "what's "],
    )
    .unwrap_or(&lower);
    let english = strip_prefix(
        tail,
        &[
            "latest stable ",
            "latest ",
            "newest ",
            "current stable ",
            "current ",
        ],
    )
    .and_then(|rest| {
        let start = lower.len() - rest.len();
        let entity = strip_suffix(
            rest,
            &[
                " version and when was it released",
                " version",
                " release",
                " changelog",
            ],
        )?;
        Some(&text[start..start + entity.len()])
    })
    .or_else(|| {
        let entity = strip_suffix(
            &lower,
            &[
                " latest stable version",
                " latest version",
                " current version",
                " latest release",
            ],
        )?;
        Some(&text[..entity.len()])
    });
    zh.or(english)
        .map(str::trim)
        .filter(|entity| named_technical_subject(entity))
}

fn news_entity(text: &str) -> Option<&str> {
    let text = text.trim().trim_end_matches(['?', '？', '。']);
    let zh =
        strip_prefix(text, &["近期", "最近", "本周", "今天", "今日", "最新"]).and_then(|text| {
            let text = text.trim();
            let text = strip_prefix(text, &["外网", "海外", "国际", "全球"]).unwrap_or(text);
            strip_suffix(text.trim(), &["热点新闻", "新闻", "头条", "资讯"])
        });
    let lower = text.to_ascii_lowercase();
    let english = strip_prefix(
        &lower,
        &[
            "latest news about ",
            "recent news about ",
            "latest news on ",
        ],
    )
    .map(|rest| &text[lower.len() - rest.len()..])
    .or_else(|| {
        let prefix = strip_suffix(&lower, &[" latest news", " recent news"])?;
        Some(&text[..prefix.len()])
    });
    zh.or(english)
        .map(str::trim)
        .filter(|entity| named_technical_subject(entity))
}

fn market_query(text: &str) -> bool {
    let text = strip_prefix(text, &["今天", "今日", "最新", "现在"])
        .unwrap_or(text)
        .trim();
    if let Some(pair) = strip_suffix(text, &["汇率是多少", "汇率多少", "汇率", " exchange rate"])
    {
        return ["兑", " to ", "/"]
            .iter()
            .find_map(|separator| pair.split_once(separator))
            .and_then(|(from, to)| Some((currency_code(from.trim())?, currency_code(to.trim())?)))
            .is_some_and(|(from, to)| from != to);
    }
    let Some(ticker) = strip_suffix(text, &["股价是多少", "股价多少", "股价", " stock price"])
    else {
        return false;
    };
    let ticker = ticker.trim().trim_start_matches('$');
    let (market, ticker) = ticker.split_once(':').unwrap_or(("", ticker));
    matches!(market, "" | "NASDAQ" | "NYSE")
        && (2..=5).contains(&ticker.len())
        && ticker.bytes().all(|ch| ch.is_ascii_uppercase())
}

fn mentions(text: &str, term: &str) -> bool {
    let source = text.to_ascii_lowercase();
    let term = term.to_ascii_lowercase();
    let identifier = |ch: char| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-');
    source.match_indices(&term).any(|(offset, span)| {
        (!span.starts_with(identifier) || !source[..offset].ends_with(identifier))
            && (!span.ends_with(identifier)
                || !source[offset + span.len()..].starts_with(identifier))
    })
}

fn names_place(text: &str, place: &str) -> bool {
    let text = text.trim();
    if text.eq_ignore_ascii_case(place)
        || public_weather_place(text).is_some_and(|name| name.eq_ignore_ascii_case(place))
        || (asks_for_weather(text) && mentions(text, place) && place.is_ascii())
    {
        return true;
    }
    let lower = text.to_ascii_lowercase();
    let place = place.to_ascii_lowercase();
    lower.match_indices(&place).any(|(offset, _)| {
        let before = lower[..offset].trim_end();
        let after = lower[(offset + place.len())..].trim_start();
        let from_request = weather_question(text)
            && ["今天", "明天", "后天", "周末", "附近", "那边", "这边"]
                .iter()
                .any(|cue| after.starts_with(cue));
        from_request
            || [
                "在",
                "到",
                "去",
                "来自",
                "城市是",
                "位置是",
                "in",
                "to",
                "from",
            ]
            .iter()
            .any(|prefix| before.ends_with(prefix))
                && (after.is_empty()
                    || after.starts_with(['。', '，', '！', '.', ',', '!', '市'])
                    || ["旅行", "旅游", "出差", "工作", "生活", "留学", "玩"]
                        .iter()
                        .any(|word| after.starts_with(word)))
    })
}

fn weather_question(text: &str) -> bool {
    if public_weather_place(text).is_some()
        || search_command(text).target().is_some_and(asks_for_weather)
    {
        return true;
    }
    let lower = text
        .trim()
        .trim_end_matches(['?', '？', '。', '呀', '啊', '吧'])
        .to_ascii_lowercase();
    [
        "天气怎么样",
        "天气如何",
        "会不会下雨",
        "会下雨吗",
        "下雨吗",
        "淋不淋雨",
        "会不会淋湿",
        "要带伞吗",
        "要不要带伞",
        "需要带伞吗",
        "气温多少",
        "天气冷不冷",
    ]
    .iter()
    .any(|suffix| lower.ends_with(suffix))
        || matches!(
            lower.as_str(),
            "天气" | "今天天气" | "明天天气" | "这里的天气" | "这边天气"
        )
        || strip_prefix(
            &lower,
            &[
                "what's the weather",
                "what is the weather",
                "how's the weather",
                "how is the weather",
                "will it rain",
                "can you check the weather",
                "could you check the forecast",
                "should i bring an umbrella",
                "do i need an umbrella",
            ],
        )
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
}

fn identifies_public_entity(source: &str, entity: &str) -> bool {
    let familiar = [
        "Rust",
        "Python",
        "Flutter",
        "Dart",
        "GitHub",
        "OpenAI",
        "Anthropic",
        "Linux",
        "Windows",
        "Android",
        "Google",
        "Apple",
        "Microsoft",
        "Nintendo",
        "NASA",
    ];
    mentions(source, entity)
        && (familiar
            .iter()
            .any(|item| entity.eq_ignore_ascii_case(item))
            || (is_registry_subject(entity)
                && ["开源", "公开", "open source", "public package"]
                    .iter()
                    .any(|cue| source.to_ascii_lowercase().contains(cue))))
}

fn is_weather_followup(text: &str, turns: &[ChatTurnInput], place: &str) -> bool {
    let text = text.trim().trim_end_matches(['?', '？']);
    matches!(
        text,
        "明天呢" | "那明天呢" | "后天呢" | "今晚呢" | "what about tomorrow" | "and tomorrow"
    ) && turns
        .iter()
        .rev()
        .filter(|turn| turn.role == "user")
        .nth(1)
        .and_then(|turn| public_weather_place(&turn.content))
        .is_some_and(|name| name.eq_ignore_ascii_case(place))
}

fn asks_for_public_fact(text: &str) -> bool {
    if search_command(text).target().is_some()
        || realtime_target(text).is_some()
        || refers_to_meme(text)
        || clauses(text).any(|clause| meme_subject(clause).is_some())
    {
        return true;
    }
    let text = text.trim();
    let question = text.ends_with(['?', '？']) || text.ends_with(['吗', '呢']);
    let lower = text.to_ascii_lowercase();
    (question
        && [
            "多少",
            "哪一",
            "什么时候",
            "怎么样",
            "是什么",
            "什么意思",
            "哪里",
            "什么版本",
            "出处",
        ]
        .iter()
        .any(|cue| text.contains(cue)))
        || strip_prefix(
            &lower,
            &[
                "what ", "what's ", "which ", "who ", "when ", "where ", "how ",
            ],
        )
        .is_some_and(|_| question)
}

#[cfg(test)]
mod tests {
    use super::{plan as plan_current, *};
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

    fn plan(turns: &[ChatTurnInput]) -> Option<Lookup> {
        plan_current(turns, &turns.last()?.content)
    }

    fn query(turns: &[ChatTurnInput]) -> SearchQuery {
        let Some(Lookup::Explicit(query) | Lookup::Automatic(query)) = plan(turns) else {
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
            file_path: None,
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
            assert!(lookup_suppressed(text), "{text}");
        }
        let resumed = [turn("user", "别搜旧消息，搜八股鱼")];
        assert_eq!(query(&resumed).keywords, "八股鱼");
        assert!(!lookup_suppressed(&resumed[0].content));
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
        let Some(Lookup::Automatic(planned)) = from_directive(
            "最近AI新闻",
            "最近AI新闻怎么样？",
            &[],
            &DialogueContext::default(),
        ) else {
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

    #[test]
    fn casual_mentions_never_take_the_fast_path() {
        for text in [
            "你还会主动关心我天气呀 宝宝",
            "今天下雨好烦",
            "今天下雨",
            "今天北京下雨",
            "这啥梗啊哈哈哈",
            "这个梗是什么哈哈",
            "这是什么梗？哈哈哈",
            "今天股价把我看笑了",
            "汇率这东西真烦",
            "今天热搜又把我看累了",
            "我觉得美元兑日元汇率好离谱",
            "最新版本折腾得我好累",
            "你查资料很快嘛",
            "搜到一个好好笑的视频",
            "Search is useful.",
            "I love this meme",
            "New York weather makes me sleepy",
            "Wikipedia is handy",
            "维基百科真好用",
            "weather in My Heart",
            "那个烦人的城市天气",
        ] {
            assert!(plan(&[turn("user", text)]).is_none(), "{text}");
        }

        let packed = [turn("user", "去搜八股鱼\n今天下雨好烦")];
        assert!(plan_current(&packed, "今天下雨好烦").is_none());
        let packed = [turn("user", "不用搜\n搜一下八股鱼")];
        assert_eq!(query_for_live_test(&packed).unwrap().keywords, "八股鱼");
        assert!(lookup_suppressed("不用搜"));
        assert!(!lookup_suppressed("搜一下八股鱼"));
        assert_eq!(
            query(&[turn("user", "你能帮我查一下八股鱼吗？")]).keywords,
            "八股鱼"
        );
    }

    #[test]
    fn realtime_fast_path_requires_a_public_location_or_named_slot() {
        for (text, keyword) in [
            ("今天北京天气怎么样？", "北京"),
            ("东京明天会下雨吗？", "东京"),
            ("New York weather today", "New York"),
            ("美元兑日元汇率是多少？", "美元兑日元"),
            ("现在AAPL股价多少？", "AAPL"),
            ("今日微博热搜", "微博"),
        ] {
            let turns = [turn("user", text)];
            let Some(Lookup::Automatic(planned)) = plan(&turns) else {
                panic!("expected automatic lookup for {text}");
            };
            assert!(planned.keywords.contains(keyword));
        }
        let coarse = query(&[turn("user", "无锡惠山区新街家园18号未来24小时天气")]);
        assert_eq!(coarse.keywords, "无锡惠山区 天气");
        for query in [
            "这里的天气",
            "天气怎么样",
            "今天下雨吗？",
            "股价多少？",
            "今天热搜",
            "汇率是多少？",
            "今天的美元汇率",
            "我美元兑日元汇率",
            "府前路15号天气",
        ] {
            assert!(plan(&[turn("user", query)]).is_none(), "{query}");
        }
    }

    #[test]
    fn directive_uses_city_slots_from_user_turns_or_retrieved_evidence() {
        let current = "我这边明天会不会下雨？";
        let turns = [
            turn("user", "这周我在东京出差。"),
            turn("assistant", "路上小心。"),
            turn("user", current),
        ];
        let empty = DialogueContext::default();
        let Some(Lookup::Automatic(query)) =
            from_directive("东京 明天天气", current, &turns, &empty)
        else {
            panic!("expected a Tokyo lookup from earlier dialogue")
        };
        assert_eq!(query.keywords, "东京 天气");
        assert!(from_directive("札幌天气", current, &turns, &empty).is_none());

        let current = "明天出门需要带伞吗？";
        let memory = DialogueContext {
            observations: vec!["用户现在在杭州。".into()],
            impression: "你是住在巴黎的虚构角色。".into(),
            ..Default::default()
        };
        let Some(Lookup::Automatic(query)) = from_directive("杭州降水概率", current, &[], &memory)
        else {
            panic!("expected a Hangzhou lookup from retrieved evidence")
        };
        assert_eq!(query.keywords, "杭州 天气");
        assert!(from_directive("巴黎天气", current, &[], &memory).is_none());
        assert!(from_directive("杭州天气", "今天下雨好烦", &[], &memory).is_none());
        assert!(from_directive("杭州天气", "你还会主动关心我天气", &[], &memory).is_none());
        assert!(from_directive("杭州天气", "我明晚出去会不会淋湿？", &[], &memory).is_some());

        let turns = [turn("user", "东京天气怎么样？"), turn("user", "那明天呢？")];
        assert!(from_directive("东京天气", "那明天呢？", &turns, &memory).is_some());
        assert!(from_directive("杭州天气", "那明天呢？", &turns, &memory).is_none());
    }

    #[test]
    fn directive_can_recover_a_public_entity_without_sending_its_source_sentence() {
        let current = "现在稳定版是多少？";
        let turns = [turn("user", "我正在学 Flutter。"), turn("user", current)];
        let memory = DialogueContext {
            observations: vec!["用户在研究开源库 PyPI requests。".into()],
            ..Default::default()
        };
        let Some(Lookup::Automatic(query)) =
            from_directive("Flutter latest version", current, &turns, &memory)
        else {
            panic!("expected to use the public software name")
        };
        assert!(query.keywords.starts_with("Flutter latest version"));
        assert!(from_directive("PyPI requests 最新版本", current, &turns, &memory).is_some());
        assert!(from_directive("Lutter latest version", current, &turns, &memory).is_none());
        assert!(from_directive("Flutter latest version", "最近挺好", &turns, &memory).is_none());

        let current = "这是什么梗？";
        let turns = [turn("user", "八股鱼"), turn("user", current)];
        let Some(Lookup::Automatic(query)) = from_directive("八股鱼", current, &turns, &memory)
        else {
            panic!("expected the recent meme subject")
        };
        assert_eq!(query.exact_subject.as_deref(), Some("八股鱼"));
    }

    #[test]
    fn privacy_checks_precede_extraction_and_never_promote_private_context() {
        let memory = DialogueContext {
            observations: vec![
                "私密住址在巴黎街道18号。".into(),
                "我的密码，东京。".into(),
                "用户公司内部项目 GitHub team/internal。".into(),
                "用户喜欢《东京喰种》这部漫画。".into(),
            ],
            ..Default::default()
        };
        for (directive, current) in [
            ("巴黎天气", "明天会下雨吗？"),
            ("东京天气", "明天会下雨吗？"),
            ("上海中山路18号 天气", "上海天气怎么样？"),
            ("上海天气", "上海中山路18号附近明天下雨吗？"),
            (
                "weather in 10 Downing Street",
                "What is the weather in London?",
            ),
            (
                "London weather, 51.5033 -0.1276",
                "What is the weather in London?",
            ),
            (
                "London weather\nmy address",
                "What is the weather in London?",
            ),
            (
                "London weather, my password",
                "What is the weather in London?",
            ),
            (
                "London weather",
                "What is the weather near my address in London?",
            ),
            ("GitHub team/internal latest release", "现在稳定版是多少？"),
            ("secret@example.com", "secret@example.com 是什么？"),
            ("13812345678", "13812345678 是什么？"),
            ("今天下雨好烦", "今天下雨好烦"),
        ] {
            assert!(
                from_directive(directive, current, &[], &memory).is_none(),
                "{directive}"
            );
        }
        for text in [
            "搜我的手机号",
            "搜索 secret@example.com",
            "查一下中山路18号",
            "搜 10 Downing Street",
            "查 51.5033, -0.1276",
            "搜索坐标51.5033 -0.1276附近景点",
            "查一下这里天气",
            "查一下这里下雨吗？",
            "还记得我们聊过什么吗？上网搜 51.5033, -0.1276",
        ] {
            assert!(plan(&[turn("user", text)]).is_none(), "{text}");
        }
    }
}
