use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use reqwest::{redirect, Client};
use serde_json::json;
use tokio::task::JoinSet;
use url::{form_urlencoded, Url};

use crate::provider_endpoint::ProviderDns;

#[cfg(test)]
mod live;
mod parsers;
mod ranking;
mod result_formats;
mod sources;
#[cfg(test)]
mod tests;
mod transport;
mod weather;

use parsers::{
    article_excerpt, extract_attr, parse_arxiv, parse_baidu_html, parse_bing_html,
    parse_ddg_lite_html, parse_hacker_news, parse_wikipedia_json, unwrap_search_link,
};
pub(crate) use ranking::fuse_and_dedup_rrf;
use ranking::{
    article_url_allowed, contains_subject, extract_subject_tokens, is_domain, public_result_url,
    relevant_hits,
};
#[cfg(test)]
use ranking::{canonicalize_url, filter_coherent_hits, social_content_key};
pub(super) use result_formats::decode_xml_entities;
use result_formats::{
    clean_snippet, extract_tag_inner_between, extract_xml_tag, parse_bilibili_html,
};
pub(crate) use result_formats::{parse_rss_items, parse_so360_html, parse_yahoojp_html};
pub(crate) use sources::currency_code;
use transport::{
    fetch_bounded_text, fetch_text, is_public_https, APP_UA, ARTICLE_BUDGET, BROWSER_UA,
    MAX_BAIDU_BODY_BYTES, MAX_SEARCH_BODY_BYTES,
};
pub(crate) use weather::{
    asks_for_weather, contains_detailed_location, has_known_weather_place, public_weather_place,
};

const MAX_ARTICLE_CHARS: usize = 1_400;
/// Maximum formatted context characters injected silently back into the LLM (token-budgeted).
const MAX_CONTEXT_CHARS: usize = 2_800;

/// Exponential-backoff multi-reason circuit breaker constants (distilled from `free-search-mcp`).
/// - Hard walls (CAPTCHA, 403/429, consent, region block) bench an engine on strike 1.
/// - Soft network blips (timeout, 5xx, reset) bench after 2 consecutive strikes.
/// - Silent empties bench primary SERP engines after 3 consecutive empties.
const SOFT_FAILURE_THRESHOLD: u8 = 2;
const SILENT_EMPTY_THRESHOLD: u8 = 3;
const BASE_COOLDOWN_SECS: u64 = 45;
const MAX_COOLDOWN_SECS: u64 = 300;

/// Short-TTL in-memory query cache to avoid redundant network hits on follow-up turns.
const CACHE_TTL: Duration = Duration::from_secs(240);
const CACHE_MAX_ENTRIES: usize = 64;
const SEARCH_BUDGET: Duration = Duration::from_secs(8);
const SEARCH_REQUEST_BUDGET: Duration = Duration::from_millis(4100);
const DIRECT_SOURCE_BUDGET: Duration = Duration::from_millis(3_500);
const EVIDENCE_GRACE: Duration = Duration::from_millis(650);
const PARALLEL_SOURCES: usize = 3;
const CANDIDATES_PER_SOURCE: usize = 18;
const MAX_RESULTS: usize = 6;

/// Weighted Reciprocal Rank Fusion constants (Cormack et al. 2009 / `free-search-mcp`).
const RRF_K: f64 = 60.0;
const WEIGHT_DIRECT_CLAIMANT: f64 = 5.0;
const WEIGHT_PRIMARY_SERP: f64 = 1.4;
const WEIGHT_SECONDARY_SERP: f64 = 1.0;

/// Single normalized organic web result returned by Luna's zero-API-key
/// multi-engine Rust search kernel.
#[flutter_rust_bridge::frb(ignore)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebSearchHit {
    pub title: String,
    pub snippet: String,
    pub url: String,
    pub pub_date: Option<String>,
    pub source: &'static str,
}

#[flutter_rust_bridge::frb(ignore)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FailureKind {
    /// Deliberate anti-bot / 403 / 429 / CAPTCHA wall -> immediate bench.
    HardWall,
    /// Transient timeout / 5xx / connection blip -> bench after 2 strikes.
    SoftError,
    /// 200 OK with zero parseable hits -> bench after 3 strikes.
    SilentEmpty,
}

