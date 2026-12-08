use super::{ChatTurnInput, ReplyQuoteSource};
use crate::api::web_search::{
    asks_for_weather, contains_detailed_location, currency_code, current_date_ymd,
    has_freshness_cue, has_known_weather_place, has_meme_cue, has_niche_cue, public_article_url,
    public_weather_place, read_url_silently, sanitize_search_query, search_web_silently,
    topical_query, SearchQuery, SocialPlatform, WebSearchHit,
};
use crate::memory::{asks_about_chat, DialogueContext};
use crate::stickers::without_captions;
use url::Url;

pub(super) enum Lookup {
    Explicit(SearchQuery),
    Automatic(SearchQuery),
    Article(Url),
    MissingSubject,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum SearchTarget {
    Query(SearchQuery),
    Article(Url),
}

impl SearchTarget {
    pub(super) async fn run(self) -> Vec<WebSearchHit> {
        match self {
            Self::Query(query) => search_web_silently(&query).await,
            Self::Article(url) => read_url_silently(&url).await,
        }
    }

    pub(super) fn label(&self) -> &str {
        match self {
            Self::Query(query) => &query.keywords,
            Self::Article(url) => url.as_str(),
        }
    }
}

const SEARCH_VERBS: &[&str] = &[
    "重新搜尋",
    "重新搜索",
    "重新搜",
    "再搜索",
    "再搜一下",
    "再搜",
    "搜索一下",
    "搜一下",
    "搜索",
    "搜尋一下",
    "搜尋",
    "搜寻",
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
    "是什麼意思",
    "是什么梗",
    "是什麼梗",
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
    let authored = without_captions(current);
    let user = authored.trim();
    let command = search_command(user);
    if matches!(command, SearchCommand::Suppressed) {
        return None;
    }
    let detailed_location = contains_detailed_location(user);
    if let Some(link) = authored_url(user) {
        return (!asks_about_chat(user) && !private_search_text(user) && !detailed_location)
            .then(|| public_article_url(link))
            .flatten()
            .map(Lookup::Article);
    }
    if user.contains("://") {
        return None;
    }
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
    let quote_floor = latest
        .content
        .trim_end()
        .strip_suffix(current.trim_end())
        .map_or_else(
            || latest.content.rfind(user).unwrap_or(latest.content.len()),
            str::len,
        );
    let latest_literal = without_captions(&latest.content);
    let coalesced_history = latest_literal
        .trim_end()
        .strip_suffix(user)
        .unwrap_or_default();
    let history_literals: Vec<_> = history
        .iter()
        .rev()
        .filter(|turn| turn.role == "user")
        .map(|turn| without_captions(&turn.content))
        .collect();
    let prior: Vec<_> = std::iter::once(coalesced_history.trim_end())
        .chain(history_literals.iter().map(|text| text.as_ref()))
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
        return realtime_target(user)
            .or_else(|| reference_target(user))
            .and_then(|target| make_query(target, None, false, false))
            .or_else(|| discovery_query(user))
            .map(Lookup::Automatic);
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
                ) && quote.after_bytes as usize >= quote_floor)
                    .then(|| context_subject(&without_captions(&quote.text)))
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
    if meme.is_some() || refers_to_meme(user) || command.is_some_and(refers_to_meme) {
        let query_text = format!("{}是什么梗", query.keywords);
        // The exact phrasing stays a title anchor; generic cues only select sources.
        if previous.is_none() {
            query.keywords = sanitize_search_query(&query_text);
        }
    }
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
        Lookup::Article(_) | Lookup::MissingSubject => None,
    }
}

