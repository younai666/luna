use super::*;

#[derive(Debug, PartialEq, Eq)]
pub(in crate::api::chat_completion) enum ToolDecision {
    Run(SearchTarget),
    Blocked(&'static str),
}

/// Tracks whether `memory_search` ran in an earlier tool round of the same turn,
/// enabling safe public-city weather grounding while preventing private L2 quote
/// spans or personal details from leaking verbatim into external web queries.
#[flutter_rust_bridge::frb(ignore)]
#[derive(Clone, Debug, Default)]
pub(in crate::api::chat_completion) struct MemoryTaintContext {
    pub tainted: bool,
    pub memory_lines: Vec<String>,
}

/// Per-turn allowlist of top-level public URLs returned by `web_search` or
/// `web_trends`, exposed to the model solely as opaque handles (`"web:1"`).
/// Links embedded inside `read_url` bodies are never registered here.
#[flutter_rust_bridge::frb(ignore)]
#[derive(Clone, Debug, Default)]
pub(in crate::api::chat_completion) struct DiscoveredRefs {
    urls: Vec<Url>,
}

impl DiscoveredRefs {
    const MAX_REFS: usize = 32;

    pub(in crate::api::chat_completion) fn register_hits(
        &mut self,
        hits: &[WebSearchHit],
    ) -> Vec<Option<String>> {
        hits.iter()
            .map(|hit| {
                let url = public_article_url(&hit.url)?;
                if let Some(pos) = self.urls.iter().position(|u| u == &url) {
                    return Some(format!("web:{}", pos + 1));
                }
                if self.urls.len() >= Self::MAX_REFS {
                    return None;
                }
                self.urls.push(url);
                Some(format!("web:{}", self.urls.len()))
            })
            .collect()
    }

    pub(in crate::api::chat_completion) fn resolve(&self, ref_id: &str) -> Option<Url> {
        let num = ref_id.trim().strip_prefix("web:")?.parse::<usize>().ok()?;
        let idx = num.checked_sub(1)?;
        let url = self.urls.get(idx)?;
        public_article_url(url.as_str())
    }
}

/// Fast-path preflight for native-tool sessions: only run zero-RTT lookups for
/// pasted public HTTPS links and empty-subject search prompts; leave text
/// queries (including mixed memory turns) to native tools guarded by
/// `MemoryTaintContext` so the model can freely combine recall and web lookup.
pub(in crate::api::chat_completion) fn plan_preflight_for_tools(
    turns: &[ChatTurnInput],
    current: &str,
) -> Option<NativeLookup> {
    let lookup = plan(turns, current);
    let authored = without_captions(current);
    if !lookup_suppressed(&authored) && references_chat_memory(&authored) && weather_question(&authored)
        && normalize_turns(turns).last().is_some_and(has_human_text)
    {
        return Some(NativeLookup::WeatherFromMemory);
    }
    match lookup? {
        article @ Lookup::Article(_) => Some(NativeLookup::Public(article)),
        missing @ Lookup::MissingSubject => Some(NativeLookup::Public(missing)),
        Lookup::Explicit(_) | Lookup::Automatic(_) => None,
    }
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
            // Block verbatim private quote span overlap (>=6 CJK or >=10 ASCII chars)
            // that was not already authored by the user in the current turn.
            let win = if s_norm.is_ascii() && q_norm.is_ascii() {
                10
            } else {
                6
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
pub(in crate::api::chat_completion) fn from_web_search_tool(
    args: &serde_json::Value,
    current: &str,
    turns: &[ChatTurnInput],
    memory: &DialogueContext,
) -> ToolDecision {
    from_web_search_tool_with_taint(args, current, turns, memory, &MemoryTaintContext::default())
}

pub(in crate::api::chat_completion) fn from_web_search_tool_with_taint(
    args: &serde_json::Value,
    current: &str,
    turns: &[ChatTurnInput],
    memory: &DialogueContext,
    taint: &MemoryTaintContext,
) -> ToolDecision {
    let authored = without_captions(current);
    let current = authored.trim();
    if current.is_empty() {
        return ToolDecision::Blocked("需要用户原话中的公开查询主题。");
    }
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
        || references_chat_memory(raw_query)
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
            "github" => Some(SocialPlatform::GitHub),
            "v2ex" => Some(SocialPlatform::V2ex),
            "reddit" => Some(SocialPlatform::Reddit),
            _ => None,
        })
        .or_else(|| find_platform(raw_query));
    let raw_exact_subject = args
        .get("exact_subject")
        .and_then(serde_json::Value::as_str)
        .map(sanitize_search_query)
        .filter(|s| (2..=64).contains(&s.chars().count()));
    let exact_subject = raw_exact_subject.clone().filter(|s| {
        !private_search_text(s) && !contains_detailed_location(s) && !references_chat_memory(s)
    });
    let refresh = args
        .get("refresh")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);

