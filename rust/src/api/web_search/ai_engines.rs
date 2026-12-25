//! Keyless pure-HTTPS AI search & semantic fetch legs distilled from
//! `Agent-Reach` (Exa MCP) and `muse-xkit` (Exa MCP / Tavily keyless / You.com MCP).
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use url::Url;

use super::transport::{fetch_fixed_post, APP_UA, MAX_SEARCH_BODY_BYTES};
use super::{
    clean_snippet, is_domain, is_public_https, parsers, ranking, FailureKind, SearchQuery,
    SocialPlatform, WebSearchHit,
};

const EXA_MCP_URL: &str = "https://mcp.exa.ai/mcp";
const TAVILY_URL: &str = "https://api.tavily.com/search";
const YOU_MCP_URL: &str = "https://api.you.com/mcp/free";
const MIN_RETRY_HEADROOM: Duration = Duration::from_millis(1_100);

fn is_rate_limit_text(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "rate limit",
        "rate_limit",
        "too many requests",
        "quota exceeded",
        "credits exhausted",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
}

fn extract_mcp_text(body: &str) -> Result<String, FailureKind> {
    let mut last_payload = None;
    for line in body.lines() {
        if let Some(data) = line.strip_prefix("data:") {
            let trimmed = data.trim();
            if !trimmed.is_empty() && trimmed != "[DONE]" {
                last_payload = Some(trimmed);
            }
        }
    }
    let raw_json = last_payload.unwrap_or_else(|| body.trim());
    let msg: Value = serde_json::from_str(raw_json).map_err(|_| FailureKind::SoftError)?;
    if let Some(error) = msg.get("error") {
        let code = error["code"].as_i64().unwrap_or_default();
        let text = error["message"]
            .as_str()
            .unwrap_or_default();
        if code == 429 || is_rate_limit_text(text) {
            return Err(FailureKind::HardWall);
        }
        return Err(FailureKind::SoftError);
    }
    let result = &msg["result"];
    let text = result["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["type"].as_str() == Some("text"))
        .filter_map(|item| item["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    if result["isError"].as_bool() == Some(true) {
        if is_rate_limit_text(&text) {
            return Err(FailureKind::HardWall);
        }
        return Err(FailureKind::SoftError);
    }
    Ok(text)
}

async fn exa_rpc(
    payload: &Value,
    session_id: Option<&str>,
    deadline: Instant,
) -> Result<(Option<String>, String), FailureKind> {
    let mut headers = vec![
        ("User-Agent", APP_UA),
        ("Content-Type", "application/json"),
        ("Accept", "application/json, text/event-stream"),
    ];
    if let Some(sid) = session_id {
        headers.push(("Mcp-Session-Id", sid));
    }
    let body = serde_json::to_string(payload).map_err(|_| FailureKind::SoftError)?;
    let (status, resp_headers, text) =
        fetch_fixed_post(EXA_MCP_URL, Some(&body), &headers, deadline, MAX_SEARCH_BODY_BYTES)
            .await?;
    if matches!(status, 401 | 403 | 412 | 429 | 451) || is_rate_limit_text(&text) {
        return Err(FailureKind::HardWall);
    }
    if !(200..=299).contains(&status) {
        return Err(FailureKind::SoftError);
    }
    let sid = resp_headers
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    Ok((sid, text))
}

async fn exa_call_tool(
    tool: &str,
    arguments: Value,
    deadline: Instant,
) -> Result<String, FailureKind> {
    let call_payload = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/call",
        "params": {
            "name": tool,
            "arguments": arguments,
        }
    });
    // Try stateless call first for minimum RTT; fall back to initialize handshake if required.
    let direct = exa_rpc(&call_payload, None, deadline).await;
    match direct {
        Ok((_, body)) => {
            if let Ok(text) = extract_mcp_text(&body) {
                return Ok(text);
            }
        }
        Err(FailureKind::HardWall) => return Err(FailureKind::HardWall),
        Err(FailureKind::SoftError | FailureKind::SilentEmpty) => {}
    }
    if deadline.saturating_duration_since(Instant::now()) < MIN_RETRY_HEADROOM {
        return Err(FailureKind::SoftError);
    }
    let init = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-03-26",
            "capabilities": {},
            "clientInfo": { "name": "luna-search", "version": "1.0" }
        }
    });
    let (Some(sid), init_body) = exa_rpc(&init, None, deadline).await? else {
        return Err(FailureKind::SoftError);
    };
    if is_rate_limit_text(&init_body) {
        return Err(FailureKind::HardWall);
    }
    let _ = exa_rpc(
        &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        Some(&sid),
        deadline,
    )
    .await;
    let (_, body) = exa_rpc(&call_payload, Some(&sid), deadline).await?;
    extract_mcp_text(&body)
}