pub(super) fn from_directive(
    raw: &str,
    current: &str,
    turns: &[ChatTurnInput],
    memory: &DialogueContext,
) -> Option<Lookup> {
    let authored = without_captions(current);
    let current = authored.trim();
    let clean_raw = without_captions(raw);
    let raw = clean_raw.trim();
    if current.is_empty()
        || lookup_suppressed(current)
        || current.contains("://")
        || raw.contains("://")
        || [raw, current].iter().any(|text| {
            asks_about_chat(text)
                || private_search_text(text)
                || private_model_search_text(text)
                || contains_detailed_location(text)
        })
        || raw.chars().any(char::is_control)
        || raw.chars().count() > 140
        || clauses(raw).count() != 1
    {
        return None;
    }
    let platform = find_platform(raw);
    let target = subject(raw)?;
    let recent: Vec<_> = turns
        .iter()
        .rev()
        .filter(|turn| turn.role == "user")
        .take(6)
        .map(|turn| without_captions(&turn.content))
        .collect();
    let memory_sources: Vec<_> = memory
        .observations
        .iter()
        .chain(&memory.earlier_user_words)
        .map(|source| without_captions(source))
        .collect();
    let entity = public_query_entity(&target);
    let meme = has_meme_cue(current) || has_meme_cue(raw) || refers_to_meme(current);
    let niche = has_niche_cue(current) || has_niche_cue(raw) || mechanics_question(current);
    if let Some(place) = public_weather_place(&target) {
        // Authorize the verified public slot, never the sentence or memory it came from.
        let sources = std::iter::once(current)
            .chain(recent.iter().map(|text| text.as_ref()))
            .chain(memory_sources.iter().map(|text| text.as_ref()));
        if !(weather_question(current) || is_weather_followup(current, turns, &place))
            || !sources
                .filter(|source| {
                    !asks_about_chat(source)
                        && !private_search_text(source)
                        && !contains_detailed_location(source)
                })
                .flat_map(clauses)
                .any(|source| names_place(source, &place))
        {
            return None;
        }
    } else {
        let lower = target.to_ascii_lowercase();
        let public_context =
            asks_for_public_fact(current) || public_entity_mention(current, entity, meme || niche);
        if asks_for_weather(&target)
            || !public_context
            || target.ends_with(['吗', '呢', '啊', '呀'])
            || matches!(target.as_str(), "下雨" | "雨天" | "rain")
            || strip_prefix(
                &lower,
                &[
                    "我",
                    "你",
                    "宝宝",
                    "今天我",
                    "刚才我",
                    "i ",
                    "i'm ",
                    "my ",
                    "you ",
                    "your ",
                ],
            )
            .is_some()
        {
            return None;
        }
        let from_current = mentions(current, &target) || mentions(current, entity);
        let from_prior_search = recent
            .iter()
            .filter(|text| text.trim() != current)
            .any(|text| {
                if asks_about_chat(text)
                    || private_search_text(text)
                    || contains_detailed_location(text)
                {
                    return false;
                }
                search_command(text)
                    .target()
                    .or_else(|| realtime_target(text))
                    .or_else(|| {
                        clauses(text).find_map(|clause| {
                            let topic = context_subject(clause)?;
                            (refers_to_meme(current) && topic.eq_ignore_ascii_case(entity))
                                .then_some(clause)
                        })
                    })
                    .filter(|source| {
                        !private_search_text(source) && !contains_detailed_location(source)
                    })
                    .is_some_and(|source| mentions(source, entity))
            });
        let technical = release_entity(&target).or_else(|| news_entity(&target));
        let from_public_reference = technical.is_some_and(|entity| {
            recent
                .iter()
                .map(|text| text.as_ref())
                .chain(memory_sources.iter().map(|text| text.as_ref()))
                .filter(|source| {
                    !asks_about_chat(source)
                        && !private_search_text(source)
                        && !contains_detailed_location(source)
                })
                .any(|source| identifies_public_entity(source, entity))
        });
        if !(from_current || from_prior_search || from_public_reference) {
            return None;
        }
    }
    let strict = platform.is_some()
        || (!meme
            && !niche
            && compact_topic(&target)
            && realtime_target(&target).is_none()
            && !topical_query(&target));
    let topical = !asks_for_weather(&target) && (topical_query(current) || topical_query(&target));
    let query_text = if topical
        && !has_freshness_cue(&target)
        && !has_meme_cue(&target)
        && has_freshness_cue(current)
    {
        format!(
            "{target} {}",
            if current.is_ascii() {
                "latest news"
            } else {
                "近期 新闻"
            }
        )
    } else {
        target.clone()
    };
    let mut query = make_query(&query_text, platform, strict && !topical, false)?;
    if (meme || niche) && platform.is_none() && !topical && !asks_for_weather(&target) {
        query.exact_subject = Some(entity.to_owned());
        let cue = if meme { "网络梗 来源" } else { "Wiki" };
        if !has_meme_cue(&query.keywords) && !has_niche_cue(&query.keywords) {
            query.keywords = sanitize_search_query(&format!("{} {cue}", query.keywords));
        }
    }
    Some(Lookup::Automatic(query))
}