    if category.as_deref() == Some("weather") || (platform.is_none() && asks_for_weather(raw_query)) {
        if contains_detailed_location(current) || private_search_text(current) {
            return ToolDecision::Blocked("不能使用包含详细地址或隐私信息的定位查询天气。");
        }
        let place = public_weather_place(raw_query).or_else(|| {
            if category.as_deref() != Some("weather")
                || contains_detailed_location(raw_query)
                || raw_query.contains("天气")
                || raw_query.to_ascii_lowercase().contains("weather")
            {
                return None;
            }
            let wrapped = if raw_query.is_ascii() {
                format!("weather in {raw_query}")
            } else {
                format!("{raw_query} 天气")
            };
            public_weather_place(&wrapped)
        });
        let Some(place) = place else {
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
        let aliases = crate::api::web_search::city_aliases(place_core);
        let matches_requested_place = |source: &str| {
            matches_place(source, &place)
                || (place_core != place && matches_place(source, place_core))
                || aliases.iter().any(|alias| matches_place(source, alias))
        };
        let memory_weather = references_chat_memory(current);
        let recent_sources = recent.iter().map(|text| text.as_ref());
        let recall_sources = memory_sources.iter().map(|text| text.as_ref());
        let sources: Vec<_> = std::iter::once(current)
            .chain(recent_sources.filter(|_| !memory_weather || round1_sources.is_empty()))
            .chain(recall_sources.filter(|_| !memory_weather || round1_sources.is_empty()))
            .chain(round1_sources.iter().map(String::as_str))
            .filter(|source| {
                !asks_about_chat(source)
                    && !private_search_text(source)
                    && !contains_detailed_location(source)
            })
            .flat_map(clauses)
            .collect();
        if !sources.iter().any(|source| matches_requested_place(source)) {
            return ToolDecision::Blocked("当前对话和记忆里没有提到该城市，请先确认对方想查哪座城市的天气。");
        }
        if memory_weather && !matches_requested_place(current)
            && sources.iter().any(|source| contains_other_weather_city(source, &place))
        {
            return ToolDecision::Blocked("提到了多座城市，请先确认对方想查哪座城市的天气。");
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
    if taint.tainted
        && (has_tainted_leak(raw_query, current, &taint.memory_lines)
            || raw_exact_subject
                .as_deref()
                .is_some_and(|s| has_tainted_leak(s, current, &taint.memory_lines)))
    {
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
        Some("market") if platform.is_none() => {
            let lower = keywords.to_ascii_lowercase();
            if !keywords.contains("股价")
                && !keywords.contains("汇率")
                && !keywords.contains("行情")
                && !lower.contains("stock")
                && !lower.contains("exchange rate")
            {
                keywords = sanitize_search_query(&format!(
                    "{keywords} {}",
                    if keywords.is_ascii() { "stock price" } else { "股价" }
                ));
            }
            final_exact = None;
        }
        _ => {}
    }

    if release.is_some() {
        final_exact = None;
    }
    // Models sometimes echo an entire multi-word prose query into `exact_subject`,
    // which over-filters valid hits on repository/web searches.
    if final_exact
        .as_deref()
        .is_some_and(|subj| is_prose_query(subj, platform))
    {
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

/// Authorize a native `read_url` tool call via either a user-supplied link or
/// an opaque `ref_id` (`"web:N"`) registered by `web_search`/`web_trends` this turn.
pub(in crate::api::chat_completion) fn from_read_url_tool_with_refs(
    args: &serde_json::Value,
    current: &str,
    turns: &[ChatTurnInput],
    discovered_refs: &DiscoveredRefs,
    max_chars: usize,
) -> ToolDecision {
    let authored = without_captions(current);
    let current_trimmed = authored.trim();
    if current_trimmed.is_empty() {
        return ToolDecision::Blocked("本轮没有可用的公开链接或引用编号。");
    }
    if lookup_suppressed(current_trimmed) {
        return ToolDecision::Blocked("用户明确要求本轮不联网搜索或读取网页。");
    }
    let mode = args
        .get("mode")
        .and_then(serde_json::Value::as_str)
        .map(ReadMode::from_str_name)
        .unwrap_or_default();
    let focus = args
        .get("focus")
        .and_then(serde_json::Value::as_str)
        .map(|s| s.trim().chars().filter(|c| !c.is_control()).take(80).collect::<String>())
        .filter(|s| {
            !s.is_empty()
                && !private_search_text(s)
                && !contains_detailed_location(s)
                && !references_chat_memory(s)
        });
    if let Some(ref_id) = args
        .get("ref_id")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let Some(url) = discovered_refs.resolve(ref_id) else {
            return ToolDecision::Blocked("该 ref_id 不在本轮搜索或热榜返回范围内。");
        };
        return ToolDecision::Run(SearchTarget::Read(ReadUrlRequest {
            url,
            mode,
            focus,
            max_chars,
        }));
    }
    match from_read_url_tool(args, current, turns) {
        ToolDecision::Run(SearchTarget::Article(url)) => {
            ToolDecision::Run(SearchTarget::Read(ReadUrlRequest {
                url,
                mode,
                focus,
                max_chars,
            }))
        }
        other => other,
    }
}

/// Authorize a native `web_trends` tool call (public hot lists & X trends).
pub(in crate::api::chat_completion) fn from_web_trends_tool(
    args: &serde_json::Value,
    current: &str,
) -> ToolDecision {
    let authored = without_captions(current);
    let current_trimmed = authored.trim();
    if current_trimmed.is_empty() {
        return ToolDecision::Blocked("本轮没有明确的公开热榜查询请求。");
    }
    if lookup_suppressed(current_trimmed) {
        return ToolDecision::Blocked("用户明确要求本轮不联网查询。");
    }
    let Some(source) = args
        .get("source")
        .and_then(serde_json::Value::as_str)
        .and_then(TrendsSource::from_str_name)
    else {
        return ToolDecision::Blocked("不支持的热榜来源，请使用枚举内规定的 source。");
    };
    let region = match args.get("region").and_then(serde_json::Value::as_str) {
        Some(raw) if source == TrendsSource::XTrends => {
            let trimmed = raw.trim();
            if trimmed.is_empty()
                || matches!(
                    trimmed.to_ascii_lowercase().as_str(),
                    "worldwide" | "global" | "all"
                )
            {
                None
            } else {
                let Some(slug) = normalize_region_slug(trimmed) else {
                    return ToolDecision::Blocked("region 仅支持合法地区 slug，如 japan、united-states。");
                };
                Some(slug)
            }
        }
        _ => None,
    };
    let limit = args
        .get("limit")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(15)
        .clamp(1, 25) as usize;
    ToolDecision::Run(SearchTarget::Trends(TrendsRequest {
        source,
        region,
        limit,
    }))
}

/// Authorize a native `read_url` tool call for any credential-free public HTTPS
/// URL (still SSRF-guarded by `public_article_url` + `PublicWebDns`).
pub(in crate::api::chat_completion) fn from_read_url_tool(
    args: &serde_json::Value,
    current: &str,
    _turns: &[ChatTurnInput],
) -> ToolDecision {
    let authored = without_captions(current);
    let current = authored.trim();
    if current.is_empty() {
        return ToolDecision::Blocked("本轮没有用户原话内容。");
    }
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
    ToolDecision::Run(SearchTarget::Article(parsed))
}
