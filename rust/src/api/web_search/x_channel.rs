//! Pure-HTTPS login-free X (Twitter) channel fusing:
//! - `muse-xkit`: FxEmbed v2/v1 (status, conversation, profile+salvage, search stats) & Nitter pool
//! - `muse-tan`: Guest GraphQL fallback delegated to `x_graphql`
use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use chrono::DateTime;
use serde_json::Value;
use tokio::task::JoinSet;
use url::{form_urlencoded, Url};

use super::transport::{fetch_fixed_get, fetch_nitter_text, APP_UA, MAX_SEARCH_BODY_BYTES};
use super::x_graphql::read_guest_graphql;
use super::{
    clean_snippet, extract_tag_inner_between, is_domain, parsers, FailureKind, SearchQuery,
    WebSearchHit,
};

const FX2_BASE: &str = "https://api.fxtwitter.com/2";
const FX1_BASE: &str = "https://api.fxtwitter.com";

const BUILTIN_NITTER_HOSTS: &[&str] = &[
    "nitter.catsarch.com",
    "nitter.privacyredirect.com",
    "nitter.tiekoetter.is",
    "nitter.r4fo.com",
    "nitter.netbub.com",
    "nitter.mie.foundation",
    "nitter.kareem.one",
    "nitter.click",
];

const NITTER_REFRESH_TTL: Duration = Duration::from_secs(30 * 60);
const NITTER_FAIL_COOLDOWN: Duration = Duration::from_secs(24 * 3600);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum XReadMode {
    Auto,
    Post,
    Thread,
    Comments,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum XTarget {
    Status { handle: Option<String>, id: String },
    Profile { handle: String },
}

const RESERVED_HANDLES: &[&str] = &[
    "i",
    "home",
    "search",
    "explore",
    "notifications",
    "messages",
    "settings",
    "login",
    "signup",
    "intent",
    "share",
    "hashtag",
    "tos",
    "privacy",
    "about",
];

pub(super) fn valid_ascii_id(raw: &str) -> Option<&str> {
    ((5..=25).contains(&raw.len()) && raw.bytes().all(|b| b.is_ascii_digit())).then_some(raw)
}

fn valid_handle(raw: &str) -> Option<&str> {
    let h = raw.trim().trim_start_matches('@');
    ((1..=15).contains(&h.len())
        && h.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !RESERVED_HANDLES.contains(&h.to_ascii_lowercase().as_str()))
    .then_some(h)
}

pub(super) fn parse_x_url(url: &Url) -> Option<XTarget> {
    let host = url.host_str()?.to_ascii_lowercase();
    let is_x = is_domain(&host, "x.com")
        || is_domain(&host, "twitter.com")
        || is_domain(&host, "fxtwitter.com")
        || is_domain(&host, "vxtwitter.com");
    if host == "publish.twitter.com" {
        let inner = url
            .query_pairs()
            .find(|(k, _)| k == "url")
            .map(|(_, v)| v.into_owned())?;
        let parsed = Url::parse(&inner).ok()?;
        return parse_x_url(&parsed);
    }
    if !is_x {
        return None;
    }
    let parts: Vec<&str> = url.path_segments()?.filter(|s| !s.is_empty()).collect();
    match parts.as_slice() {
        [handle, "status" | "statuses", id, ..] => Some(XTarget::Status {
            handle: valid_handle(handle).map(str::to_owned),
            id: valid_ascii_id(id)?.to_owned(),
        }),
        [handle] => Some(XTarget::Profile {
            handle: valid_handle(handle)?.to_owned(),
        }),
        _ => None,
    }
}

struct NitterPoolState {
    hosts: Vec<String>,
    last_refresh: Option<Instant>,
    failed_streak: u32,
}

impl Default for NitterPoolState {
    fn default() -> Self {
        Self {
            hosts: BUILTIN_NITTER_HOSTS.iter().map(|s| (*s).to_owned()).collect(),
            last_refresh: None,
            failed_streak: 0,
        }
    }
}

static NITTER_POOL: OnceLock<Mutex<NitterPoolState>> = OnceLock::new();

fn nitter_pool() -> &'static Mutex<NitterPoolState> {
    NITTER_POOL.get_or_init(|| Mutex::new(NitterPoolState::default()))
}