fn map_x_mirror_url(raw_url: &str) -> Option<String> {
    let url = Url::parse(raw_url.trim()).ok()?;
    if !is_public_https(&url) {
        return None;
    }
    let mut parts = url.path_segments()?;
    let handle = parts.next()?;
    let marker = parts.next()?;
    let id = parts.next()?;
    if marker != "status"
        || handle.is_empty()
        || !handle
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        || matches!(
            handle.to_ascii_lowercase().as_str(),
            "undefined" | "null" | "none" | "i"
        )
        || !(5..=25).contains(&id.len())
        || !id.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    Some(format!("https://x.com/{handle}/status/{id}"))
}

pub(super) fn parse_exa_text(
    text: &str,
    x_only: bool,
    limit: usize,
) -> Vec<WebSearchHit> {
    if limit == 0 {
        return Vec::new();
    }
    let mut hits = Vec::new();
    let padded = format!("\n{}", text.trim());
    for block in padded.split("\nTitle: ").skip(1) {
        let mut title = String::new();
        let mut raw_url = String::new();
        let mut author = String::new();
        let mut pub_date = None;
        let mut body_lines = Vec::new();
        let mut in_body = false;

        for (index, line) in block.lines().enumerate() {
            if index == 0 {
                title = line.trim().to_owned();
                continue;
            }
            if !in_body {
                let trimmed = line.trim();
                if let Some(val) = trimmed.strip_prefix("URL:") {
                    raw_url = val.trim().to_owned();
                    continue;
                }
                if let Some(val) = trimmed.strip_prefix("Published:") {
                    let candidate = val.trim();
                    if !candidate.is_empty() && candidate != "N/A" {
                        pub_date = parsers::display_date(candidate);
                    }
                    continue;
                }
                if let Some(val) = trimmed.strip_prefix("Published Date:") {
                    let candidate = val.trim();
                    if !candidate.is_empty() && candidate != "N/A" {
                        pub_date = parsers::display_date(candidate);
                    }
                    continue;
                }
                if let Some(val) = trimmed.strip_prefix("Author:") {
                    let candidate = val.trim();
                    if !candidate.is_empty() && candidate != "N/A" {
                        author = candidate.to_owned();
                    }
                    continue;
                }
                if matches!(trimmed, "" | "Highlights:" | "Text:") {
                    if matches!(trimmed, "Highlights:" | "Text:") {
                        in_body = true;
                    }
                    continue;
                }
                in_body = true;
            }
            body_lines.push(line.trim());
        }

        let mapped_url = if x_only {
            map_x_mirror_url(&raw_url)
        } else {
            ranking::public_result_url(&raw_url).map(String::from)
        };
        let Some(url) = mapped_url else {
            continue;
        };
        let joined = body_lines
            .into_iter()
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        let snippet = if x_only && !author.is_empty() && !joined.contains(&author) {
            clean_snippet(&format!("@{author} · {joined}"), 360)
        } else {
            clean_snippet(&joined, 360)
        };
        let clean_title = clean_snippet(&title, 140);
        if clean_title.is_empty() && snippet.is_empty() {
            continue;
        }
        hits.push(WebSearchHit {
            title: if clean_title.is_empty() {
                url.clone()
            } else {
                clean_title
            },
            snippet,
            url,
            pub_date,
            source: "exa_mcp",
        });
        if hits.len() >= limit {
            break;
        }
    }
    hits
}

pub(super) async fn search_exa(
    query: &SearchQuery,
    limit: usize,
    deadline: Instant,
) -> Result<Vec<WebSearchHit>, FailureKind> {
    let x_only = query.platform == Some(SocialPlatform::X);
    let mut args = json!({
        "query": query.for_engine(super::SearchEngine::ExaMcp),
        "numResults": limit.clamp(4, 15),
    });
    if x_only {
        args["objective"] = json!(
            "Return only X (Twitter) posts. Rank pages whose URL contains /status/ first \
             (x.com, twitter.com, or Nitter mirror domains). Exclude blogs, news articles, and landing pages."
        );
    } else if query.platform == Some(SocialPlatform::Reddit) {
        args["objective"] = json!(
            "Return relevant Reddit discussion threads whose URL contains /r/ and /comments/."
        );
    } else {
        args["objective"] = json!(query.keywords.as_str());
    }
    let text = exa_call_tool("web_search_exa", args, deadline).await?;
    Ok(parse_exa_text(&text, x_only, limit))
}