/// A pasted HTTP(S) token is handled before search command parsing. A rejected
/// token must never turn into text sent to a search engine.
fn authored_url(text: &str) -> Option<&str> {
    let lower = text.to_ascii_lowercase();
    let offset = ["https://", "http://"]
        .iter()
        .filter_map(|scheme| lower.find(scheme))
        .min()?;
    let tail = &text[offset..];
    let end = tail
        .find(|ch: char| {
            ch.is_whitespace()
                || matches!(
                    ch,
                    '<' | '>'
                        | '"'
                        | '\''
                        | '`'
                        | '“'
                        | '”'
                        | '‘'
                        | '’'
                        | '「'
                        | '」'
                        | '《'
                        | '》'
                        | '，'
                        | '。'
                        | '！'
                        | '？'
                        | '；'
                        | '、'
                        | '（'
                        | '）'
                )
        })
        .unwrap_or(tail.len());
    let mut link = tail[..end].trim_end_matches(['.', ',', ';', '!', '?']);
    for (open, close) in [('(', ')'), ('[', ']')] {
        while link.ends_with(close) && link.matches(close).count() > link.matches(open).count() {
            link = link.strip_suffix(close).expect("trailing punctuation");
        }
    }
    Some(link)
}

fn public_query_entity(target: &str) -> &str {
    if let Some(entity) = release_entity(target).or_else(|| news_entity(target)) {
        return entity;
    }
    let mut core = target;
    const QUALIFIERS: &[&str] = &[
        " 网络新梗",
        " 网络梗",
        " 梗",
        "网络梗",
        "梗来源",
        "梗起源",
        "梗出处",
        " 来源",
        " 出处",
        " 起源",
        "是什么意思",
        "游戏机制",
        "隐藏机制",
        " 设定",
        " 角色原型",
        " 触发条件",
        " 解谜",
        " 攻略",
        " 官宣",
        " 发布",
        " 最新消息",
        " 更新",
        " 新闻",
        " wiki.gg",
        " fandom",
        " wiki",
        " walkthrough",
        " puzzle guide",
        " puzzle solution",
        " game mechanics",
        " mechanics",
        " hidden mechanics",
        " meme origin",
        " meme",
        " origin",
        " meaning",
        " lore",
        " release date",
        " announcement",
        " update",
    ];
    loop {
        let lower = core.to_ascii_lowercase();
        let shorter = QUALIFIERS
            .iter()
            .filter_map(|suffix| lower.strip_suffix(suffix))
            .min_by_key(|prefix| prefix.len())
            .map(|prefix| core[..prefix.len()].trim());
        match shorter {
            Some(next) if next.chars().count() >= 2 => core = next,
            _ => break,
        }
    }
    core
}

fn quoted_topic(text: &str) -> Option<&str> {
    [('《', '》'), ('「', '」'), ('“', '”'), ('"', '"')]
        .into_iter()
        .find_map(|(open, close)| {
            let name = text.split_once(open)?.1.split_once(close)?.0.trim();
            ((2..=55).contains(&name.chars().count()) && !private_search_text(name)).then_some(name)
        })
}

fn public_entity_mention(text: &str, entity: &str, domain_cue: bool) -> bool {
    if !mentions(text, entity) {
        return false;
    }
    let named_reference = quoted_topic(text)
        .is_some_and(|named| named.eq_ignore_ascii_case(entity))
        || named_technical_subject(entity);
    (has_freshness_cue(text) && topical_query(text))
        || named_reference
            && (domain_cue
                || [
                    "最近刷到",
                    "刚刷到",
                    "最近在玩",
                    "网上都在说",
                    "都在刷",
                    "听说",
                    "heard about",
                    "just saw",
                    "everyone is talking about",
                ]
                .into_iter()
                .any(|cue| text.to_ascii_lowercase().contains(cue)))
}