pub(super) fn valid_nitter_host(raw: &str) -> Option<String> {
    let host = raw.trim().trim_end_matches('.').to_ascii_lowercase();
    if !(5..=80).contains(&host.len()) || !host.contains('.') {
        return None;
    }
    if host.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    if !host
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
    {
        return None;
    }
    if host.starts_with(['.', '-']) || host.ends_with(['.', '-']) || host.contains("..") {
        return None;
    }
    let tld = host.rsplit('.').next()?;
    if !(2..=12).contains(&tld.len()) || !tld.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    if ["localhost", "local", "internal", "onion"]
        .iter()
        .any(|bad| host == *bad || host.ends_with(&format!(".{bad}")))
    {
        return None;
    }
    Some(host)
}

async fn refresh_nitter_hosts_if_stale(deadline: Instant) -> Vec<String> {
    let (hosts, should_refresh) = {
        let state = nitter_pool()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let now = Instant::now();
        let cooldown = if state.failed_streak >= 2 {
            NITTER_FAIL_COOLDOWN
        } else {
            NITTER_REFRESH_TTL
        };
        let stale = state
            .last_refresh
            .is_none_or(|t| now.saturating_duration_since(t) >= cooldown);
        (state.hosts.clone(), stale)
    };
    if !should_refresh || deadline.saturating_duration_since(Instant::now()) < Duration::from_millis(1_000)
    {
        return hosts;
    }
    let d420_deadline = deadline.min(Instant::now() + Duration::from_millis(1_400));
    let fetched = fetch_fixed_get(
        "https://status.d420.de/api/v1/instances",
        &[("User-Agent", APP_UA), ("Accept", "application/json")],
        d420_deadline,
        MAX_SEARCH_BODY_BYTES,
        false,
    )
    .await;
    let mut refreshed = Vec::new();
    if let Ok((200, _, body)) = fetched {
        if let Ok(doc) = serde_json::from_str::<Value>(&body) {
            for item in doc["hosts"].as_array().into_iter().flatten() {
                let healthy = item["points"].as_i64().unwrap_or(0) > 0
                    || item["recent_pings"]
                        .as_array()
                        .is_some_and(|a| !a.is_empty());
                if !healthy {
                    continue;
                }
                if let Some(h) = item["domain"].as_str().and_then(valid_nitter_host) {
                    if !refreshed.contains(&h) {
                        refreshed.push(h);
                    }
                }
            }
        }
    }
    let mut state = nitter_pool()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    state.last_refresh = Some(Instant::now());
    if refreshed.is_empty() {
        state.failed_streak = state.failed_streak.saturating_add(1);
    } else {
        state.failed_streak = 0;
        for builtin in BUILTIN_NITTER_HOSTS {
            let b = (*builtin).to_owned();
            if !refreshed.contains(&b) {
                refreshed.push(b);
            }
        }
        refreshed.truncate(20);
        state.hosts = refreshed;
    }
    state.hosts.clone()
}

pub(super) fn parse_nitter_search_html(html: &str, limit: usize) -> Vec<WebSearchHit> {
    if limit == 0 {
        return Vec::new();
    }
    let mut hits = Vec::new();
    let mut seen = HashSet::new();
    for block in html.split("class=\"timeline-item").skip(1) {
        let Some(end) = block.find("class=\"timeline-item").or_else(|| Some(block.len())) else {
            continue;
        };
        let card = &block[..end];
        let Some((handle, id)) = extract_nitter_status_pair(card) else {
            continue;
        };
        if !seen.insert(id.clone()) {
            continue;
        }
        let body = extract_tag_inner_between(card, "tweet-content", "</div>")
            .map(|s| clean_snippet(s, 360))
            .unwrap_or_default();
        if body.is_empty() {
            continue;
        }
        let date = card
            .find("tweet-date")
            .and_then(|idx| {
                let slice = &card[idx..];
                slice.find("title=\"").and_then(|t| {
                    let after = &slice[t + 7..];
                    after.split_once('"').map(|(raw, _)| raw.to_owned())
                })
            })
            .and_then(|raw| parse_nitter_date(&raw));
        hits.push(WebSearchHit {
            title: format!("@{handle}: {}", body.chars().take(60).collect::<String>()),
            snippet: body,
            url: format!("https://x.com/{handle}/status/{id}"),
            pub_date: date,
            source: "nitter_pool",
        });
        if hits.len() >= limit {
            break;
        }
    }
    hits
}