pub(super) async fn fetch_exa_article(
    url: &Url,
    max_chars: usize,
    deadline: Instant,
) -> Result<WebSearchHit, FailureKind> {
    let args = json!({
        "urls": [url.as_str()],
        "maxCharacters": max_chars.clamp(1_000, 12_000),
    });
    let text = exa_call_tool("web_fetch_exa", args, deadline).await?;
    parse_exa_fetch(url, &text).ok_or(FailureKind::SilentEmpty)
}

pub(super) fn parse_exa_fetch(url: &Url, text: &str) -> Option<WebSearchHit> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (title, pub_date, body) = if trimmed.starts_with("Title: ") {
        let mut parsed_title = None;
        let mut parsed_date = None;
        let mut body_start = Vec::new();
        let mut in_body = false;
        for line in trimmed.lines() {
            if !in_body {
                let l = line.trim();
                if let Some(t) = l.strip_prefix("Title:") {
                    parsed_title = Some(clean_snippet(t, 140));
                    continue;
                }
                if l.starts_with("URL:") || l.starts_with("Author:") {
                    continue;
                }
                if let Some(d) = l
                    .strip_prefix("Published:")
                    .or_else(|| l.strip_prefix("Published Date:"))
                {
                    let d = d.trim();
                    if !d.is_empty() && d != "N/A" {
                        parsed_date = parsers::display_date(d);
                    }
                    continue;
                }
                if matches!(l, "" | "Highlights:" | "Text:") {
                    if matches!(l, "Highlights:" | "Text:") {
                        in_body = true;
                    }
                    continue;
                }
                in_body = true;
            }
            body_start.push(line);
        }
        (parsed_title, parsed_date, body_start.join("\n"))
    } else if trimmed.starts_with("# ") {
        let mut lines = trimmed.lines();
        let first = lines.next().unwrap_or_default().trim_start_matches("# ").trim();
        let rest: Vec<&str> = lines
            .skip_while(|l| {
                let t = l.trim();
                t.is_empty()
                    || t.starts_with("URL:")
                    || t.starts_with("Author:")
                    || t.starts_with("Published:")
                    || t.starts_with("Published Date:")
                    || matches!(t, "Highlights:" | "Text:")
            })
            .collect();
        (Some(clean_snippet(first, 140)), None, rest.join("\n"))
    } else {
        (None, None, trimmed.to_owned())
    };

    if super::platforms::is_reddit_block_page(url, &body) {
        return None;
    }
    let cleaned = body.trim();
    if cleaned.chars().filter(|c| c.is_alphanumeric()).count() < 60 {
        return None;
    }
    Some(WebSearchHit {
        title: title
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| url.host_str().unwrap_or_default().to_owned()),
        snippet: cleaned.to_owned(),
        url: url.to_string(),
        pub_date,
        source: "exa_fetch",
    })
}

pub(super) async fn search_tavily(
    query: &SearchQuery,
    limit: usize,
    deadline: Instant,
) -> Result<Vec<WebSearchHit>, FailureKind> {
    let x_only = query.platform == Some(SocialPlatform::X);
    let mut terms = match query.platform {
        Some(SocialPlatform::X) => query.keywords.clone(),
        Some(SocialPlatform::GitHub) => query.keywords.clone(),
        Some(SocialPlatform::V2ex) => query.keywords.clone(),
        Some(SocialPlatform::Reddit) => super::sources::reddit_terms(&query.keywords),
        _ => query.for_engine(super::SearchEngine::TavilyKeyless),
    };
    let (hits, total_raw) = run_tavily_once(&terms, query, limit, deadline).await?;
    if !hits.is_empty() || !x_only || total_raw == 0 {
        return Ok(hits);
    }
    // Generic single-word X queries can return only profile homepages; retry once with "latest".
    if !terms.to_ascii_lowercase().contains("latest")
        && deadline.saturating_duration_since(Instant::now()) >= MIN_RETRY_HEADROOM
    {
        terms.push_str(" latest");
        let (shaped, _) = run_tavily_once(&terms, query, limit, deadline).await?;
        return Ok(shaped);
    }
    Ok(hits)
}