#[flutter_rust_bridge::frb(ignore)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SearchEngine {
    BingCn,
    Baidu,
    BingNews,
    GoogleNewsRss,
    HackerNews,
    DuckDuckGoLite,
    ChineseReference,
    WikipediaApi,
    Arxiv,
    BilibiliHtml,
    So360Html,
    YahooJpHtml,
    MoeWiki,
    WikipediaSummary,
    GitHubReleases,
    PyPi,
    Npm,
    CratesIo,
    Frankfurter,
    Gdelt,
    Reddit,
    OpenMeteo,
    Wttr,
}

const ENGINE_COUNT: usize = SearchEngine::Wttr as usize + 1;

#[flutter_rust_bridge::frb(ignore)]
#[derive(Debug, Default, Clone, Copy)]
struct EngineHealth {
    strikes: u8,
    trips: u32,
    benched_until: Option<Instant>,
}

impl EngineHealth {
    fn is_available(&self, now: Instant) -> bool {
        match self.benched_until {
            Some(until) => now >= until,
            None => true,
        }
    }

    fn record_success(&mut self) {
        self.strikes = 0;
        self.trips = 0;
        self.benched_until = None;
    }

    fn record_failure(&mut self, kind: FailureKind, now: Instant) {
        let threshold = match kind {
            FailureKind::HardWall => 1,
            FailureKind::SoftError => SOFT_FAILURE_THRESHOLD,
            FailureKind::SilentEmpty => SILENT_EMPTY_THRESHOLD,
        };
        self.strikes = self.strikes.saturating_add(1);
        if self.strikes >= threshold {
            // Exponential backoff: 45s, 90s, 180s, up to 300s.
            let shift = self.trips.min(4);
            let secs = (BASE_COOLDOWN_SECS << shift).min(MAX_COOLDOWN_SECS);
            self.trips = self.trips.saturating_add(1);
            self.strikes = 0;
            self.benched_until = Some(now + Duration::from_secs(secs));
        }
    }
}

#[flutter_rust_bridge::frb(ignore)]
#[derive(Debug, Clone)]
struct CacheEntry {
    hits: Vec<WebSearchHit>,
    inserted_at: Instant,
    last_used: Instant,
}

static ENGINE_HEALTH: OnceLock<Mutex<[EngineHealth; ENGINE_COUNT]>> = OnceLock::new();
static QUERY_CACHE: OnceLock<Mutex<HashMap<String, CacheEntry>>> = OnceLock::new();

fn health_table() -> &'static Mutex<[EngineHealth; ENGINE_COUNT]> {
    ENGINE_HEALTH.get_or_init(|| Mutex::new([EngineHealth::default(); ENGINE_COUNT]))
}

fn cache_table() -> &'static Mutex<HashMap<String, CacheEntry>> {
    QUERY_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn is_engine_ready(engine: SearchEngine, now: Instant) -> bool {
    let guard = health_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard[engine as usize].is_available(now)
}

pub(crate) fn mark_engine_outcome(
    engine: SearchEngine,
    outcome: Result<(), FailureKind>,
    now: Instant,
) {
    let mut guard = health_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    match outcome {
        Ok(()) => guard[engine as usize].record_success(),
        Err(kind) => guard[engine as usize].record_failure(kind, now),
    }
}

#[cfg(test)]
pub(crate) fn reset_engine_health_for_test() {
    let mut h = health_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *h = [EngineHealth::default(); ENGINE_COUNT];
}

pub(crate) fn current_date_ymd() -> String {
    chrono::DateTime::from_timestamp(unix_now() as i64 + 8 * 3600, 0)
        .unwrap_or_default()
        .date_naive()
        .to_string()
}