fn extract_nitter_status_pair(card: &str) -> Option<(String, String)> {
    let mut tail = card;
    while let Some(pos) = tail.find("href=\"/") {
        let rest = &tail[pos + 7..];
        let Some((path, next)) = rest.split_once('"') else {
            break;
        };
        tail = next;
        let path = path.split('#').next().unwrap_or(path);
        let path = path.split('?').next().unwrap_or(path);
        let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
        if let [handle, "status", id] = segs.as_slice() {
            if let (Some(h), Some(i)) = (valid_handle(handle), valid_ascii_id(id)) {
                return Some((h.to_owned(), i.to_owned()));
            }
        }
    }
    None
}

fn parse_nitter_date(raw: &str) -> Option<String> {
    let cleaned = raw.replace("UTC", "+0000").replace('·', "");
    let compact = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    chrono::NaiveDateTime::parse_from_str(&compact, "%b %e, %Y %l:%M %p %z")
        .or_else(|_| chrono::NaiveDateTime::parse_from_str(&compact, "%b %e, %Y %H:%M %p %z"))
        .ok()
        .map(|dt| dt.date().to_string())
        .or_else(|| parsers::display_date(raw))
}

pub(super) fn is_nitter_bot_gate(html: &str) -> bool {
    let lower = html.to_ascii_lowercase();
    lower.contains("just a moment")
        || lower.contains("anubis")
        || lower.contains("/.gandalf/")
        || lower.contains("gandalf - you shall not pass")
        || lower.contains("you seem like a bot")
}

pub(super) async fn search_nitter_pool(
    query: &SearchQuery,
    limit: usize,
    deadline: Instant,
) -> Result<Vec<WebSearchHit>, FailureKind> {
    let hosts = refresh_nitter_hosts_if_stale(deadline).await;
    let terms = query.keywords.trim();
    let encoded: String = form_urlencoded::byte_serialize(terms.as_bytes()).collect();
    let wave_deadline = deadline.min(Instant::now() + Duration::from_millis(2_500));
    let mut jobs = JoinSet::new();
    for host in hosts.into_iter().take(3) {
        let url = format!("https://{host}/search?f=tweets&q={encoded}");
        jobs.spawn(async move {
            let html = fetch_nitter_text(&url, wave_deadline).await?;
            if is_nitter_bot_gate(&html) {
                return Err(FailureKind::HardWall);
            }
            Ok(parse_nitter_search_html(&html, limit))
        });
    }
    let mut combined = Vec::new();
    let mut any_ok = false;
    let mut any_hard_wall = false;
    while let Ok(Some(res)) = tokio::time::timeout_at(wave_deadline.into(), jobs.join_next()).await
    {
        match res {
            Ok(Ok(hits)) => {
                any_ok = true;
                if !hits.is_empty() {
                    combined.extend(hits);
                    if combined.len() >= limit {
                        break;
                    }
                }
            }
            Ok(Err(FailureKind::HardWall)) => any_hard_wall = true,
            _ => {}
        }
    }
    if !combined.is_empty() {
        combined.truncate(limit);
        Ok(combined)
    } else if any_ok {
        Ok(Vec::new())
    } else if any_hard_wall {
        Err(FailureKind::HardWall)
    } else {
        Err(FailureKind::SoftError)
    }
}