async fn run_tavily_once(
    terms: &str,
    query: &SearchQuery,
    limit: usize,
    deadline: Instant,
) -> Result<(Vec<WebSearchHit>, usize), FailureKind> {
    let mut payload = json!({
        "query": terms,
        "max_results": limit.clamp(5, 15),
        "search_depth": "basic",
    });
    match query.platform {
        Some(SocialPlatform::X) => payload["include_domains"] = json!(["x.com"]),
        Some(SocialPlatform::GitHub) => payload["include_domains"] = json!(["github.com"]),
        Some(SocialPlatform::V2ex) => payload["include_domains"] = json!(["v2ex.com"]),
        Some(SocialPlatform::Reddit) => payload["include_domains"] = json!(["reddit.com"]),
        Some(SocialPlatform::Bilibili) => payload["include_domains"] = json!(["bilibili.com"]),
        Some(SocialPlatform::Douyin) => payload["include_domains"] = json!(["douyin.com"]),
        None if super::topical_query(&query.keywords) => payload["topic"] = json!("news"),
        None => {}
    }
    let body = serde_json::to_string(&payload).map_err(|_| FailureKind::SoftError)?;
    let headers = [
        ("User-Agent", APP_UA),
        ("Content-Type", "application/json"),
        ("X-Tavily-Access-Mode", "keyless"),
    ];
    let (status, _, raw) =
        fetch_fixed_post(TAVILY_URL, Some(&body), &headers, deadline, MAX_SEARCH_BODY_BYTES)
            .await?;
    if matches!(status, 401 | 403 | 412 | 429 | 451) || (status == 200 && raw.trim().is_empty()) {
        return Err(FailureKind::HardWall);
    }
    if !(200..=299).contains(&status) {
        return Err(FailureKind::SoftError);
    }
    Ok(parse_tavily_json(
        &raw,
        query.platform == Some(SocialPlatform::X),
        limit,
    )?)
}

pub(super) fn parse_tavily_json(
    raw: &str,
    x_only: bool,
    limit: usize,
) -> Result<(Vec<WebSearchHit>, usize), FailureKind> {
    let data: Value = serde_json::from_str(raw).map_err(|_| FailureKind::HardWall)?;
    let results = data["results"].as_array().ok_or(FailureKind::SoftError)?;
    let total = results.len();
    let hits = results
        .iter()
        .filter_map(|item| {
            let raw_url = item["url"].as_str()?;
            let url = ranking::public_result_url(raw_url)?;
            if x_only {
                let (plat, _) = ranking::social_content_key(&url)?;
                if plat != SocialPlatform::X {
                    return None;
                }
            }
            let title = clean_snippet(item["title"].as_str().unwrap_or_default(), 140);
            let snippet = clean_snippet(item["content"].as_str().unwrap_or_default(), 360);
            if title.is_empty() && snippet.is_empty() {
                return None;
            }
            let pub_date = item["published_date"]
                .as_str()
                .and_then(parsers::display_date);
            Some(WebSearchHit {
                title,
                snippet,
                url: url.into(),
                pub_date,
                source: "tavily_keyless",
            })
        })
        .take(limit)
        .collect();
    Ok((hits, total))
}

pub(super) async fn search_you(
    query: &SearchQuery,
    limit: usize,
    deadline: Instant,
) -> Result<Vec<WebSearchHit>, FailureKind> {
    let q = query.for_engine(super::SearchEngine::YouMcp);
    let payload = json!({
        "jsonrpc": "2.0",
        "id": 3,
        "method": "tools/call",
        "params": {
            "name": "you-search",
            "arguments": {
                "query": q,
                "count": limit.clamp(6, 20),
            }
        }
    });
    let body = serde_json::to_string(&payload).map_err(|_| FailureKind::SoftError)?;
    let headers = [
        ("User-Agent", APP_UA),
        ("Content-Type", "application/json"),
        ("Accept", "application/json, text/event-stream"),
    ];
    let (status, _, raw) =
        fetch_fixed_post(YOU_MCP_URL, Some(&body), &headers, deadline, MAX_SEARCH_BODY_BYTES)
            .await?;
    if matches!(status, 401 | 403 | 412 | 429 | 451) || is_rate_limit_text(&raw) {
        return Err(FailureKind::HardWall);
    }
    if !(200..=299).contains(&status) {
        return Err(FailureKind::SoftError);
    }
    let text = extract_mcp_text(&raw)?;
    if is_rate_limit_text(&text) {
        return Err(FailureKind::HardWall);
    }
    parse_you_json(&text, query.platform == Some(SocialPlatform::X), limit)
}