/// Each slice is a wave. Start secondary sources when the previous wave has
/// no real excerpt, and leave 360/Yahoo out of common cross-language traffic.
fn select_engine_plan(query: &SearchQuery) -> Vec<&'static [SearchEngine]> {
    use SearchEngine::*;
    let keywords = &query.keywords;
    let japanese = keywords
        .chars()
        .any(|c| matches!(c, '\u{3041}'..='\u{30fa}'));
    if query.platform == Some(SocialPlatform::Bilibili) {
        vec![
            &[BilibiliHtml, BingCn, Baidu],
            &[DuckDuckGoLite],
            &[So360Html],
        ]
    } else if query.platform.is_some() {
        vec![&[BingCn, Baidu, DuckDuckGoLite], &[So360Html]]
    } else if let Some((engine, _)) = sources::registry_query(keywords) {
        let primary: &'static [SearchEngine] = match engine {
            GitHubReleases => &[GitHubReleases],
            PyPi => &[PyPi],
            Npm => &[Npm],
            CratesIo => &[CratesIo],
            _ => unreachable!("registry route"),
        };
        vec![primary, &[BingCn, Baidu], &[DuckDuckGoLite]]
    } else if sources::currency_pair(keywords).is_some() {
        vec![&[Frankfurter], &[BingCn, Baidu], &[DuckDuckGoLite]]
    } else if sources::moe_requested(query) {
        vec![&[MoeWiki], &[BingCn, Baidu], &[WikipediaSummary, So360Html]]
    } else if sources::wikipedia_requested(query) {
        vec![&[WikipediaSummary], &[WikipediaApi, BingCn, Baidu]]
    } else if sources::reddit_requested(keywords) {
        vec![&[Reddit, DuckDuckGoLite], &[BingCn, Baidu, So360Html]]
    } else if is_international_news(keywords) && query.exact_subject.is_none() {
        vec![
            &[BingNews, GoogleNewsRss, HackerNews],
            &[Gdelt, DuckDuckGoLite, WikipediaSummary],
            &[WikipediaApi, Arxiv],
        ]
    } else if japanese {
        vec![&[DuckDuckGoLite, WikipediaApi], &[YahooJpHtml]]
    } else if contains_cjk(keywords) {
        if wants_paper(keywords) {
            vec![
                &[BingCn, Baidu],
                &[Arxiv, DuckDuckGoLite, WikipediaApi],
                &[So360Html],
            ]
        } else {
            vec![
                &[BingCn, Baidu],
                &[So360Html, ChineseReference],
                &[MoeWiki, WikipediaSummary, WikipediaApi],
                &[DuckDuckGoLite],
            ]
        }
    } else if wants_paper(keywords) {
        vec![
            &[Arxiv, DuckDuckGoLite, WikipediaApi],
            &[BingNews, HackerNews],
        ]
    } else {
        vec![
            &[DuckDuckGoLite, WikipediaSummary, WikipediaApi],
            &[BingNews, HackerNews, Arxiv],
        ]
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SocialPlatform {
    Bilibili,
    X,
    Douyin,
}

impl SocialPlatform {
    fn domain(self) -> &'static str {
        match self {
            Self::Bilibili => "bilibili.com",
            Self::X => "x.com",
            Self::Douyin => "douyin.com",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SearchQuery {
    pub keywords: String,
    pub exact_subject: Option<String>,
    pub platform: Option<SocialPlatform>,
    pub refresh: bool,
}

impl SearchQuery {
    fn for_engine(&self, engine: SearchEngine) -> String {
        if engine == SearchEngine::BilibiliHtml {
            return self
                .exact_subject
                .as_deref()
                .unwrap_or(&self.keywords)
                .to_owned();
        }
        if let Some(platform) = self.platform {
            return format!("{} site:{}", self.keywords, platform.domain());
        }
        if sources::reddit_requested(&self.keywords) && engine != SearchEngine::Reddit {
            return format!(
                "{} site:reddit.com/r/",
                sources::reddit_terms(&self.keywords)
            );
        }
        match engine {
            SearchEngine::ChineseReference => {
                let domain = if self.keywords.contains("百科") {
                    "baike.baidu.com"
                } else {
                    "zhihu.com"
                };
                format!("{} site:{domain}", self.keywords)
            }
            SearchEngine::BingNews | SearchEngine::GoogleNewsRss | SearchEngine::HackerNews
                if is_international_news(&self.keywords) =>
            {
                news_terms(&self.keywords)
            }
            _ => self.keywords.clone(),
        }
    }
}

/// One bounded, cancellable race. Irrelevant results never count as evidence.
pub(crate) async fn search_web_silently(query: &SearchQuery) -> Vec<WebSearchHit> {
    let started = Instant::now();
    let cache_key = format!(
        "{:?}|{:?}|{}",
        query.platform,
        query.exact_subject,
        query.keywords.to_ascii_lowercase()
    );
    if !query.refresh {
        if let Some(cached) = lookup_cache(&cache_key, started) {
            return cached;
        }
    }
    let weather = (query.platform.is_none() && !wants_paper(&query.keywords))
        .then(|| weather::normalized_location(&query.keywords))
        .flatten();
    let hits = if let Some(location) = weather {
        weather::search(&location, started + SEARCH_BUDGET)
            .await
            .into_iter()
            .collect()
    } else {
        let deadline = started + SEARCH_BUDGET;
        let mut batches = Vec::new();
        for wave in select_engine_plan(query) {
            if Instant::now() >= deadline {
                break;
            }
            let candidates = wave
                .iter()
                .copied()
                .filter(|&engine| is_engine_ready(engine, Instant::now()));
            let wave_deadline = if matches!(wave, [engine] if engine_weight(*engine) >= 2.0) {
                deadline.min(Instant::now() + DIRECT_SOURCE_BUDGET)
            } else {
                deadline
            };
            let next = race_sources(candidates, deadline, query, |engine| {
                let query = query.clone();
                async move { run_single_engine(engine, &query, wave_deadline).await }
            })
            .await;
            let has_evidence = next.iter().any(|(_, hits)| has_detail(query, hits));
            batches.extend(next);
            let has_reference = batches.iter().any(|(engine, _)| {
                matches!(
                    engine,
                    SearchEngine::MoeWiki | SearchEngine::WikipediaSummary
                )
            });
            if has_evidence
                && (query.exact_subject.is_none()
                    || query.platform.is_some()
                    || has_reference
                    || batches.len() >= 2)
            {
                break;
            }
        }
        let mut hits = rank_batches(batches);
        enrich_top_articles(query, &mut hits).await;
        hits
    };
    if !hits.is_empty() {
        store_cache(cache_key, hits.clone(), Instant::now());
    }
    hits
}

async fn enrich_top_articles(query: &SearchQuery, hits: &mut [WebSearchHit]) {
    let deadline = Instant::now() + ARTICLE_BUDGET;
    let mut pending = JoinSet::new();
    for (index, hit) in hits.iter().take(3).enumerate() {
        let Some(mut url) = public_result_url(&hit.url) else {
            continue;
        };
        if hit.snippet.chars().nth(139).is_some()
            || matches!(
                hit.source,
                "arxiv"
                    | "wikipedia_summary"
                    | "github_releases"
                    | "pypi"
                    | "npm"
                    | "crates_io"
                    | "frankfurter"
                    | "reddit"
            )
            || !article_url_allowed(&url)
        {
            continue;
        }
        if url.scheme() == "http" && url.set_scheme("https").is_err() {
            continue;
        }
        if !is_public_https(&url) {
            continue;
        }
        let anchors = extract_subject_tokens(&hit.title);
        pending.spawn(async move {
            let body = fetch_text(
                url.as_str(),
                BROWSER_UA,
                deadline,
                MAX_SEARCH_BODY_BYTES,
                true,
            )
            .await
            .ok()?;
            let excerpt = article_excerpt(&body)?;
            // A consent page or a generic wrapper may have paragraphs too.
            let text = excerpt.to_ascii_lowercase();
            anchors
                .iter()
                .any(|token| text.contains(token))
                .then_some((index, excerpt))
        });
        if pending.len() == 2 {
            break;
        }
    }
    while let Ok(Some(result)) = tokio::time::timeout_at(deadline.into(), pending.join_next()).await
    {
        if let Ok(Some((index, excerpt))) = result {
            add_article_excerpt(&mut hits[index], query.exact_subject.as_deref(), excerpt);
        }
    }
}

fn add_article_excerpt(hit: &mut WebSearchHit, exact_subject: Option<&str>, excerpt: String) {
    let snippet_chars = hit.snippet.chars().count();
    if excerpt.chars().count() <= snippet_chars
        || exact_subject.is_some_and(|subject| !contains_subject(&excerpt, subject))
    {
        return;
    }
    if hit.snippet.is_empty() || excerpt.contains(&hit.snippet) {
        hit.snippet = excerpt;
    } else {
        // A paragraph can qualify for the same topic without retaining the
        // specific fact supplied by the original indexed excerpt.
        hit.snippet.push('\n');
        hit.snippet.extend(
            excerpt
                .chars()
                .take(MAX_ARTICLE_CHARS.saturating_sub(snippet_chars + 1)),
        );
    }
}

fn has_detail(query: &SearchQuery, hits: &[WebSearchHit]) -> bool {
    hits.iter().any(|hit| {
        (hit.snippet.chars().count() >= 40 && !hit.title.contains(&hit.snippet))
            || (query.platform == Some(SocialPlatform::Bilibili) && hit.source == "bilibili")
            || matches!(
                hit.source,
                "github_releases" | "pypi" | "npm" | "crates_io" | "frankfurter" | "reddit"
            )
    })
}

async fn race_sources<Fut>(
    mut sources: impl Iterator<Item = SearchEngine>,
    cutoff: Instant,
    query: &SearchQuery,
    mut run: impl FnMut(SearchEngine) -> Fut,
) -> Vec<(SearchEngine, Vec<WebSearchHit>)>
where
    Fut: std::future::Future<Output = Result<(bool, Vec<WebSearchHit>), FailureKind>>
        + Send
        + 'static,
{
    let initial_deadline = tokio::time::Instant::from_std(cutoff);
    let mut deadline = initial_deadline;
    let mut pending = JoinSet::new();
    let mut batches = Vec::new();
    loop {
        while deadline == initial_deadline && pending.len() < PARALLEL_SOURCES {
            let Some(engine) = sources.next() else { break };
            let job = run(engine);
            pending.spawn(async move { (engine, job.await) });
        }
        let Ok(Some(result)) = tokio::time::timeout_at(deadline, pending.join_next()).await else {
            break;
        };
        let Ok((engine, outcome)) = result else {
            continue;
        };
        let health = match outcome {
            Ok((parsed_any, hits)) => {
                if !hits.is_empty() {
                    if has_detail(query, &hits) {
                        deadline = deadline.min(tokio::time::Instant::now() + EVIDENCE_GRACE);
                    }
                    batches.push((engine, hits));
                }
                if !parsed_any && should_penalize_empty(engine) {
                    Err(FailureKind::SilentEmpty)
                } else {
                    Ok(())
                }
            }
            Err(error) => Err(error),
        };
        mark_engine_outcome(engine, health, Instant::now());
    }
    batches.sort_by_key(|(engine, _)| *engine as usize);
    batches
}

fn rank_batches(batches: Vec<(SearchEngine, Vec<WebSearchHit>)>) -> Vec<WebSearchHit> {
    let ranked = batches
        .into_iter()
        .map(|(engine, hits)| (engine_weight(engine), hits))
        .collect();
    fuse_and_dedup_rrf(ranked, MAX_RESULTS)
}

fn engine_weight(engine: SearchEngine) -> f64 {
    match engine {
        SearchEngine::BilibiliHtml => 2.0,
        SearchEngine::Frankfurter
        | SearchEngine::GitHubReleases
        | SearchEngine::PyPi
        | SearchEngine::Npm
        | SearchEngine::CratesIo => WEIGHT_DIRECT_CLAIMANT,
        SearchEngine::MoeWiki | SearchEngine::WikipediaSummary => 2.0,
        SearchEngine::Arxiv => 1.6,
        SearchEngine::BingCn
        | SearchEngine::Baidu
        | SearchEngine::BingNews
        | SearchEngine::GoogleNewsRss
        | SearchEngine::HackerNews
        | SearchEngine::DuckDuckGoLite => WEIGHT_PRIMARY_SERP,
        _ => WEIGHT_SECONDARY_SERP,
    }
}

fn should_penalize_empty(engine: SearchEngine) -> bool {
    matches!(
        engine,
        SearchEngine::YahooJpHtml
            | SearchEngine::DuckDuckGoLite
            | SearchEngine::So360Html
            | SearchEngine::BingCn
            | SearchEngine::Baidu
            | SearchEngine::Gdelt
            | SearchEngine::Reddit
            | SearchEngine::MoeWiki
    )
}

fn lookup_cache(key: &str, now: Instant) -> Option<Vec<WebSearchHit>> {
    let mut guard = cache_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = guard.get_mut(key)?;
    if now.saturating_duration_since(entry.inserted_at) > CACHE_TTL {
        guard.remove(key);
        return None;
    }
    entry.last_used = entry.last_used.max(now);
    Some(entry.hits.clone())
}

fn store_cache(key: String, hits: Vec<WebSearchHit>, now: Instant) {
    let mut guard = cache_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.retain(|_, v| now.saturating_duration_since(v.inserted_at) <= CACHE_TTL);
    if !guard.contains_key(&key) && guard.len() >= CACHE_MAX_ENTRIES {
        if let Some(oldest_key) = guard
            .iter()
            .min_by_key(|(_, v)| v.last_used)
            .map(|(k, _)| k.clone())
        {
            guard.remove(&oldest_key);
        }
    }
    guard.insert(
        key,
        CacheEntry {
            hits,
            inserted_at: now,
            last_used: now,
        },
    );
}

async fn run_single_engine(
    engine: SearchEngine,
    query: &SearchQuery,
    deadline: Instant,
) -> Result<(bool, Vec<WebSearchHit>), FailureKind> {
    let engine_query = query.for_engine(engine);
    let encoded_query: String = form_urlencoded::byte_serialize(engine_query.as_bytes()).collect();
    let limit = CANDIDATES_PER_SOURCE;
    let mut raw_hits = match engine {
        SearchEngine::BilibiliHtml => {
            let url = format!("https://search.bilibili.com/all?keyword={encoded_query}");
            let body = fetch_bounded_text(&url, BROWSER_UA, deadline).await?;
            parse_bilibili_html(&body, limit)
        }
        SearchEngine::YahooJpHtml => {
            let url = format!("https://search.yahoo.co.jp/search?p={encoded_query}&ei=UTF-8");
            let body = fetch_bounded_text(&url, BROWSER_UA, deadline).await?;
            parse_yahoojp_html(&body, limit)
        }
        SearchEngine::DuckDuckGoLite => {
            let market = if contains_cjk(&query.keywords) {
                "cn-zh"
            } else {
                "us-en"
            };
            let url = format!("https://lite.duckduckgo.com/lite/?q={encoded_query}&kl={market}");
            let body = fetch_bounded_text(&url, BROWSER_UA, deadline).await?;
            parse_ddg_lite_html(&body, limit)
        }
        SearchEngine::BingCn | SearchEngine::ChineseReference => {
            let url = format!("https://cn.bing.com/search?q={encoded_query}&mkt=zh-CN&setlang=zh-hans&cc=CN&ensearch=0");
            let body = fetch_bounded_text(&url, BROWSER_UA, deadline).await?;
            let mut hits = parse_bing_html(&body, limit);
            if engine == SearchEngine::ChineseReference {
                hits.retain(|hit| {
                    Url::parse(&hit.url).ok().is_some_and(|url| {
                        url.host_str().is_some_and(|host| {
                            is_domain(host, "zhihu.com") || is_domain(host, "baike.baidu.com")
                        })
                    })
                });
                for hit in &mut hits {
                    hit.source = "bing_cn_reference";
                }
            }
            hits
        }
        SearchEngine::Baidu => {
            let url = format!("https://www.baidu.com/s?wd={encoded_query}&rn=10&ie=utf-8");
            let body = fetch_text(&url, BROWSER_UA, deadline, MAX_BAIDU_BODY_BYTES, false).await?;
            parse_baidu_html(&body, limit)
        }
        SearchEngine::BingNews => {
            let url = format!("https://www.bing.com/news/search?q={encoded_query}&format=rss&mkt=en-US&setlang=en-US");
            let body = fetch_bounded_text(&url, BROWSER_UA, deadline).await?;
            parse_rss_items(&body, "bing_news", limit)
        }
        SearchEngine::GoogleNewsRss => {
            let url = format!("https://news.google.com/rss/search?q={encoded_query}+when%3A14d&hl=en-US&gl=US&ceid=US:en");
            let body = fetch_bounded_text(&url, BROWSER_UA, deadline).await?;
            parse_rss_items(&body, "google_news", limit)
        }
        SearchEngine::HackerNews => {
            let since = unix_now().saturating_sub(21 * 86400);
            let url = format!("https://hn.algolia.com/api/v1/search?query={encoded_query}&tags=story&hitsPerPage={limit}&numericFilters=created_at_i%3E{since}%2Cpoints%3E4");
            let body = fetch_bounded_text(&url, APP_UA, deadline).await?;
            parse_hacker_news(&body, limit)
        }
        SearchEngine::So360Html => {
            let url = format!("https://www.so.com/s?q={encoded_query}&rn=10");
            let body = fetch_bounded_text(&url, BROWSER_UA, deadline).await?;
            parse_so360_html(&body, limit)
        }
        SearchEngine::WikipediaApi => {
            let host = if contains_cjk(&query.keywords) {
                "zh.wikipedia.org"
            } else {
                "en.wikipedia.org"
            };
            let url = format!("https://{host}/w/api.php?action=query&list=search&srsearch={encoded_query}&format=json&utf8=1&srlimit={limit}");
            let body = fetch_bounded_text(&url, APP_UA, deadline).await?;
            parse_wikipedia_json(&body, host, limit)
        }
        SearchEngine::Arxiv => {
            let url = format!("https://export.arxiv.org/api/query?search_query=all%3A{encoded_query}&max_results=6");
            let body = fetch_bounded_text(&url, APP_UA, deadline).await?;
            parse_arxiv(&body, limit)
        }
        SearchEngine::MoeWiki
        | SearchEngine::WikipediaSummary
        | SearchEngine::GitHubReleases
        | SearchEngine::PyPi
        | SearchEngine::Npm
        | SearchEngine::CratesIo
        | SearchEngine::Frankfurter
        | SearchEngine::Gdelt
        | SearchEngine::Reddit => sources::search(engine, query, deadline, limit).await?,
        SearchEngine::OpenMeteo | SearchEngine::Wttr => {
            unreachable!("weather uses a separate route")
        }
    };

    if engine == SearchEngine::Baidu {
        resolve_baidu_links(&mut raw_hits, query, deadline).await;
    }
    let parsed_any = !raw_hits.is_empty();
    let hits = if matches!(
        engine,
        SearchEngine::Frankfurter
            | SearchEngine::GitHubReleases
            | SearchEngine::PyPi
            | SearchEngine::Npm
            | SearchEngine::CratesIo
    ) {
        raw_hits
    } else {
        relevant_hits(query, raw_hits)
    };
    Ok((parsed_any, hits))
}

fn baidu_redirect_url(url: &Url) -> bool {
    url.host_str() == Some("www.baidu.com") && url.path() == "/link"
}

fn baidu_destination(raw: &str) -> Option<Url> {
    let mut url = public_result_url(raw)?;
    if !is_public_https(&url)
        || is_domain(url.host_str()?, "baidu.com") && url.path() == "/link"
        || url.host_str() == Some("wappass.baidu.com")
    {
        return None;
    }
    url.set_fragment(None);
    Some(url)
}

async fn resolve_baidu_links(hits: &mut [WebSearchHit], query: &SearchQuery, cutoff: Instant) {
    static CLIENT: OnceLock<Option<Client>> = OnceLock::new();
    let deadline = cutoff.min(Instant::now() + Duration::from_millis(650));
    let mut jobs = JoinSet::new();
    for (index, hit) in hits.iter_mut().enumerate() {
        let Ok(mut url) = Url::parse(&hit.url) else {
            continue;
        };
        if !is_public_https(&url) || !baidu_redirect_url(&url) {
            continue;
        }
        let Some(token) = url
            .query_pairs()
            .find(|(key, _)| key == "url")
            .map(|(_, value)| value.into_owned())
        else {
            continue;
        };
        if let Some(target) = baidu_destination(&token) {
            hit.url = target.into();
            continue;
        }
        // Only a fixed-host lookup of an opaque result ID. Read Location
        // without following it or forwarding the query, referrer or other parameters.
        if jobs.len() >= 2
            || token.is_empty()
            || token.len() > 1024
            || !token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'=' | b'~'))
            || query.exact_subject.as_deref().is_some_and(|subject| {
                !contains_subject(&hit.title, subject) && !contains_subject(&hit.snippet, subject)
            })
        {
            continue;
        }
        url.set_query(None);
        url.set_fragment(None);
        url.query_pairs_mut().append_pair("url", &token);
        jobs.spawn(async move {
            let client = CLIENT
                .get_or_init(|| {
                    Client::builder()
                        .dns_resolver(Arc::new(ProviderDns))
                        .referer(false)
                        .redirect(redirect::Policy::none())
                        .build()
                        .ok()
                })
                .as_ref()?;
            let response = client
                .get(url)
                .header("User-Agent", BROWSER_UA)
                .timeout(deadline.saturating_duration_since(Instant::now()))
                .send()
                .await
                .ok()?;
            if !response.status().is_redirection() {
                return None;
            }
            let target = baidu_destination(response.headers().get("Location")?.to_str().ok()?)?;
            Some((index, target))
        });
    }
    while let Ok(Some(result)) = tokio::time::timeout_at(deadline.into(), jobs.join_next()).await {
        if let Ok(Some((index, target))) = result {
            hits[index].url = target.into();
        }
    }
}

pub(crate) fn is_international_news(query: &str) -> bool {
    let lower = query.to_ascii_lowercase();
    let words: HashSet<_> = lower.split(|c: char| !c.is_ascii_alphanumeric()).collect();
    if ["news", "headlines", "breaking"]
        .iter()
        .any(|word| words.contains(word))
    {
        return true;
    }
    let has_news = ["新闻", "资讯", "头条", "热点", "报道"]
        .iter()
        .any(|word| query.contains(word));
    has_news
        && (["外网", "海外", "国际", "全球", "世界", "人工智能"]
            .iter()
            .any(|word| query.contains(word))
            || words
                .iter()
                .any(|word| word.len() >= 2 && word.bytes().all(|ch| ch.is_ascii_alphabetic())))
}

fn wants_paper(query: &str) -> bool {
    let lower = query.to_ascii_lowercase();
    query.contains("论文")
        || query.contains("预印本")
        || lower
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|word| matches!(word, "arxiv" | "paper" | "papers" | "preprint"))
}