/// Concurrent lightweight FxEmbed v1 enrichment for top X status search hits.
pub(super) async fn enrich_x_hits_fxembed(hits: &mut [WebSearchHit], deadline: Instant) {
    if deadline.saturating_duration_since(Instant::now()) < Duration::from_millis(900) {
        return;
    }
    let cap_deadline = deadline.min(Instant::now() + Duration::from_millis(1_300));
    let mut jobs = JoinSet::new();
    for (idx, hit) in hits.iter().take(4).enumerate() {
        let Ok(url) = Url::parse(&hit.url) else {
            continue;
        };
        let Some(XTarget::Status {
            handle: Some(handle),
            id,
        }) = parse_x_url(&url)
        else {
            continue;
        };
        if hit.snippet.contains("点赞 ") || hit.snippet.contains("♥") {
            continue;
        }
        let endpoint = format!("{FX1_BASE}/{handle}/status/{id}");
        jobs.spawn(async move {
            let (200, _, body) = fetch_fixed_get(
                &endpoint,
                &[("User-Agent", APP_UA), ("Accept", "application/json")],
                cap_deadline,
                MAX_SEARCH_BODY_BYTES,
                false,
            )
            .await
            .ok()? else {
                return None;
            };
            let doc: Value = serde_json::from_str(&body).ok()?;
            let tw = &doc["tweet"];
            let text = clean_snippet(tw["text"].as_str()?, 360);
            let author = tw["author"]["screen_name"].as_str().unwrap_or(&handle);
            let likes = tw["likes"].as_u64();
            let retweets = tw["retweets"].as_u64();
            let date = tw["created_timestamp"]
                .as_i64()
                .and_then(|ts| DateTime::from_timestamp(ts, 0))
                .map(|dt| dt.date_naive().to_string());
            let mut meta = format!("@{author}");
            if let Some(l) = likes {
                meta.push_str(&format!(" · ♥{l}"));
            }
            if let Some(r) = retweets {
                meta.push_str(&format!(" · ↻{r}"));
            }
            Some((idx, format!("{meta} · {text}"), date))
        });
    }
    while let Ok(Some(res)) = tokio::time::timeout_at(cap_deadline.into(), jobs.join_next()).await {
        if let Ok(Some((idx, snippet, date))) = res {
            hits[idx].snippet = snippet;
            if hits[idx].pub_date.is_none() {
                hits[idx].pub_date = date;
            }
        }
    }
}

pub(super) async fn read_x_target(
    url: &Url,
    target: &XTarget,
    mode: XReadMode,
    deadline: Instant,
) -> Result<WebSearchHit, FailureKind> {
    match target {
        XTarget::Profile { handle } => read_fxembed_profile(url, handle, deadline).await,
        XTarget::Status { handle, id } => {
            let need_gql_first = mode == XReadMode::Thread;
            if !need_gql_first {
                if let Ok(hit) = read_fxembed_status_or_conv(url, handle.as_deref(), id, mode, deadline).await {
                    // Escalate to Guest GraphQL only when an X Article placeholder lacks full body.
                    if !hit.snippet.contains("X Article") || hit.snippet.chars().count() >= 500 {
                        return Ok(hit);
                    }
                    if let Ok(gql_hit) = read_guest_graphql(url, id, mode, deadline).await {
                        return Ok(gql_hit);
                    }
                    return Ok(hit);
                }
            }
            if deadline.saturating_duration_since(Instant::now()) >= Duration::from_millis(800) {
                if let Ok(gql_hit) = read_guest_graphql(url, id, mode, deadline).await {
                    return Ok(gql_hit);
                }
            }
            read_fxembed_status_or_conv(url, handle.as_deref(), id, mode, deadline).await
        }
    }
}

async fn read_fxembed_status_or_conv(
    url: &Url,
    handle: Option<&str>,
    id: &str,
    mode: XReadMode,
    deadline: Instant,
) -> Result<WebSearchHit, FailureKind> {
    let headers = [("User-Agent", APP_UA), ("Accept", "application/json")];
    if matches!(mode, XReadMode::Auto | XReadMode::Thread | XReadMode::Comments) {
        let conv_url = format!("{FX2_BASE}/conversation/{id}?count=20");
        if let Ok((200, _, body)) =
            fetch_fixed_get(&conv_url, &headers, deadline, MAX_SEARCH_BODY_BYTES, false).await
        {
            if let Some(hit) = parse_fxembed_conversation(url, &body) {
                return Ok(hit);
            }
        }
    }
    let v2_url = format!("{FX2_BASE}/status/{id}");
    if let Ok((200, _, body)) =
        fetch_fixed_get(&v2_url, &headers, deadline, MAX_SEARCH_BODY_BYTES, false).await
    {
        if let Some(hit) = parse_fxembed_status_v2(url, &body) {
            return Ok(hit);
        }
    }
    let v1_url = format!("{FX1_BASE}/status/{id}");
    let (status, _, body) =
        fetch_fixed_get(&v1_url, &headers, deadline, MAX_SEARCH_BODY_BYTES, false).await?;
    if matches!(status, 401 | 403 | 429) {
        return Err(FailureKind::HardWall);
    }
    if status != 200 {
        return Err(FailureKind::SoftError);
    }
    parse_fxembed_status_v1(url, handle, &body).ok_or(FailureKind::SilentEmpty)
}