fn mechanics_question(text: &str) -> bool {
    [
        "怎么触发",
        "如何触发",
        "在哪里解锁",
        "怎么解锁",
        "隐藏机制",
        "隱藏機制",
        "角色原型",
        "道具怎么拿",
        "how do you unlock",
        "how to trigger",
    ]
    .into_iter()
    .any(|cue| text.to_ascii_lowercase().contains(cue))
}

fn discovery_query(text: &str) -> Option<SearchQuery> {
    let text = text
        .trim_end_matches(['?', '？', '啊', '呀', '吗', '呢', '。'])
        .trim();
    if clauses(text).count() != 1 || text.chars().count() > 100 || contains_detailed_location(text)
    {
        return None;
    }
    let named = quoted_topic(text);
    if let Some(topic) = named {
        if has_meme_cue(text) || mechanics_question(text) || has_niche_cue(text) {
            let terms = if has_meme_cue(text) {
                format!("{topic} 网络梗 来源")
            } else {
                let specifics = text
                    .split_once(['》', '」', '”', '"'])
                    .map_or("", |(_, rest)| {
                        // For ASCII quotes the first delimiter may be the opening quote.
                        rest.strip_prefix(topic)
                            .and_then(|tail| tail.strip_prefix('"'))
                            .unwrap_or(rest)
                    });
                format!("{topic} {} Wiki", specifics.trim_start_matches('的').trim())
            };
            return make_query(&terms, None, false, false).map(|mut query| {
                query.exact_subject = Some(topic.into());
                query
            });
        }
    }
    if !has_freshness_cue(text) || !topical_query(text) {
        return None;
    }
    let head = strip_prefix(
        text,
        &[
            "今天", "今日", "刚刚", "剛剛", "近期", "最近", "本周", "今年", "最新",
        ],
    )
    .unwrap_or(text)
    .trim_start_matches(['的', ' ']);
    if head.starts_with(['我', '你', '咱', '他', '她', '这', '那'])
        || ["好烦", "好累", "看累了", "哈哈", "笑死", "累死", "好离谱"]
            .iter()
            .any(|filler| head.contains(filler))
    {
        return None;
    }
    // An event or named subject is required, even in a headline-style fragment.
    let events = [
        "发布会",
        "發表會",
        "热搜",
        "熱搜",
        "热点",
        "新聞",
        "新闻",
        "头条",
        "翻车",
        "翻車",
        "官宣",
        "发布",
        "更新",
        "上线",
        "上市",
        "比赛",
        "政策",
    ];
    let entity = events
        .into_iter()
        .filter_map(|event| head.split_once(event).map(|(left, _)| left))
        .min_by_key(|left| left.len())
        .unwrap_or_default()
        .trim();
    (entity.chars().count() >= 2 || named.is_some())
        .then(|| make_query(text, None, false, false))
        .flatten()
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
        let strict = strict && !topical_query(target);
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
    matches!(
        search_command(&without_captions(current)),
        SearchCommand::Suppressed
    )
}