pub(super) fn parse_you_json(
    text: &str,
    x_only: bool,
    limit: usize,
) -> Result<Vec<WebSearchHit>, FailureKind> {
    let data: Value = serde_json::from_str(text).map_err(|_| FailureKind::SoftError)?;
    let web = data["results"]["web"]
        .as_array()
        .ok_or(FailureKind::SilentEmpty)?;
    Ok(web
        .iter()
        .filter_map(|item| {
            let url = ranking::public_result_url(item["url"].as_str()?)?;
            if x_only {
                let is_x = url.host_str().is_some_and(|h| is_domain(h, "x.com") || is_domain(h, "twitter.com"));
                let is_post = ranking::social_content_key(&url).is_some();
                if !is_x || !is_post {
                    return None;
                }
            }
            let title = clean_snippet(item["title"].as_str().unwrap_or_default(), 140);
            let snippet_joined = item["snippets"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| item["description"].as_str().unwrap_or_default().to_owned());
            let snippet = clean_snippet(&snippet_joined, 360);
            if title.is_empty() && snippet.is_empty() {
                return None;
            }
            let pub_date = item["page_age"].as_str().and_then(parsers::display_date);
            Some(WebSearchHit {
                title,
                snippet,
                url: url.into(),
                pub_date,
                source: "you_mcp",
            })
        })
        .take(limit)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exa_maps_nitter_status_links_back_to_x_and_filters_placeholders() {
        let raw = "\
Title: Launch note
URL: https://nitter.catsarch.com/rustlang/status/1985660000000000000
Published: 2026-12-20T10:00:00Z
Author: rustlang
Highlights:
Rust release highlights are live now.

Title: Bad mirror
URL: https://nitter.catsarch.com/undefined/status/1985660000000000001
Highlights:
Ignore placeholder handle.

Title: Blog post
URL: https://blog.example.org/post
Highlights:
Not a status page.
";
        let hits = parse_exa_text(raw, true, 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].url, "https://x.com/rustlang/status/1985660000000000000");
        assert_eq!(hits[0].pub_date.as_deref(), Some("2026-12-20"));
        assert!(hits[0].snippet.contains("Rust release highlights"));
    }

    #[test]
    fn exa_fetch_extracts_body_and_blocks_reddit_policy_pages() {
        let ok_url = Url::parse("https://example.org/article").unwrap();
        let body = format!(
            "Title: Deep dive\nURL: {ok_url}\nPublished Date: 2026-12-18\n\nText:\n{}",
            "Rust async scheduling details explained clearly with benchmarks. ".repeat(3)
        );
        let hit = parse_exa_fetch(&ok_url, &body).unwrap();
        assert_eq!(hit.title, "Deep dive");
        assert_eq!(hit.source, "exa_fetch");
        assert_eq!(hit.pub_date.as_deref(), Some("2026-12-18"));

        let reddit_url = Url::parse("https://www.reddit.com/r/rust/comments/abc/test/").unwrap();
        let blocked = "# Title\nURL: https://www.reddit.com/r/rust/comments/abc/test/\n\nYou've been blocked by network security. To continue, log in to your Reddit account or use your developer token.";
        assert!(parse_exa_fetch(&reddit_url, blocked).is_none());
    }

    #[test]
    fn tavily_and_you_parse_results_and_report_hard_walls() {
        let tavily = r#"{"results":[
            {"url":"https://x.com/jack","title":"Jack","content":"Profile page"},
            {"url":"https://x.com/jack/status/1985660000000000000","title":"just setting up my twttr","content":"Sample post","published_date":"2026-12-21"}
        ]}"#;
        let (hits, total) = parse_tavily_json(tavily, true, 5).unwrap();
        assert_eq!(total, 2);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].url, "https://x.com/jack/status/1985660000000000000");

        let sse = "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"{\\\"results\\\":{\\\"web\\\":[{\\\"url\\\":\\\"https://x.com/luna/status/123456\\\",\\\"title\\\":\\\"Post\\\",\\\"snippets\\\":[\\\"Hello world\\\"],\\\"page_age\\\":\\\"2026-12-21\\\"}]}}\"}]}}\n\n";
        let text = extract_mcp_text(sse).unwrap();
        let you_hits = parse_you_json(&text, true, 5).unwrap();
        assert_eq!(you_hits.len(), 1);
        assert_eq!(you_hits[0].pub_date.as_deref(), Some("2026-12-21"));
        assert_eq!(
            extract_mcp_text(r#"{"jsonrpc":"2.0","error":{"code":429,"message":"rate limit"}}"#),
            Err(FailureKind::HardWall)
        );
    }
}