fn format_fx_status(s: &Value) -> Option<String> {
    let text = s["text"].as_str()?;
    let author = s["author"]["screen_name"].as_str().unwrap_or("?");
    let likes = s["likes"].as_u64();
    let replies = s["replies"].as_u64();
    let mut header = format!("@{author}");
    if let Some(date) = s["created_at"].as_str().and_then(parsers::display_date) {
        header.push_str(&format!(" ({date})"));
    }
    if let Some(l) = likes {
        header.push_str(&format!(" · ♥{l}"));
    }
    if let Some(r) = replies {
        header.push_str(&format!(" · ↩{r}"));
    }
    let mut out = format!("{header}\n{}", text.trim());
    if let Some(q) = s.get("quote").filter(|v| v.is_object()) {
        if let Some(qt) = q["text"].as_str() {
            let qa = q["author"]["screen_name"].as_str().unwrap_or("?");
            out.push_str(&format!("\n[引用 @{qa}] {}", qt.trim()));
        }
    }
    if let Some(art) = s.get("article").filter(|v| v.is_object()) {
        if let Some(title) = art["title"].as_str() {
            out.push_str(&format!("\n[X Article: {title}]"));
        }
    }
    Some(out)
}

pub(super) fn parse_fxembed_conversation(url: &Url, raw: &str) -> Option<WebSearchHit> {
    let doc: Value = serde_json::from_str(raw).ok()?;
    let root = doc.get("status").filter(|v| v.is_object());
    let thread = doc["thread"].as_array();
    let replies = doc["replies"].as_array();
    let mut parts = Vec::new();
    let mut title = String::new();
    let mut pub_date = None;
    let mut root_reply_count = None;

    if let Some(list) = thread.filter(|l| !l.is_empty()) {
        for (i, item) in list.iter().take(12).enumerate() {
            if let Some(line) = format_fx_status(item) {
                if i == 0 {
                    let author = item["author"]["screen_name"].as_str().unwrap_or("x");
                    title = format!("@{author} 的推文串");
                    pub_date = item["created_at"].as_str().and_then(parsers::display_date);
                    root_reply_count = item["replies"].as_u64();
                }
                parts.push(format!("{}. {line}", i + 1));
            }
        }
    } else if let Some(s) = root {
        let author = s["author"]["screen_name"].as_str().unwrap_or("x");
        title = format!("@{author} 的推文");
        pub_date = s["created_at"].as_str().and_then(parsers::display_date);
        root_reply_count = s["replies"].as_u64();
        if let Some(line) = format_fx_status(s) {
            parts.push(line);
        }
    }
    if let Some(reps) = replies.filter(|r| !r.is_empty()) {
        parts.push("--- 回复摘录 ---".to_owned());
        let shown = reps.len().min(10);
        for item in reps.iter().take(shown) {
            if let Some(line) = format_fx_status(item) {
                parts.push(line);
            }
        }
        let total_note = match root_reply_count {
            Some(total) if total > shown as u64 => {
                format!("[完整度说明：共约 {total} 条回复，本页仅展示 {shown} 条，其余未读取]")
            }
            _ if doc["cursor"]["bottom"].as_str().is_some() => {
                format!("[完整度说明：仅展示前 {shown} 条回复，仍有后续分页未读取]")
            }
            _ => String::new(),
        };
        if !total_note.is_empty() {
            parts.push(total_note);
        }
    }
    if parts.is_empty() {
        return None;
    }
    Some(WebSearchHit {
        title,
        snippet: parts.join("\n\n"),
        url: url.to_string(),
        pub_date,
        source: "x_fxembed",
    })
}

pub(super) fn parse_fxembed_status_v2(url: &Url, raw: &str) -> Option<WebSearchHit> {
    let doc: Value = serde_json::from_str(raw).ok()?;
    let s = doc.get("status").filter(|v| v.is_object())?;
    let author = s["author"]["screen_name"].as_str().unwrap_or("x");
    Some(WebSearchHit {
        title: format!("@{author} 的推文"),
        snippet: format_fx_status(s)?,
        url: url.to_string(),
        pub_date: s["created_at"].as_str().and_then(parsers::display_date),
        source: "x_fxembed",
    })
}