fn news_terms(query: &str) -> String {
    let cleaned = [
        "国际",
        "外网",
        "海外",
        "全球",
        "人工智能",
        "今日",
        "今天",
        "近期",
        "最近",
        "最新",
        "新闻",
        "资讯",
        "热点",
        "头条",
    ]
    .iter()
    .fold(query.to_owned(), |text, phrase| {
        text.replace(
            phrase,
            if *phrase == "人工智能" {
                " AI "
            } else {
                " "
            },
        )
    });
    // Preserve authored Chinese phrases as a whole. CJK bigrams are relevance anchors.
    let terms = if contains_cjk(&cleaned) {
        cleaned
            .split_whitespace()
            .filter(|word| !is_current_year(word))
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        extract_subject_tokens(&cleaned)
            .into_iter()
            .filter(|word| !is_current_year(word))
            .collect::<Vec<_>>()
            .join(" ")
    };
    if terms.is_empty() {
        "world".into()
    } else {
        terms
    }
}

fn is_current_year(word: &str) -> bool {
    word.len() == 4
        && word.bytes().all(|b| b.is_ascii_digit())
        && current_date_ymd().starts_with(word)
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn extract_host_label(raw_url: &str) -> Option<String> {
    let parsed = url::Url::parse(raw_url.trim()).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    let clean = host.strip_prefix("www.").unwrap_or(&host);
    if clean.is_empty() {
        None
    } else {
        Some(clean.to_string())
    }
}

/// Formats search results into a concise, token-budgeted hidden reference block
/// ready for silent second-pass LLM grounding without ever exposing tool syntax.
#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn format_silent_search_context(query: &str, hits: &[WebSearchHit]) -> String {
    let clean = |value: &str| value.replace('[', "［").replace(']', "］");
    let mut out = format!("查询：{}\n", clean(query));
    for (index, hit) in hits.iter().enumerate() {
        let host = extract_host_label(&hit.url).unwrap_or_default();
        let reserved = (hits.len() - index - 1) * 215;
        let overhead = out.chars().count() + host.len() + hit.title.chars().count() + 95 + reserved;
        let max_excerpt = MAX_CONTEXT_CHARS.saturating_sub(overhead);
        let excerpt: String = hit.snippet.chars().take(max_excerpt).collect();
        let entry = json!({
            "source": clean(&host),
            "date": hit.pub_date.as_deref().map(clean),
            "title": clean(&hit.title),
            "excerpt": clean(&excerpt),
        })
        .to_string();
        if out.chars().count() + entry.chars().count() + 1 > MAX_CONTEXT_CHARS {
            break;
        }
        out.push_str(&entry);
        out.push('\n');
    }
    out.trim_end().to_owned()
}

