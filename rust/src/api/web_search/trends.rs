//! Live trends & hot lists distilled from `muse-xkit`:
//! - X trends: `trends24.in` -> `tweets24.com` (worldwide, 3h freshness gate) -> `getdaytrends.com`
//! - Chinese hot lists: `newsnow.busiyi.world` (+ official Bilibili `popular` fallback)
//! - Tech boards: V2EX `hot.json` and Hacker News `front_page`
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::chat_time::MessageTime;
use serde_json::Value;

use super::transport::{fetch_fixed_get, APP_UA, BROWSER_UA, MAX_SEARCH_BODY_BYTES};
use super::{
    clean_snippet, decode_xml_entities, extract_tag_inner_between, parsers, platforms, ranking,
    FailureKind, WebSearchHit,
};

const TRENDS_CACHE_TTL: Duration = Duration::from_secs(5 * 60);
const TWEETS24_MAX_AGE_SECS: i64 = 3 * 3600;
const TRENDS_BUDGET: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum TrendsSource {
    XTrends,
    Weibo,
    Zhihu,
    Bilibili,
    Douyin,
    Toutiao,
    Baidu,
    V2ex,
    HackerNews,
}

impl TrendsSource {
    pub(crate) fn from_str_name(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "x_trends" | "x" | "twitter" => Some(Self::XTrends),
            "weibo" | "微博" => Some(Self::Weibo),
            "zhihu" | "知乎" => Some(Self::Zhihu),
            "bilibili" | "b站" | "bilibili-hot-search" => Some(Self::Bilibili),
            "douyin" | "抖音" => Some(Self::Douyin),
            "toutiao" | "头条" => Some(Self::Toutiao),
            "baidu" | "百度" => Some(Self::Baidu),
            "v2ex" => Some(Self::V2ex),
            "hackernews" | "hn" | "hacker_news" => Some(Self::HackerNews),
            _ => None,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::XTrends => "X 趋势榜",
            Self::Weibo => "微博热搜",
            Self::Zhihu => "知乎热榜",
            Self::Bilibili => "B站热搜",
            Self::Douyin => "抖音热榜",
            Self::Toutiao => "头条热榜",
            Self::Baidu => "百度热搜",
            Self::V2ex => "V2EX 热门",
            Self::HackerNews => "Hacker News 首页",
        }
    }

    fn newsnow_id(self) -> Option<&'static str> {
        match self {
            Self::Weibo => Some("weibo"),
            Self::Zhihu => Some("zhihu"),
            Self::Bilibili => Some("bilibili-hot-search"),
            Self::Douyin => Some("douyin"),
            Self::Toutiao => Some("toutiao"),
            Self::Baidu => Some("baidu"),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TrendsRequest {
    pub source: TrendsSource,
    pub region: Option<String>,
    pub limit: usize,
}

pub(crate) fn normalize_region_slug(raw: &str) -> Option<String> {
    let slug = raw.trim().to_ascii_lowercase();
    if slug.is_empty() || matches!(slug.as_str(), "worldwide" | "global" | "all") {
        return None;
    }
    ((2..=40).contains(&slug.len())
        && slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !slug.starts_with('-')
        && !slug.ends_with('-'))
    .then_some(slug)
}

struct TrendsCacheEntry {
    hits: Vec<WebSearchHit>,
    inserted_at: Instant,
}

static TRENDS_CACHE: OnceLock<Mutex<HashMap<String, TrendsCacheEntry>>> = OnceLock::new();

pub(crate) async fn fetch_trends_silently(req: &TrendsRequest) -> Vec<WebSearchHit> {
    let limit = req.limit.clamp(1, 25);
    let region = req
        .region
        .as_deref()
        .and_then(normalize_region_slug);
    let key = format!("{:?}|{:?}|{limit}", req.source, region);
    {
        let mut guard = TRENDS_CACHE
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let now = Instant::now();
        guard.retain(|_, v| now.saturating_duration_since(v.inserted_at) <= TRENDS_CACHE_TTL);
        if let Some(entry) = guard.get(&key) {
            return entry.hits.clone();
        }
    }
    let deadline = Instant::now() + TRENDS_BUDGET;
    let hits = match req.source {
        TrendsSource::XTrends => fetch_x_trends(region.as_deref(), limit, deadline).await,
        TrendsSource::V2ex => platforms::fetch_v2ex_hot(limit, deadline)
            .await
            .unwrap_or_default(),
        TrendsSource::HackerNews => fetch_hn_front_page(limit, deadline)
            .await
            .unwrap_or_default(),
        other => {
            let id = other.newsnow_id().expect("newsnow platform");
            let mut items = fetch_newsnow(id, other.label(), limit, deadline)
                .await
                .unwrap_or_default();
            if items.is_empty() && other == TrendsSource::Bilibili {
                items = platforms::fetch_bilibili_popular(limit, deadline)
                    .await
                    .unwrap_or_default();
            }
            items
        }
    };
    if !hits.is_empty() {
        let mut guard = TRENDS_CACHE
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if guard.len() >= 24 {
            guard.clear();
        }
        guard.insert(
            key,
            TrendsCacheEntry {
                hits: hits.clone(),
                inserted_at: Instant::now(),
            },
        );
    }
    hits
}

async fn fetch_x_trends(
    region: Option<&str>,
    limit: usize,
    deadline: Instant,
) -> Vec<WebSearchHit> {
    let headers = [("User-Agent", super::transport::BROWSER_UA), ("Accept", "text/html")];
    let path = region.map(|r| format!("{r}/")).unwrap_or_default();

    let mut best = Vec::new();
    let t24_url = format!("https://trends24.in/{path}");
    if let Ok((200, _, html)) =
        fetch_fixed_get(&t24_url, &headers, deadline, MAX_SEARCH_BODY_BYTES, true).await
    {
        best = parse_trends24_html(&html, limit);
    }
    if best.len() >= limit || Instant::now() >= deadline {
        return best;
    }
    // tweets24.com country pages lag by days; use strictly for worldwide with a 3h freshness gate.
    if region.is_none() {
        if let Ok((200, _, html)) =
            fetch_fixed_get("https://tweets24.com/", &headers, deadline, MAX_SEARCH_BODY_BYTES, true).await
        {
            let backup = parse_tweets24_html(&html, limit, super::unix_now() as i64);
            if backup.len() > best.len() {
                best = backup;
            }
        }
    }
    if best.len() >= limit || Instant::now() >= deadline {
        return best;
    }
    let gdt_url = format!("https://getdaytrends.com/{path}");
    if let Ok((200, _, html)) =
        fetch_fixed_get(&gdt_url, &headers, deadline, MAX_SEARCH_BODY_BYTES, true).await
    {
        let fallback = parse_getdaytrends_html(&html, limit);
        if fallback.len() > best.len() {
            best = fallback;
        }
    }
    best
}

pub(super) fn parse_trends24_html(html: &str, limit: usize) -> Vec<WebSearchHit> {
    let scope = extract_tag_inner_between(html, "trend-card__list", "</ol>").unwrap_or(html);
    let mut hits = Vec::new();
    let mut seen = HashSet::new();
    for item in scope.split("<li").skip(1) {
        let block = item.split_once("</li>").map_or(item, |(b, _)| b);
        let Some(name_raw) = extract_tag_inner_between(block, "trend-link", "</a>") else {
            continue;
        };
        let name = clean_snippet(&decode_xml_entities(name_raw), 100);
        if name.is_empty() || !seen.insert(name.clone()) {
            continue;
        }
        let vol = block
            .find("data-count=\"")
            .and_then(|i| {
                let tail = &block[i + 12..];
                tail.split_once('"').and_then(|(n, _)| n.parse::<u64>().ok())
            });
        let rank = hits.len() + 1;
        let snippet = match vol {
            Some(v) => format!("X 趋势第 {rank} 位（约 {v} 条讨论）"),
            None => format!("X 趋势第 {rank} 位"),
        };
        hits.push(WebSearchHit {
            title: format!("{rank}. {name}"),
            snippet,
            url: format!("https://trends24.in/?q={}", rank),
            pub_date: Some(super::current_date_ymd()),
            source: "x_trends",
        });
        if hits.len() >= limit {
            break;
        }
    }
    hits
}

pub(super) fn parse_tweets24_html(html: &str, limit: usize, now_unix: i64) -> Vec<WebSearchHit> {
    if let Some(pos) = html.find("<time datetime=\"") {
        let tail = &html[pos + 16..];
        if let Some((raw_dt, _)) = tail.split_once('"') {
            if let Some(dt) = MessageTime::parse_from_rfc3339(raw_dt) {
                if now_unix - dt.timestamp() > TWEETS24_MAX_AGE_SECS {
                    return Vec::new();
                }
            }
        }
    }
    let mut hits = Vec::new();
    let mut seen = HashSet::new();
    for card in html.split("class=\"trend-card\">").skip(1) {
        let block = card.split_once("</a>").map_or(card, |(b, _)| b);
        let Some(name_raw) = extract_tag_inner_between(block, "<strong", "</strong>") else {
            continue;
        };
        let name = clean_snippet(&decode_xml_entities(name_raw), 100);
        if name.is_empty() || !seen.insert(name.clone()) {
            continue;
        }
        let rank = hits.len() + 1;
        let snippet = format!("X 趋势第 {rank} 位（tweets24 全球实时约量）");
        hits.push(WebSearchHit {
            title: format!("{rank}. {name}"),
            snippet,
            url: format!("https://tweets24.com/?q={rank}"),
            pub_date: Some(super::current_date_ymd()),
            source: "x_trends",
        });
        if hits.len() >= limit {
            break;
        }
    }
    hits
}

pub(super) fn parse_getdaytrends_html(html: &str, limit: usize) -> Vec<WebSearchHit> {
    let mut hits = Vec::new();
    let mut seen = HashSet::new();
    for row in html.split("<td").skip(1) {
        let cell = row.split_once("</td>").map_or(row, |(c, _)| c);
        if !cell.contains("tweets") && !cell.contains("main") {
            continue;
        }
        let Some(name_raw) = extract_tag_inner_between(cell, "<a", "</a>") else {
            continue;
        };
        let name = clean_snippet(&decode_xml_entities(name_raw), 100);
        if name.is_empty() || !seen.insert(name.clone()) {
            continue;
        }
        let vol = extract_tag_inner_between(cell, "small", "</span>")
            .map(|v| clean_snippet(v, 40))
            .filter(|v| !v.is_empty());
        let rank = hits.len() + 1;
        let snippet = match vol {
            Some(v) => format!("X 趋势第 {rank} 位（~{v}）"),
            None => format!("X 趋势第 {rank} 位"),
        };
        hits.push(WebSearchHit {
            title: format!("{rank}. {name}"),
            snippet,
            url: format!("https://getdaytrends.com/?q={rank}"),
            pub_date: Some(super::current_date_ymd()),
            source: "x_trends",
        });
        if hits.len() >= limit {
            break;
        }
    }
    hits
}

async fn fetch_newsnow(
    platform_id: &str,
    label: &str,
    limit: usize,
    deadline: Instant,
) -> Result<Vec<WebSearchHit>, FailureKind> {
    let url = format!("https://newsnow.busiyi.world/api/s?id={platform_id}");
    let headers = [
        ("User-Agent", BROWSER_UA),
        ("Accept", "application/json"),
        ("Referer", "https://newsnow.busiyi.world/"),
    ];
    let (status, _, body) =
        fetch_fixed_get(&url, &headers, deadline, MAX_SEARCH_BODY_BYTES, false).await?;
    if matches!(status, 403 | 429) {
        return Err(FailureKind::HardWall);
    }
    if status != 200 {
        return Err(FailureKind::SoftError);
    }
    Ok(parse_newsnow_json(&body, label, limit))
}

pub(super) fn parse_newsnow_json(body: &str, label: &str, limit: usize) -> Vec<WebSearchHit> {
    let Ok(doc) = serde_json::from_str::<Value>(body) else {
        return Vec::new();
    };
    doc["items"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(idx, item)| {
            let title = clean_snippet(item["title"].as_str()?, 140);
            if title.is_empty() {
                return None;
            }
            let raw_url = item["url"]
                .as_str()
                .or_else(|| item["mobileUrl"].as_str())
                .unwrap_or_default();
            let url = ranking::public_result_url(raw_url)
                .map(String::from)
                .unwrap_or_default();
            let rank = idx + 1;
            Some(WebSearchHit {
                title: format!("{rank}. {title}"),
                snippet: format!("{label} 第 {rank} 位"),
                url,
                pub_date: Some(super::current_date_ymd()),
                source: "newsnow_hot",
            })
        })
        .take(limit)
        .collect()
}

async fn fetch_hn_front_page(
    limit: usize,
    deadline: Instant,
) -> Result<Vec<WebSearchHit>, FailureKind> {
    let url = format!("https://hn.algolia.com/api/v1/search?tags=front_page&hitsPerPage={limit}");
    let headers = [("User-Agent", APP_UA), ("Accept", "application/json")];
    let (status, _, body) =
        fetch_fixed_get(&url, &headers, deadline, MAX_SEARCH_BODY_BYTES, false).await?;
    if status != 200 {
        return Err(FailureKind::SoftError);
    }
    Ok(parsers::parse_hacker_news(&body, limit))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_region_slugs_and_parses_hot_lists() {
        assert_eq!(normalize_region_slug("Japan"), Some("japan".into()));
        assert_eq!(normalize_region_slug("worldwide"), None);
        assert!(normalize_region_slug("../admin").is_none());
        assert!(normalize_region_slug("a").is_none());

        let t24 = r#"<ol class="trend-card__list"><li><a class="trend-link" href="/?q=Rust">Rust 1.99</a><span data-count="12000"></span></li></ol>"#;
        let hits = parse_trends24_html(t24, 5);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].title.contains("Rust 1.99"));
        assert!(hits[0].snippet.contains("12000"));

        let stale = r#"<time datetime="2026-12-20T00:00:00Z"></time><a class="trend-card"><strong>OldTopic</strong></a>"#;
        let now = MessageTime::parse_from_rfc3339("2026-12-20T05:00:00Z")
            .unwrap()
            .timestamp();
        assert!(parse_tweets24_html(stale, 5, now).is_empty());
        let fresh = now - 600;
        let fresh_ts = MessageTime::from_timestamp_millis(fresh * 1000).unwrap().to_rfc3339();
        let fresh_html = format!(
            r#"<time datetime="{fresh_ts}"></time><a class="trend-card"><strong>FreshTopic</strong></a>"#
        );
        assert_eq!(parse_tweets24_html(&fresh_html, 5, now).len(), 1);

        let nn = r#"{"items":[{"title":"热搜第一","url":"https://s.weibo.com/weibo?q=1"},{"title":"本地","url":"http://127.0.0.1/bad"}]}"#;
        let nn_hits = parse_newsnow_json(nn, "微博热搜", 5);
        assert_eq!(nn_hits.len(), 2);
        assert!(nn_hits[0].url.starts_with("https://"));
        assert!(nn_hits[1].url.is_empty());
    }
}