pub(super) fn parse_fxembed_status_v1(
    url: &Url,
    handle_hint: Option<&str>,
    raw: &str,
) -> Option<WebSearchHit> {
    let doc: Value = serde_json::from_str(raw).ok()?;
    let s = doc.get("tweet").filter(|v| v.is_object())?;
    let author = s["author"]["screen_name"]
        .as_str()
        .or(handle_hint)
        .unwrap_or("x");
    let pub_date = s["created_timestamp"]
        .as_i64()
        .and_then(|ts| DateTime::from_timestamp(ts, 0))
        .map(|dt| dt.date_naive().to_string());
    let mut text = format!("@{author} · ♥{}\n{}", s["likes"].as_u64().unwrap_or(0), s["text"].as_str()?.trim());
    if let Some(q) = s.get("quote").filter(|v| v.is_object()) {
        if let Some(qt) = q["text"].as_str() {
            text.push_str(&format!("\n[引用] {}", qt.trim()));
        }
    }
    Some(WebSearchHit {
        title: format!("@{author} 的推文"),
        snippet: text,
        url: url.to_string(),
        pub_date,
        source: "x_fxembed",
    })
}

/// Salvages complete JSON objects from a truncated FxEmbed statuses stream (`muse-xkit`).
pub(super) fn salvage_statuses(raw: &str) -> Vec<Value> {
    let Some(start) = raw.find("\"statuses\"") else {
        return Vec::new();
    };
    let Some(arr_open) = raw[start..].find('[').map(|i| start + i + 1) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    let bytes = raw.as_bytes();
    let mut i = arr_open;
    while i < bytes.len() {
        while i < bytes.len() && matches!(bytes[i], b' ' | b'\n' | b'\r' | b'\t' | b',') {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'{' {
            break;
        }
        let obj_start = i;
        let mut depth = 0usize;
        let mut in_str = false;
        let mut escaped = false;
        let mut found_end = None;
        for (offset, &b) in bytes[obj_start..].iter().enumerate() {
            if in_str {
                if escaped {
                    escaped = false;
                } else if b == b'\\' {
                    escaped = true;
                } else if b == b'"' {
                    in_str = false;
                }
            } else {
                match b {
                    b'"' => in_str = true,
                    b'{' => depth += 1,
                    b'}' => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            found_end = Some(obj_start + offset + 1);
                            break;
                        }
                    }
                    _ => {}
                }
            }
        }
        let Some(end) = found_end else {
            break;
        };
        if let Ok(val) = serde_json::from_str::<Value>(&raw[obj_start..end]) {
            if val.get("id").is_some() && val.get("text").is_some() {
                items.push(val);
            }
        }
        i = end;
    }
    items
}

