use std::borrow::Cow;

use super::message_flow::{normalize_turns, BubbleKind, CanonicalTurn};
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
pub(super) enum ToolDecision {
    Run(SearchTarget),
    Blocked(&'static str),
}

/// Tracks whether `memory_search` ran in an earlier tool round of the same turn,
/// enabling safe public-city weather grounding while preventing private L2 quote
/// spans or personal details from leaking verbatim into external web queries.
#[flutter_rust_bridge::frb(ignore)]
#[derive(Clone, Debug, Default)]
pub(super) struct MemoryTaintContext {
    pub tainted: bool,
    pub memory_lines: Vec<String>,
}

/// Fast-path preflight for native-tool sessions: only run zero-RTT lookups for
/// explicit search commands and pasted public HTTPS links; let the model decide
/// naturally via native tools for everything else.
pub(super) fn plan_preflight_for_tools(turns: &[ChatTurnInput], current: &str) -> Option<Lookup> {
    match plan(turns, current)? {
        Lookup::Automatic(_) => None,
        explicit_or_article => Some(explicit_or_article),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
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
    "换个来源",
    "换个源",
    "重新查",
    "重新搜尋",
    "重新搜索",
    "重新搜",
    "再搜索",
    "再搜一下",
    "再搜",
    "搜索一下",
    "搜一下",
    "搜下",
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
    "查询一下",
    "查询",
    "查一下",
    "查下",
    "查查",
    "再查下",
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

fn human_turn_text(turn: &CanonicalTurn<'_>) -> Option<String> {
    if turn.wire_role != "user" {
        return None;
    }
    let parts: Vec<&str> = turn
        .bubbles
        .iter()
        .filter(|bubble| bubble.source.is_human_authored() && bubble.kind != BubbleKind::Recalled)
        .map(|bubble| bubble.pure_text.trim())
        .filter(|text| !text.is_empty())
        .collect();
    (!parts.is_empty()).then(|| parts.join("\n"))
}

fn recent_human_turn_texts<'a>(turns: &'a [CanonicalTurn<'a>], limit: usize) -> Vec<Cow<'a, str>> {
    turns
        .iter()
        .rev()
        .filter_map(human_turn_text)
        .take(limit)
        .map(|text| Cow::Owned(without_captions(&text).into_owned()))
        .collect()
}

fn is_weather_followup_canonical(text: &str, turns: &[CanonicalTurn<'_>], place: &str) -> bool {
    let text = text.trim().trim_end_matches(['?', '？']);
    matches!(
        text,
        "明天呢" | "那明天呢" | "后天呢" | "今晚呢" | "what about tomorrow" | "and tomorrow"
    ) && turns
        .iter()
        .rev()
        .filter_map(human_turn_text)
        .nth(1)
        .and_then(|text| public_weather_place(&text))
        .is_some_and(|name| name.eq_ignore_ascii_case(place))
}

pub(super) fn plan(turns: &[ChatTurnInput], current: &str) -> Option<Lookup> {
    let canonical = normalize_turns(turns);
    let (latest_c, history_c) = canonical.split_last()?;
    let (latest, _history) = turns.split_last()?;
    if latest_c.wire_role != "user" {
        return None;
    }
    if !latest_c.is_legacy
        && latest_c
            .bubbles
            .iter()
            .all(|bubble| !bubble.source.is_human_authored() || bubble.kind == BubbleKind::Recalled)
    {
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
    let latest_has_images = latest_c.has_wire_images();
    let (coalesced_history, current_quote_texts): (String, Vec<String>) = if latest_c.is_legacy {
        let quote_floor = latest
            .content
            .trim_end()
            .strip_suffix(current.trim_end())
            .map_or_else(
                || latest.content.rfind(user).unwrap_or(latest.content.len()),
                str::len,
            );
        let latest_literal = without_captions(&latest.content);
        let prior_in_turn = latest_literal
            .trim_end()
            .strip_suffix(user)
            .unwrap_or_default()
            .trim_end()
            .to_owned();
        let quotes = latest
            .reply_quotes
            .as_deref()
            .unwrap_or_default()
            .iter()
            .rev()
            .filter(|quote| {
                matches!(
                    quote.source,
                    ReplyQuoteSource::User | ReplyQuoteSource::Assistant
                ) && quote.after_bytes as usize >= quote_floor
            })
            .map(|quote| quote.text.clone())
            .collect();
        (prior_in_turn, quotes)
    } else {
        let human_bubbles: Vec<_> = latest_c
            .bubbles
            .iter()
            .filter(|b| b.source.is_human_authored() && b.kind != BubbleKind::Recalled)
            .collect();
        let has_current_flag = human_bubbles.iter().any(|b| b.is_current_turn);
        let (prior_bubbles, current_bubbles): (Vec<_>, Vec<_>) = if has_current_flag {
            human_bubbles.into_iter().partition(|b| !b.is_current_turn)
        } else {
            let mut split = human_bubbles.len();
            let mut matched = String::new();
            for idx in (0..human_bubbles.len()).rev() {
                let piece = human_bubbles[idx].pure_text.trim();
                if piece.is_empty() {
                    continue;
                }
                let candidate = if matched.is_empty() {
                    piece.to_owned()
                } else {
                    format!("{piece}\n{matched}")
                };
                if candidate == user {
                    matched = candidate;
                    split = idx;
                    break;
                }
                if user.ends_with(&candidate) {
                    matched = candidate;
                    split = idx;
                } else {
                    break;
                }
            }
            if matched == user {
                (human_bubbles[..split].to_vec(), human_bubbles[split..].to_vec())
            } else if let Some((last_b, rest)) = human_bubbles.split_last() {
                (rest.to_vec(), vec![*last_b])
            } else {
                (Vec::new(), Vec::new())
            }
        };
        let prior_in_turn = prior_bubbles
            .iter()
            .map(|b| b.pure_text.trim())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        let quotes = current_bubbles
            .iter()
            .rev()
            .filter_map(|b| b.reply_quote.as_ref())
            .filter(|quote| {
                matches!(
                    quote.source,
                    ReplyQuoteSource::User | ReplyQuoteSource::Assistant
                )
            })
            .map(|quote| quote.text.as_ref().to_owned())
            .collect();
        (prior_in_turn, quotes)
    };
    let history_literals = recent_human_turn_texts(history_c, 6);
    let prior: Vec<_> = std::iter::once(coalesced_history.as_str())
        .chain(history_literals.iter().map(|text| text.as_ref()))
        .filter(|text| !text.is_empty())
        .take(6)
        .collect();
    let correction = corrected_subject(user).filter(|affirmed| {
        let rejected = user.split_once("不是").map(|(_, tail)| tail.trim());
        std::iter::once(user)
            .chain(prior.first().copied())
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
        if latest_has_images || private_search_text(user) {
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
    if let Some(raw) =
        command.filter(|raw| quoted_topic(raw).is_some() && find_platform(user).is_none())
    {
        if let Some(query) = discovery_query(raw) {
            return Some(Lookup::Explicit(query));
        }
    }
    let correcting = correction.is_some();
    let detail = command
        .map(str::trim)
        .filter(|text| matches!(*text, "价格" | "官网" | "发布日期" | "发售日期"));
    let direct = correction
        .or_else(|| command.filter(|_| detail.is_none()).and_then(subject))
        .or(meme.clone());
    let quoted = || {
        current_quote_texts
            .iter()
            .find_map(|text| context_subject(&without_captions(text)))
    };
    let inherited = || {
        let mut referring_to_meme = command.is_some_and(refers_to_meme);
        let clues = correction_clue(user).is_some();
        let current_clauses = clauses(user).rev().skip(1).map(|text| (text, clues));
        let history = prior
            .iter()
            .flat_map(|text| text.lines().rev())
            .map(|text| (text, false));
        for (text, is_clue) in current_clauses.chain(history) {
            let request = search_command(text);
            if matches!(request, SearchCommand::Suppressed) || private_search_text(text) {
                break;
            }
            let previous = request.target();
            let target = previous
                .and_then(subject)
                .or_else(|| clauses(text).rev().find_map(meme_subject))
                .or_else(|| realtime_target(text).and_then(subject))
                .or_else(|| referring_to_meme.then(|| context_subject(text)).flatten());
            if let Some(target) = target {
                return Some((target, Some(text)));
            }
            // Skip retry instructions and their clues, never a different conversation topic.
            if previous.is_none() && !referring_to_meme && !is_clue {
                break;
            }
            referring_to_meme |= previous.is_some_and(refers_to_meme);
        }
        None
    };
    let Some((target, previous)) = direct
        .or_else(quoted)
        .map(|target| (target, None))
        .or_else(|| (!latest_has_images).then(inherited).flatten())
    else {
        return (!latest_has_images).then_some(Lookup::MissingSubject);
    };
    let target = if let Some(detail) = detail {
        format!("{} {detail}", release_entity(&target).unwrap_or(&target))
    } else {
        target
    };
    let command_clause = clauses(user)
        .rev()
        .find(|clause| search_command(clause).target().is_some());
    let platform = command_clause
        .and_then(find_platform)
        .or_else(|| previous.and_then(find_platform));
    let fresh = command_clause.is_some_and(|clause| {
        ["再搜", "重新搜", "再查", "重新查", "仔细", "认真", "详细", "换个源", "换个来源", "search again", "double-check"]
            .iter()
            .any(|word| clause.to_ascii_lowercase().contains(word))
    });
    let strict = meme.is_some()
        || command.and_then(quoted_topic).is_some()
        || platform.is_some()
        || correcting
        || previous.is_some_and(|text| clauses(text).any(|clause| meme_subject(clause).is_some()))
        || (literal_name(&target) && realtime_target(&target).is_none());
    let refresh = fresh || correcting || previous.is_some() && command.is_some();
    let mut query = make_query(&target, platform, strict, refresh)?;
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
    let last = super::message_flow::turn_plain_text(turns.last()?);
    match plan(turns, &last)? {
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
    let canonical = normalize_turns(turns);
    let recent = recent_human_turn_texts(&canonical, 6);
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
        if !(weather_question(current) || is_weather_followup_canonical(current, &canonical, &place))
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
            && literal_name(&target)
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

fn extract_quote_spans(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for (open, close) in [('「', '」'), ('“', '”'), ('"', '"')] {
        let mut rest = text;
        while let Some(pos) = rest.find(open) {
            let after = &rest[pos + open.len_utf8()..];
            let Some(end) = after.find(close) else {
                break;
            };
            let span = after[..end].trim();
            if !span.is_empty() {
                out.push(span);
            }
            rest = &after[end + close.len_utf8()..];
        }
    }
    out
}

fn memory_line_body(line: &str) -> &str {
    let stripped = line.trim();
    let stripped = if let Some(idx) = stripped.find("] ") {
        &stripped[idx + 2..]
    } else {
        stripped
    };
    if let Some((_, tail)) = stripped.split_once(" · ") {
        tail.trim()
    } else {
        stripped.trim()
    }
}

fn normalize_for_taint(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace() && !c.is_ascii_punctuation() && !"，。！？；：、‘’“”「」『』（）【】［］·…—～".contains(*c))
        .flat_map(char::to_lowercase)
        .collect()
}

fn has_tainted_leak(query: &str, current_user: &str, memory_lines: &[String]) -> bool {
    let q_norm = normalize_for_taint(query);
    if q_norm.chars().count() < 2 {
        return false;
    }
    let cur_norm = normalize_for_taint(current_user);
    let q_chars: Vec<char> = q_norm.chars().collect();
    for line in memory_lines {
        let body = memory_line_body(line);
        let spans = extract_quote_spans(body);
        let candidates: Vec<&str> = if spans.is_empty() {
            vec![body]
        } else {
            spans
        };
        for span in candidates {
            // Check clause-bounded personal-detail markers (handles 2-char CJK
            // names/secrets like "我叫张三，住在幸福路" without bleeding across clauses).
            for part in span.split(['，', '。', '！', '？', '；', '：', '、', ',', '.', '!', '?', ';', ':', '\n', '·']) {
                let p_norm = normalize_for_taint(part);
                if p_norm.is_empty() {
                    continue;
                }
                for marker in ["我叫", "名叫", "全名", "真名", "姓名", "我是", "暗号", "秘密", "住址", "电话", "账号", "mynameis", "realname"] {
                    if let Some(idx) = p_norm.find(marker) {
                        let tail = &p_norm[idx + marker.len()..];
                        let tail = tail
                            .strip_prefix("叫做")
                            .or_else(|| tail.strip_prefix('是'))
                            .or_else(|| tail.strip_prefix('叫'))
                            .or_else(|| tail.strip_prefix('为'))
                            .or_else(|| tail.strip_prefix("is"))
                            .unwrap_or(tail);
                        let min_len = if tail.is_ascii() { 4 } else { 2 };
                        let token: String = tail.chars().take(min_len).collect();
                        if token.chars().count() >= min_len
                            && q_norm.contains(&token)
                            && !cur_norm.contains(&token)
                        {
                            return true;
                        }
                    }
                }
            }
            let s_norm = normalize_for_taint(span);
            if s_norm.is_empty() {
                continue;
            }
            // Block any verbatim private quote span overlap (>=4 CJK or >=6 ASCII chars)
            // that was not already authored by the user in the current turn.
            let win = if s_norm.is_ascii() && q_norm.is_ascii() {
                6
            } else {
                4
            };
            if q_chars.len() >= win {
                for chunk in q_chars.windows(win) {
                    let sub: String = chunk.iter().collect();
                    if s_norm.contains(&sub) && !cur_norm.contains(&sub) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// Authorize and normalize a native `web_search` tool call from the model.
/// Drops rigid keyword/punctuation gates while keeping the privacy firewall intact.
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn from_web_search_tool(
    args: &serde_json::Value,
    current: &str,
    turns: &[ChatTurnInput],
    memory: &DialogueContext,
) -> ToolDecision {
    from_web_search_tool_with_taint(args, current, turns, memory, &MemoryTaintContext::default())
}

pub(super) fn from_web_search_tool_with_taint(
    args: &serde_json::Value,
    current: &str,
    turns: &[ChatTurnInput],
    memory: &DialogueContext,
    taint: &MemoryTaintContext,
) -> ToolDecision {
    let authored = without_captions(current);
    let current = authored.trim();
    if lookup_suppressed(current) {
        return ToolDecision::Blocked("用户明确要求本轮不联网搜索。");
    }
    let raw_query = args
        .get("query")
        .and_then(serde_json::Value::as_str)
        .map(without_captions)
        .unwrap_or_default();
    let raw_query = raw_query.trim();
    if raw_query.is_empty()
        || raw_query.chars().count() > 140
        || raw_query.chars().any(char::is_control)
        || raw_query.contains("://")
    {
        return ToolDecision::Blocked("搜索词无效，请提供简洁的公开检索关键词。");
    }
    if private_search_text(raw_query)
        || contains_detailed_location(raw_query)
        || asks_about_chat(raw_query)
    {
        return ToolDecision::Blocked("搜索词包含隐私、详细地址或私人聊天内容，禁止发送到外部搜索引擎。");
    }

    let category = args
        .get("category")
        .and_then(serde_json::Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase());
    let platform = args
        .get("platform")
        .and_then(serde_json::Value::as_str)
        .and_then(|value| match value.trim().to_ascii_lowercase().as_str() {
            "bilibili" | "b站" => Some(SocialPlatform::Bilibili),
            "x" | "twitter" => Some(SocialPlatform::X),
            "douyin" | "抖音" => Some(SocialPlatform::Douyin),
            _ => None,
        })
        .or_else(|| find_platform(raw_query));
    let exact_subject = args
        .get("exact_subject")
        .and_then(serde_json::Value::as_str)
        .map(sanitize_search_query)
        .filter(|s| {
            (2..=64).contains(&s.chars().count())
                && !private_search_text(s)
                && !contains_detailed_location(s)
        });
    let refresh = args
        .get("refresh")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);

    if category.as_deref() == Some("weather") || (platform.is_none() && asks_for_weather(raw_query)) {
        if contains_detailed_location(current) || private_search_text(current) {
            return ToolDecision::Blocked("不能使用包含详细地址或隐私信息的定位查询天气。");
        }
        let Some(place) = public_weather_place(raw_query) else {
            return ToolDecision::Blocked("查询天气需要明确的公开城市或行政区名称。");
        };
        // Authorize the public city from user dialogue, non-private memory, or
        // Round-1 `memory_search` results (strictly normalized to `<city> 天气`).
        // Never from the character's fictional persona/impression.
        let canonical = normalize_turns(turns);
        let recent = recent_human_turn_texts(&canonical, 6);
        let memory_sources: Vec<_> = memory
            .observations
            .iter()
            .chain(&memory.earlier_user_words)
            .map(|source| without_captions(source))
            .collect();
        let round1_sources: Vec<String> = if taint.tainted {
            taint
                .memory_lines
                .iter()
                .flat_map(|line| {
                    let body = memory_line_body(line);
                    let spans = extract_quote_spans(body);
                    if spans.is_empty() {
                        vec![body.to_owned()]
                    } else {
                        spans.into_iter().map(str::to_owned).collect()
                    }
                })
                .filter(|span| !contains_detailed_location(span))
                .flat_map(|span| clauses(&span).map(str::to_owned).collect::<Vec<_>>())
                .collect()
        } else {
            Vec::new()
        };
        let place_core = place
            .strip_suffix('市')
            .filter(|base| base.chars().count() >= 2)
            .unwrap_or(place.as_str());
        let matches_place = |source: &str, target: &str| {
            names_place(source, target) || mentions(source, target)
        };
        let city_grounded = std::iter::once(current)
            .chain(recent.iter().map(|text| text.as_ref()))
            .chain(memory_sources.iter().map(|text| text.as_ref()))
            .chain(round1_sources.iter().map(String::as_str))
            .filter(|source| {
                !asks_about_chat(source)
                    && !private_search_text(source)
                    && !contains_detailed_location(source)
            })
            .flat_map(clauses)
            .any(|source| {
                matches_place(source, &place)
                    || (place_core != place && matches_place(source, place_core))
            });
        if !city_grounded {
            return ToolDecision::Blocked("当前对话和记忆里没有提到该城市，请先确认对方想查哪座城市的天气。");
        }
        let keywords = if place.is_ascii() {
            format!("weather in {place}")
        } else {
            format!("{place} 天气")
        };
        return ToolDecision::Run(SearchTarget::Query(SearchQuery {
            keywords,
            exact_subject: None,
            release: None,
            platform: None,
            refresh,
        }));
    }

    // Taint / Anti-Leak Guard: once `memory_search` has run in this turn, block
    // external non-weather queries that echo verbatim private L2 quote spans or
    // personal details returned from memory that were not in the user's message.
    if taint.tainted && has_tainted_leak(raw_query, current, &taint.memory_lines) {
        return ToolDecision::Blocked(
            "搜索词包含本轮本地记忆召回的私人原话或个人信息，禁止发送到外部搜索引擎。",
        );
    }

    let cleaned_base = sanitize_search_query(raw_query);
    if cleaned_base.chars().count() < 2 {
        return ToolDecision::Blocked("搜索词过短，请提供更明确的公开主题。");
    }

    let mut release = platform
        .is_none()
        .then(|| release_entity(&cleaned_base))
        .flatten()
        .map(|entity| crate::api::web_search::Release::new(entity, &cleaned_base));
    let mut keywords = cleaned_base.clone();
    let mut final_exact = exact_subject;

    match category.as_deref() {
        Some("release") if platform.is_none() => {
            if release.is_none() {
                let entity = final_exact
                    .as_deref()
                    .or_else(|| {
                        cleaned_base.split_whitespace().find(|token| {
                            let lower = token.to_ascii_lowercase();
                            token.chars().count() >= 2
                                && !matches!(
                                    lower.as_str(),
                                    "the" | "a" | "an" | "latest" | "new" | "current" | "version" | "release" | "最新" | "近期" | "新版" | "目前"
                                )
                        })
                    })
                    .unwrap_or(&cleaned_base);
                if entity.chars().count() >= 2 {
                    release = Some(crate::api::web_search::Release::new(entity, &cleaned_base));
                }
            }
            final_exact = None;
        }
        Some("paper") if platform.is_none() => {
            let lower = keywords.to_ascii_lowercase();
            if !keywords.contains("论文")
                && !keywords.contains("预印本")
                && !lower.contains("arxiv")
                && !lower.contains("paper")
                && !lower.contains("preprint")
            {
                keywords = sanitize_search_query(&format!(
                    "{keywords} {}",
                    if keywords.is_ascii() { "paper" } else { "论文" }
                ));
            }
        }
        Some("meme") if platform.is_none() => {
            let subject_anchor = final_exact.clone().unwrap_or_else(|| {
                public_query_entity(&cleaned_base).to_owned()
            });
            if subject_anchor.chars().count() >= 2 {
                final_exact = Some(subject_anchor);
            }
            if !has_meme_cue(&keywords) {
                keywords = sanitize_search_query(&format!("{keywords} 网络梗 来源"));
            }
        }
        Some("wiki") if platform.is_none() => {
            if !has_niche_cue(&keywords)
                && !keywords.contains("百科")
                && !keywords.to_ascii_lowercase().contains("wikipedia")
            {
                keywords = sanitize_search_query(&format!("{keywords} Wiki"));
            }
        }
        Some("news") if platform.is_none() => {
            if !has_freshness_cue(&keywords) && !topical_query(&keywords) {
                keywords = sanitize_search_query(&format!(
                    "{keywords} {}",
                    if keywords.is_ascii() {
                        "latest news"
                    } else {
                        "近期 新闻"
                    }
                ));
            }
            final_exact = None;
        }
        _ => {}
    }

    if release.is_some() {
        final_exact = None;
    }

    ToolDecision::Run(SearchTarget::Query(SearchQuery {
        keywords,
        exact_subject: final_exact,
        release,
        platform,
        refresh,
    }))
}

/// Authorize a native `read_url` tool call. Only public HTTPS URLs explicitly
/// provided in recent user turns are readable.
pub(super) fn from_read_url_tool(
    args: &serde_json::Value,
    current: &str,
    turns: &[ChatTurnInput],
) -> ToolDecision {
    let authored = without_captions(current);
    let current = authored.trim();
    if lookup_suppressed(current) {
        return ToolDecision::Blocked("用户明确要求本轮不联网搜索或读取网页。");
    }
    let raw_url = args
        .get("url")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    let Some(parsed) = public_article_url(raw_url) else {
        return ToolDecision::Blocked("仅支持读取不含凭据或私密参数的公开 HTTPS 链接。");
    };
    let normalize_for_match = |mut url: Url| {
        url.set_fragment(None);
        let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
        let path = url.path().trim_end_matches('/').to_owned();
        let query = url.query().unwrap_or_default().to_owned();
        (url.scheme().to_ascii_lowercase(), host, url.port_or_known_default(), path, query)
    };
    let target_key = normalize_for_match(parsed.clone());
    let canonical = normalize_turns(turns);
    let recent = recent_human_turn_texts(&canonical, 6);
    let user_provided = std::iter::once(current)
        .chain(recent.iter().map(|text| text.as_ref()))
        .any(|text| {
            let clean = without_captions(text);
            clean.split_whitespace().any(|token| {
                let trimmed = token.trim_matches(|ch: char| {
                    matches!(
                        ch,
                        '(' | ')' | '[' | ']' | '<' | '>' | '"' | '\'' | ',' | '，' | '。' | '；' | ';' | '!' | '！' | '？'
                    )
                });
                let Some(start) = trimmed.find("https://").or_else(|| trimmed.find("http://")) else {
                    return false;
                };
                public_article_url(&trimmed[start..])
                    .is_some_and(|candidate| normalize_for_match(candidate) == target_key)
            })
        });
    if !user_provided {
        return ToolDecision::Blocked("只能读取用户对话中实际提供的公开链接。");
    }
    ToolDecision::Run(SearchTarget::Article(parsed))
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
        if has_meme_cue(text)
            || mechanics_question(text)
            || has_niche_cue(text)
            || text.contains("怎么")
            || text.contains("如何")
        {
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

// Explanatory questions need concept matching, not a verbatim title.
fn literal_name(text: &str) -> bool {
    compact_topic(text)
        && text.split_whitespace().count() == 1
        && text.chars().count() <= 8
        && !has_freshness_cue(text)
        && ![
            "为什么",
            "怎么",
            "如何",
            "哪些",
            "有多",
            "多少",
            "何时",
            "多远",
            "区别",
            "原因",
            "原理",
            "悖论",
        ]
        .iter()
        .any(|cue| text.contains(cue))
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
    let release = platform
        .is_none()
        .then(|| release_entity(target))
        .flatten()
        .map(|entity| crate::api::web_search::Release::new(entity, target));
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
        let strict = strict && release.is_none() && !topical_query(target);
        let keywords = if strict {
            sanitize_search_query(target)
        } else {
            clean_fallback_search_query(target)
        };
        (keywords, strict)
    };
    (keywords.chars().count() >= 2).then(|| SearchQuery {
        release,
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
        let request = strip_prefix(&lower, &["算了", "请你", "请", "先", "你", "please "])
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
                "你再仔细",
                "再仔细",
                "仔细",
                "认真",
                "详细",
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
    if let Some((_, tail)) = text.rsplit_once("不是") {
        if let Some((_, affirmed)) = tail.split_once(['，', ',', '\n']) {
            return context_subject(affirmed.trim().strip_prefix('是')?);
        }
    }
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

mod subject;
use subject::{
    clean_fallback_search_query, compact_topic, context_subject, private_search_text, subject,
};
mod intent;
use intent::{realtime_target, reference_target, named_technical_subject, release_entity, news_entity, mentions, names_place, weather_question, identifies_public_entity, asks_for_public_fact};

#[cfg(test)]
mod tests;