pub(crate) fn sanitize_search_query(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .trim_matches(|c: char| matches!(c, '"' | '\'' | '“' | '”' | '「' | '」' | '[' | ']'))
        .chars()
        .filter(|c| !c.is_control())
        .take(140)
        .collect();
    cleaned.split_whitespace().collect::<Vec<&str>>().join(" ")
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) async fn quick_city_weather(hint_text: &str) -> Option<String> {
    let city = weather::extract_known_city(hint_text)?;
    let query = format!("{city} 今天天气");
    let location = weather::normalized_location(&query)?;
    let deadline = Instant::now() + Duration::from_millis(1500);
    let hit = tokio::time::timeout(Duration::from_millis(1500), weather::search(&location, deadline))
        .await
        .ok()??;
    let line = hit.snippet.lines().next().unwrap_or(&hit.snippet).trim();
    if line.is_empty() {
        None
    } else {
        Some(format!("{city}：{}", line.chars().take(80).collect::<String>()))
    }
}

fn contains_cjk(text: &str) -> bool {
    text.chars().any(|c| {
        ('\u{4E00}'..='\u{9FFF}').contains(&c)
            || ('\u{3400}'..='\u{4DBF}').contains(&c)
            || ('\u{3040}'..='\u{30FF}').contains(&c)
    })
}