async fn read_fxembed_profile(
    url: &Url,
    handle: &str,
    deadline: Instant,
) -> Result<WebSearchHit, FailureKind> {
    let headers = [("User-Agent", APP_UA), ("Accept", "application/json")];
    let prof_url = format!("{FX2_BASE}/profile/{handle}");
    let timeline_url = format!("{FX2_BASE}/profile/{handle}/statuses?with_replies=1&count=12");
    let (prof_res, tl_res) = tokio::join!(
        fetch_fixed_get(&prof_url, &headers, deadline, MAX_SEARCH_BODY_BYTES, false),
        fetch_fixed_get(&timeline_url, &headers, deadline, MAX_SEARCH_BODY_BYTES, false),
    );
    let mut parts = Vec::new();
    let mut title = format!("@{handle} 的 X 主页");
    if let Ok((200, _, body)) = prof_res {
        if let Ok(doc) = serde_json::from_str::<Value>(&body) {
            let user = doc.get("user").filter(|v| v.is_object()).unwrap_or(&doc);
            if let Some(name) = user["name"].as_str() {
                title = format!("{name} (@{handle})");
            }
            let bio = user["description"].as_str().unwrap_or_default().trim();
            let followers = user["followers"].as_u64();
            let mut summary = String::new();
            if let Some(f) = followers {
                summary.push_str(&format!("关注者 {f}"));
            }
            if !bio.is_empty() {
                if !summary.is_empty() {
                    summary.push_str(" · ");
                }
                summary.push_str(bio);
            }
            if !summary.is_empty() {
                parts.push(summary);
            }
        }
    }
    if let Ok((200, _, body)) = tl_res {
        let mut truncated = false;
        let items: Vec<Value> = serde_json::from_str::<Value>(&body)
            .ok()
            .and_then(|d| d["statuses"].as_array().cloned())
            .unwrap_or_else(|| {
                truncated = true;
                salvage_statuses(&body)
            });
        for s in items.iter().take(10) {
            if let Some(line) = format_fx_status(s) {
                parts.push(line);
            }
        }
        if truncated && !items.is_empty() {
            parts.push("[完整度说明：上游时间线响应中断，已抢救部分最近推文]".to_owned());
        }
    }
    if parts.is_empty() {
        return Err(FailureKind::SoftError);
    }
    Ok(WebSearchHit {
        title,
        snippet: parts.join("\n\n"),
        url: url.to_string(),
        pub_date: None,
        source: "x_fxembed",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_x_urls_and_rejects_traversal_or_non_ascii_ids() {
        assert_eq!(
            parse_x_url(&Url::parse("https://vxtwitter.com/rustlang/status/1985660000000000000?s=20").unwrap()),
            Some(XTarget::Status {
                handle: Some("rustlang".into()),
                id: "1985660000000000000".into(),
            })
        );
        assert_eq!(
            parse_x_url(&Url::parse("https://publish.twitter.com/oembed?url=https%3A%2F%2Fx.com%2Fjack%2Fstatus%2F20000").unwrap()),
            Some(XTarget::Status {
                handle: Some("jack".into()),
                id: "20000".into(),
            })
        );
        assert_eq!(
            parse_x_url(&Url::parse("https://x.com/rustlang").unwrap()),
            Some(XTarget::Profile { handle: "rustlang".into() })
        );
        assert!(parse_x_url(&Url::parse("https://x.com/home").unwrap()).is_none());
        assert!(parse_x_url(&Url::parse("https://x.com/user/status/123abc").unwrap()).is_none());
        assert!(parse_x_url(&Url::parse("https://x.com/user/status/%2e%2e%2fsecret").unwrap()).is_none());
        assert!(valid_nitter_host("127.0.0.1").is_none());
        assert!(valid_nitter_host("nitter.local").is_none());
        assert!(valid_nitter_host("nitter.catsarch.com").is_some());
    }

    #[test]
    fn salvages_truncated_fxembed_timeline() {
        let truncated = r#"{"statuses":[{"id":"1","text":"first tweet","author":{"screen_name":"a"}},{"id":"2","text":"second tweet","author":{"screen_name":"a"}},{"id":"3","text":"cut off"#;
        let salvaged = salvage_statuses(truncated);
        assert_eq!(salvaged.len(), 2);
        assert_eq!(salvaged[1]["text"], "second tweet");
    }

    #[test]
    fn extracts_nitter_items() {
        let html = r#"<div class="timeline-item "><a class="tweet-link" href="/rustlang/status/1985660000000000000#m"></a><span class="tweet-date"><a title="Dec 20, 2026 · 10:00 AM UTC">2d</a></span><div class="tweet-content media-body">Rust 1.99 released!</div></div>"#;
        let hits = parse_nitter_search_html(html, 5);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].url, "https://x.com/rustlang/status/1985660000000000000");
        assert!(hits[0].snippet.contains("Rust 1.99 released!"));
    }

    #[test]
    fn detects_nitter_bot_gates() {
        assert!(is_nitter_bot_gate("<title>Gandalf - You shall not pass!</title>"));
        assert!(is_nitter_bot_gate(r#"<link href="/.gandalf/static/gandalf.css" />"#));
        assert!(is_nitter_bot_gate("You seem like a bot - goodbye."));
        assert!(is_nitter_bot_gate("<title>Just a moment...</title>"));
        assert!(is_nitter_bot_gate("<script src='/anubis.js'></script>"));
        assert!(!is_nitter_bot_gate("<div class=\"timeline-item\">hello</div>"));
    }
}