fn search_command(text: &str) -> SearchCommand<'_> {
    for clause in clauses(text).rev() {
        let lower = clause.to_ascii_lowercase();
        let request = strip_prefix(&lower, &["请你", "请", "先", "你", "please "])
            .unwrap_or(&lower)
            .trim_start();
        if [
            "别搜",
            "別搜",
            "别再搜",
            "別再搜",
            "不要再搜",
            "不必搜",
            "不用搜",
            "不需要搜",
            "不要搜",
            "禁止搜索",
            "别查",
            "別查",
            "不用查",
            "不要查",
            "别联网",
            "別連網",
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
                .find_map(|name| {
                    request
                        .strip_prefix('在')
                        .unwrap_or(request)
                        .strip_prefix(name)
                })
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
            "到底是什麼梗",
            "是什么梗",
            "是什麼梗",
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
    let stripped = subject(topic)?;
    let subject = strip_prefix(
        &stripped,
        &[
            "最近火起来的",
            "最近流行的",
            "最近很火的",
            "网上很火的",
            "网上流行的",
            "最近爆火的",
            "最近爆紅的",
            "最近爆红的",
            "最近瘋傳的",
            "最近疯传的",
            "最近说的",
            "網上流行的",
        ],
    )
    .unwrap_or(&stripped)
    .trim()
    .to_owned();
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
            | "這是什麼梗"
            | "這是啥梗"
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
    if ![
        "搜错",
        "查错",
        "再搜",
        "重新查",
        "search again",
        "wrong result",
        "double-check",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
    {
        return None;
    }
    clauses(text).find_map(|part| {
        let lower = part.to_ascii_lowercase();
        let prefix = [
            "这是",
            "它是",
            "线索是",
            "关键词是",
            "说的是",
            "context:",
            "clue:",
            "keyword:",
            "it's from ",
        ]
        .iter()
        .find(|prefix| lower.starts_with(**prefix))?;
        let clue = part[prefix.len()..].trim();
        let clue = ["那一套", "那一类", "那种", "那个", "的梗"]
            .iter()
            .find_map(|suffix| clue.strip_suffix(suffix))
            .unwrap_or(clue)
            .trim();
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
        "聊天紀錄",
        "我跟你说过",
        "我跟你說過",
        "私密",
        "保密",
        "我的秘密",
        "我们之间",
        "我們之間",
        "公司内部",
        "公司內部",
        "尚未公开",
        "未公开",
        "未公開",
        "代号",
        "my address",
        "home address",
        "street address",
        "my password",
        "my phone number",
        "my api key",
        "our chat history",
        "our private chat",
        "private chat",
        "private conversation",
        "private project",
        "access_token=",
        "api_key=",
        "password=",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
        || text
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\r' | '\n' | '\t'))
        || text.contains("[[")
        || text.contains("［［")
        || text.contains("【【")
        || text.split_whitespace().any(|word| {
            word.contains("sk-") && word.len() >= 20
                || word.contains('@')
                    && word
                        .split_once('@')
                        .is_some_and(|(local, domain)| !local.is_empty() && domain.contains('.'))
        })
        || text
            .split(|ch: char| !ch.is_ascii_digit() && !matches!(ch, '０'..='９'))
            .any(|digits| digits.chars().count() >= 7)
}

fn private_model_search_text(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "我家",
        "家庭地址",
        "我朋友",
        "我同事",
        "我同学",
        "我家人",
        "我的账号",
        "我公司",
        "我家附近",
        "那个人的手机号",
        "私下说",
        "只告诉你",
        "只告訴你",
        "不想让别人知道",
        "my friend",
        "my co-worker",
        "my coworker",
        "my classmate",
        "my family",
        "my account",
    ]
    .iter()
    .any(|cue| lower.contains(cue))
}

fn context_subject(text: &str) -> Option<String> {
    let first = clauses(text).next()?;
    if !compact_topic(first)
        || contains_detailed_location(text)
        || [
            "宝宝",
            "寶寶",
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
        "那句話",
        "这是什么",
        "这个是什么",
        "那个是什么",
        "是什么",
        "是啥",
        "梗",
        "这是什么梗",
        "這是什麼梗",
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
        "你知道嗎",
        "知道吗",
        "有没有消息",
        "了没",
        "怎么样了",
        "怎么回事",
        "有什么进展",
        "是什么版本",
        "是什么",
        "帮我搜索",
        "帮我查一下",
        "帮我查",
        "搜索一下",
        "搜一下",
        "查一下",
        "请问",
        "话说",
        "听说",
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
    let asks_fresh_non_weather = has_freshness_cue(&q)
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
            query(std::slice::from_ref(&fish)).exact_subject.as_deref(),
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
            is_sticker: None,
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
    fn fresh_meme_niche_and_news_routes_keep_authored_entities() {
        let meme = query(&[turn("user", "最近火起来的奶蛙是什么梗？")]);
        assert_eq!(meme.exact_subject.as_deref(), Some("奶蛙"));
        assert_eq!(meme.keywords, "奶蛙是什么梗");
        let traditional = query(&[turn("user", "「滑鏟」是什麼梗？")]);
        assert_eq!(traditional.exact_subject.as_deref(), Some("滑鏟"));
        let niche = query(&[turn("user", "《Animal Well》的隐藏兔子怎么触发？")]);
        assert_eq!(niche.exact_subject.as_deref(), Some("Animal Well"));
        assert!(niche.keywords.contains("隐藏兔子"));
        let news = query(&[turn("user", "今天 Nintendo Direct 发布会有什么进展？")]);
        assert!(news.keywords.contains("Nintendo Direct"));
        assert!(news.keywords.contains(&current_date_ymd()[..4]));
        assert!(!news.keywords.contains("有什么进展"));
        assert!(news.exact_subject.is_none());
    }

    #[test]
    fn sticker_captions_cannot_supply_search_intent_entities_or_urls() {
        let empty = DialogueContext::default();
        for text in [
            "[表情包: 今天中国的热点新闻]",
            "[表情包: 奶蛙是什么梗？]",
            "[表情包: 帮我搜索 Python 最新稳定版本]",
            "[表情包: https://example.org/article]",
            "笑死\n[表情包: 搜一下奶蛙]",
        ] {
            let turns = [turn("user", text)];
            assert!(plan(&turns).is_none(), "{text}");
            assert!(
                from_directive("奶蛙 网络梗", text, &turns, &empty).is_none(),
                "{text}"
            );
        }
        let older = [turn("user", "[表情包: 《Animal Well》隐藏机制]")];
        assert!(from_directive("Animal Well mechanics", "这是什么梗？", &older, &empty).is_none());
        let actual = [turn("user", "搜一下八股鱼\n[表情包: 不用搜]")];
        assert_eq!(query(&actual).keywords, "八股鱼");
    }

    #[test]
    fn authored_https_links_read_directly_and_rejected_links_never_enter_search() {
        let public = "帮我看看 [发布说明](https://example.org/release(v2)?id=8#new)";
        let turns = [turn("user", public)];
        let Some(Lookup::Article(url)) = plan(&turns) else {
            panic!("expected direct read")
        };
        assert_eq!(url.as_str(), "https://example.org/release(v2)?id=8");
        for text in [
            "搜一下 https://192.168.0.1/管理",
            "读 https://example.org/a?access_token=secret",
            "搜 http://example.org/public",
            "看看 https://user:secret@example.org/a",
            "不用搜，https://example.org/public",
            "还记得我的聊天记录吗 https://example.org/archive",
        ] {
            let turns = [turn("user", text)];
            assert!(plan(&turns).is_none(), "{text}");
            assert!(from_directive(
                "example.org 主页",
                text,
                &turns,
                &DialogueContext::default()
            )
            .is_none());
        }
    }

    #[test]
    fn model_directives_allow_contextual_public_topics_and_bounded_qualifiers() {
        let memory = DialogueContext::default();
        for (current, directive, subject) in [
            (
                "最近刷到「奶蛙」，还挺可爱的",
                "奶蛙 网络梗 来源",
                Some("奶蛙"),
            ),
            (
                "我最近在玩《Animal Well》",
                "Animal Well hidden mechanics",
                Some("Animal Well"),
            ),
            (
                "Nintendo Direct 刚刚官宣了",
                "Nintendo Direct announcement",
                None,
            ),
        ] {
            let Some(Lookup::Automatic(result)) = from_directive(directive, current, &[], &memory)
            else {
                panic!("expected an authorized public topic: {directive}")
            };
            assert_eq!(result.exact_subject.as_deref(), subject);
        }
        for (current, directive) in [
            (
                "我最近在玩《Animal Well》",
                "Animal Well sequel secret developer",
            ),
            ("我最近在玩《Animal Well》", "Hollow Knight lore"),
            ("不要搜，我最近在玩《Animal Well》", "Animal Well wiki"),
            ("你还记得我们之前聊的《Animal Well》吗", "Animal Well wiki"),
            ("你还记得我们之前聊的巴黎吗", "巴黎天气"),
            ("你听过这个说法吗？", "https://example.org/a"),
            ("我朋友叫顾宁，今年最近在做什么？", "顾宁 近期新闻"),
        ] {
            assert!(
                from_directive(directive, current, &[], &memory).is_none(),
                "{current}: {directive}"
            );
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
