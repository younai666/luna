use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use reqwest::{redirect, Client};
use serde_json::json;
use tokio::task::JoinSet;
use url::{form_urlencoded, Url};

use crate::provider_endpoint::{loopback_or_public, ProviderDns, PublicWebDns};

#[cfg(test)]
mod live;
mod parsers;
mod sources;
mod weather;
use parsers::{
    article_excerpt, extract_attr, parse_arxiv, parse_baidu_html, parse_bing_html,
    parse_ddg_lite_html, parse_hacker_news, parse_wikipedia_json, unwrap_search_link,
};
pub(crate) use sources::currency_code;
pub(crate) use weather::{
    asks_for_weather, contains_detailed_location, has_known_weather_place, public_weather_place,
};

/// Bounded response reads; Baidu places some result cards after large inline assets.
const MAX_SEARCH_BODY_BYTES: usize = 512 * 1024;
const MAX_BAIDU_BODY_BYTES: usize = 1536 * 1024;
const CONNECT_BUDGET: Duration = Duration::from_millis(3800);
const ARTICLE_BUDGET: Duration = Duration::from_millis(2500);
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

const BROWSER_UA: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const APP_UA: &str = "Luna/1.0 (https://github.com/younai666/luna; public search)";

/// Wall/CAPTCHA gate markers — any matching response immediately trips HardWall failover.
const GATE_MARKERS: &[&str] = &[
    "请输入验证码",
    "访问异常页面",
    "百度安全验证",
    "Dejavu Release Version",
    "unusual traffic from your computer",
    "detected unusual traffic",
    "verify you are human",
    "captcha-delivery",
    "privacy.yahoo.co.jp/areacheck",
    "ご覧になろうとしているページは現在表示できません",
    "anomaly.js",
];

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

const ENGINE_HOSTS: &[&str] = &[
        "search.bilibili.com",
        "search.yahoo.co.jp",
        "lite.duckduckgo.com",
        "cn.bing.com",
        "www.bing.com",
        "www.baidu.com",
        "news.google.com",
        "hn.algolia.com",
        "www.so.com",
        "zh.wikipedia.org",
        "en.wikipedia.org",
        "export.arxiv.org",
        "geocoding-api.open-meteo.com",
        "api.open-meteo.com",
        "wttr.in",
        "zh.moegirl.org.cn",
        "github.com",
        "pypi.org",
        "registry.npmjs.org",
        "crates.io",
        "api.frankfurter.dev",
        "api.gdeltproject.org",
        "www.reddit.com",
    ];

fn search_client(articles: bool) -> Result<&'static Client, FailureKind> {
    static ENGINES: OnceLock<Client> = OnceLock::new();
    static ARTICLES: OnceLock<Client> = OnceLock::new();
    let slot = if articles { &ARTICLES } else { &ENGINES };
    if let Some(client) = slot.get() {
        return Ok(client);
    }
    let mut builder = Client::builder()
        .referer(false)
        .connect_timeout(CONNECT_BUDGET)
        .redirect(redirect::Policy::custom(move |attempt| {
            let url = attempt.url();
            if attempt.previous().len() <= 3
                && is_public_https(url)
                && (articles && article_url_allowed(url)
                    || !articles && url.host_str().is_some_and(|host| ENGINE_HOSTS.contains(&host))
                        && attempt.previous().first().is_some_and(|origin| {
                        origin.host() == url.host()
                            || (origin.host_str() == Some("cn.bing.com")
                                && url.host_str() == Some("www.bing.com"))
                    }))
            {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }));
    if articles {
        // On a CONNECT proxy the proxy resolves the hostname. Use the guarded
        // connector for links chosen by the web, and proxies for fixed engines.
        builder = builder.dns_resolver(Arc::new(PublicWebDns)).no_proxy();
    } else {
        builder = builder.dns_resolver(Arc::new(ProviderDns));
    }
    let client = builder.build().map_err(|_| FailureKind::SoftError)?;
    Ok(slot.get_or_init(|| client))
}

fn is_public_https(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port_or_known_default() == Some(443)
        && url.host().and_then(loopback_or_public) == Some(false)
        && url.username().is_empty()
        && url.password().is_none()
}

/// Calendar date in UTC+8 for requests without a device-local timestamp.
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
            return format!("{} site:reddit.com/r/", sources::reddit_terms(&self.keywords));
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
            let candidates = wave.iter().copied().filter(|&engine| is_engine_ready(engine, Instant::now()));
            let wave_deadline = if matches!(wave, [engine] if engine_weight(*engine) >= 2.0) {
                deadline.min(Instant::now() + DIRECT_SOURCE_BUDGET)
            } else {
                deadline
            };
            let next = race_sources(candidates, deadline, query, |engine| {
                let query = query.clone();
                async move { run_single_engine(engine, &query, wave_deadline).await }
            }).await;
            let has_evidence = next.iter().any(|(_, hits)| has_detail(query, hits));
            batches.extend(next);
            let has_reference = batches.iter().any(|(engine, _)| {
                matches!(engine, SearchEngine::MoeWiki | SearchEngine::WikipediaSummary)
            });
            if has_evidence && (query.exact_subject.is_none() || query.platform.is_some()
                || has_reference || batches.len() >= 2) {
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
            || matches!(hit.source, "arxiv" | "wikipedia_summary" | "github_releases" | "pypi" | "npm" | "crates_io" | "frankfurter" | "reddit")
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
            let body = fetch_text(url.as_str(), BROWSER_UA, deadline, MAX_SEARCH_BODY_BYTES, true)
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
            || matches!(hit.source, "github_releases" | "pypi" | "npm" | "crates_io" | "frankfurter" | "reddit")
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
    let ranked = batches.into_iter()
        .map(|(engine, hits)| (engine_weight(engine), hits))
        .collect();
    fuse_and_dedup_rrf(ranked, MAX_RESULTS)
}

fn engine_weight(engine: SearchEngine) -> f64 {
    match engine {
        SearchEngine::BilibiliHtml => 2.0,
        SearchEngine::Frankfurter | SearchEngine::GitHubReleases | SearchEngine::PyPi
        | SearchEngine::Npm | SearchEngine::CratesIo => WEIGHT_DIRECT_CLAIMANT,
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
            | SearchEngine::Gdelt | SearchEngine::Reddit | SearchEngine::MoeWiki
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
        SearchEngine::MoeWiki | SearchEngine::WikipediaSummary | SearchEngine::GitHubReleases
        | SearchEngine::PyPi | SearchEngine::Npm | SearchEngine::CratesIo | SearchEngine::Frankfurter
        | SearchEngine::Gdelt | SearchEngine::Reddit => sources::search(engine, query, deadline, limit).await?,
        SearchEngine::OpenMeteo | SearchEngine::Wttr => {
            unreachable!("weather uses a separate route")
        }
    };

    if engine == SearchEngine::Baidu {
        resolve_baidu_links(&mut raw_hits, query, deadline).await;
    }
    let parsed_any = !raw_hits.is_empty();
    let hits = if matches!(engine, SearchEngine::Frankfurter | SearchEngine::GitHubReleases
        | SearchEngine::PyPi | SearchEngine::Npm | SearchEngine::CratesIo)
    {
        raw_hits
    } else {
        relevant_hits(query, raw_hits)
    };
    Ok((parsed_any, hits))
}

fn relevant_hits(query: &SearchQuery, hits: Vec<WebSearchHit>) -> Vec<WebSearchHit> {
    let reddit = sources::reddit_requested(&query.keywords);
    let hits: Vec<_> = hits
        .into_iter()
        .filter_map(|mut hit| {
            let url = public_result_url(&hit.url)?;
            if is_listing(&url, &hit.title) || reddit && !sources::is_reddit_thread(&url) {
                return None;
            }
            if query.platform.is_some_and(|platform| {
                social_content_key(&url).is_none_or(|(source, _)| source != platform)
            }) {
                return None;
            }
            hit.url = url.into();
            Some(hit)
        })
        .collect();
    let exact_subject = if sources::moe_requested(query) || sources::wikipedia_requested(query) {
        Some(sources::wiki_subject(query))
    } else {
        query.exact_subject.as_deref()
    };
    if let Some(subject) = exact_subject {
        let mut qualified: Vec<_> = hits
            .into_iter()
            .filter(|hit| {
                contains_subject(&hit.title, subject) || contains_subject(&hit.snippet, subject)
            })
            .collect();
        qualified.sort_by_key(|hit| !contains_subject(&hit.title, subject));
        qualified
    } else {
        if reddit {
            filter_coherent_hits(&sources::reddit_terms(&query.keywords), hits)
        } else if is_international_news(&query.keywords) {
            filter_coherent_hits(&news_terms(&query.keywords), hits)
        } else {
            filter_coherent_hits(&query.keywords, hits)
        }
    }
}

fn contains_subject(text: &str, subject: &str) -> bool {
    if subject.is_empty() { return false; }
    if contains_cjk(subject) {
        let subject = compact_cjk_phrase(subject);
        !subject.is_empty() && compact_cjk_phrase(text).contains(&subject)
    } else {
        let text = text.to_ascii_lowercase();
        let subject = subject.to_ascii_lowercase();
        text.match_indices(&subject).any(|(start, _)| {
            let end = start + subject.len();
            (start == 0 || !text.as_bytes()[start - 1].is_ascii_alphanumeric())
                && (end == text.len() || !text.as_bytes()[end].is_ascii_alphanumeric())
        })
    }
}

fn compact_cjk_phrase(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Filters out off-topic / dictionary-hijacked results that share zero meaningful
/// subject tokens with the query (e.g. Bing RSS returning definitions of `"latest"`).
pub(crate) fn filter_coherent_hits(query: &str, hits: Vec<WebSearchHit>) -> Vec<WebSearchHit> {
    let anchors = extract_subject_tokens(query);
    if anchors.is_empty() {
        return hits;
    }
    let mut qualified: Vec<_> = hits
        .into_iter()
        .filter_map(|hit| {
            let title = hit.title.to_ascii_lowercase();
            let snippet = hit.snippet.to_ascii_lowercase();
            let score: usize = anchors
                .iter()
                .map(|token| {
                    let contains = |text: &str| {
                        if token.is_ascii() && token.len() <= 3 {
                            text.split(|ch: char| !ch.is_ascii_alphanumeric())
                                .any(|word| word == token)
                        } else {
                            text.contains(token)
                        }
                    };
                    2 * usize::from(contains(&title)) + usize::from(contains(&snippet))
                })
                .sum();
            (score > 0).then_some((score, hit))
        })
        .collect();
    qualified.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    qualified.into_iter().map(|(_, hit)| hit).collect()
}

fn extract_subject_tokens(query: &str) -> Vec<String> {
    const LATIN_STOPWORDS: &[&str] = &[
        "the",
        "and",
        "for",
        "with",
        "what",
        "when",
        "where",
        "who",
        "how",
        "why",
        "latest",
        "recent",
        "recently",
        "current",
        "currently",
        "today",
        "now",
        "new",
        "news",
        "stable",
        "version",
        "release",
        "released",
        "update",
        "price",
        "weather",
        "forecast",
        "about",
        "from",
        "into",
        "best",
        "top",
        "paper",
        "papers",
        "preprint",
        "info",
        "international",
        "global",
        "breaking",
        "headlines",
        "check",
        "find",
    ];
    let mut tokens: Vec<String> = Vec::new();

    // 1. Significant Latin / numeric tokens (>= 2 chars, excluding generic stopwords).
    for raw in query.split(|c: char| !c.is_alphanumeric()) {
        let lower = raw.to_ascii_lowercase();
        if lower.len() >= 2
            && lower.is_ascii()
            && !LATIN_STOPWORDS.contains(&lower.as_str())
            && !tokens.contains(&lower)
        {
            tokens.push(lower);
        }
    }

    // 2. Significant CJK character bigrams (stripping generic time/question words).
    let cleaned_cjk = query
        .replace("今天", " ")
        .replace("最新", " ")
        .replace("现在", " ")
        .replace("最近", " ")
        .replace("什么", " ")
        .replace("怎么样", " ")
        .replace("多少", " ")
        .replace("版本", " ")
        .replace("新闻", " ")
        .replace("天气", " ");
    for seg in cleaned_cjk.split_whitespace() {
        let cjk_chars: Vec<char> = seg
            .chars()
            .filter(|c| {
                ('\u{4E00}'..='\u{9FFF}').contains(c)
                    || ('\u{3400}'..='\u{4DBF}').contains(c)
                    || ('\u{3040}'..='\u{30FF}').contains(c)
            })
            .collect();
        if cjk_chars.len() >= 2 {
            for win in cjk_chars.windows(2) {
                let bg: String = win.iter().collect();
                if !tokens.contains(&bg) {
                    tokens.push(bg);
                }
            }
        }
    }

    tokens
}

/// Weighted Reciprocal Rank Fusion + canonical URL & fuzzy title deduplication
/// with field-wise snippet absorption (distilled from `free-search-mcp/rank.rs`).
pub(crate) fn fuse_and_dedup_rrf(
    batches: Vec<(f64, Vec<WebSearchHit>)>,
    limit: usize,
) -> Vec<WebSearchHit> {
    struct MergedSlot {
        hit: WebSearchHit,
        canon_url: String,
        norm_title: String,
        score: f64,
        first_seen: usize,
    }

    let mut slots: Vec<MergedSlot> = Vec::new();
    let mut seq = 0usize;

    for (weight, batch) in batches {
        let mut voted = HashSet::new();
        for (rank, hit) in batch.into_iter().enumerate() {
            if hit.title.is_empty() && hit.snippet.is_empty() {
                continue;
            }
            let rrf_vote = weight / (RRF_K + (rank as f64) + 1.0);
            let canon_url = canonicalize_url(&hit.url);
            let social = Url::parse(&hit.url)
                .ok()
                .is_some_and(|url| social_content_key(&url).is_some());
            let norm_title = if social {
                String::new()
            } else {
                normalize_title_key(&hit.title)
            };

            let matched_idx = slots.iter().position(|existing| {
                (!canon_url.is_empty() && existing.canon_url == canon_url)
                    || (!norm_title.is_empty()
                        && numeric_parts(&existing.hit.title).eq(numeric_parts(&hit.title))
                        && title_similarity(&existing.norm_title, &norm_title) >= 0.92)
            });

            if let Some(idx) = matched_idx {
                let slot = &mut slots[idx];
                if voted.insert(idx) {
                    slot.score += rrf_vote;
                }
                // Only merge metadata from the same document, not a similar headline.
                if slot.canon_url == canon_url {
                    if hit.snippet.chars().count() > slot.hit.snippet.chars().count() {
                        slot.hit.snippet = hit.snippet;
                    }
                    if slot.hit.pub_date.is_none() {
                        slot.hit.pub_date = hit.pub_date;
                    }
                }
            } else {
                voted.insert(slots.len());
                slots.push(MergedSlot {
                    hit,
                    canon_url,
                    norm_title,
                    score: rrf_vote,
                    first_seen: seq,
                });
                seq += 1;
            }
        }
    }

    slots.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.first_seen.cmp(&b.first_seen))
    });

    slots.into_iter().take(limit).map(|s| s.hit).collect()
}

fn numeric_parts(title: &str) -> impl Iterator<Item = &str> {
    title
        .split(|c: char| !c.is_ascii_digit())
        .filter(|part| !part.is_empty())
}

fn is_domain(host: &str, domain: &str) -> bool {
    let host = host.trim_end_matches('.');
    host == domain
        || host
            .strip_suffix(domain)
            .is_some_and(|prefix| prefix.ends_with('.'))
}

fn article_url_allowed(url: &Url) -> bool {
    let Some(host) = url.host_str() else { return false };
    !["arxiv.org", "news.google.com", "zhihu.com", "weixin.qq.com", "twitter.com", "x.com",
        "xiaohongshu.com", "bilibili.com", "douyin.com", "reddit.com"]
        .iter().any(|domain| is_domain(host, domain))
        && !baidu_redirect_url(url)
        && !url.query_pairs().any(|(key, _)| {
            matches!(key.to_ascii_lowercase().as_str(), "token" | "access_token" | "api_key" | "key"
                | "password" | "secret" | "auth" | "signature" | "session" | "sessionid")
        })
}

fn baidu_redirect_url(url: &Url) -> bool {
    url.host_str() == Some("www.baidu.com") && url.path() == "/link"
}

fn baidu_destination(raw: &str) -> Option<Url> {
    let mut url = public_result_url(raw)?;
    if !is_public_https(&url) || is_domain(url.host_str()?, "baidu.com") && url.path() == "/link"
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
        let Ok(mut url) = Url::parse(&hit.url) else { continue };
        if !is_public_https(&url) || !baidu_redirect_url(&url) {
            continue;
        }
        let Some(token) = url.query_pairs().find(|(key, _)| key == "url").map(|(_, value)| value.into_owned()) else {
            continue;
        };
        if let Some(target) = baidu_destination(&token) {
            hit.url = target.into();
            continue;
        }
        // Only a fixed-host lookup of an opaque result ID. Read Location
        // without following it or forwarding the query, referrer or other parameters.
        if jobs.len() >= 2 || token.is_empty() || token.len() > 1024
            || !token.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'=' | b'~'))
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
            let client = CLIENT.get_or_init(|| Client::builder()
                .dns_resolver(Arc::new(ProviderDns)).referer(false)
                .redirect(redirect::Policy::none()).build().ok()).as_ref()?;
            let response = client.get(url).header("User-Agent", BROWSER_UA)
                .timeout(deadline.saturating_duration_since(Instant::now())).send().await.ok()?;
            if !response.status().is_redirection() { return None; }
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

fn public_result_url(raw: &str) -> Option<Url> {
    let url = Url::parse(raw.trim()).ok()?;
    let host = url.host_str()?;
    if !matches!(url.scheme(), "https" | "http")
        || url.host().and_then(loopback_or_public) != Some(false)
        || !url.username().is_empty()
        || url.password().is_some()
        || is_domain(host, "search.yahoo.co.jp")
        || is_domain(host, "rdsig.yahoo.co.jp")
        || (is_domain(host, "so.com") && url.path() == "/s")
        || (is_domain(host, "bing.com") && url.path() == "/search")
    {
        return None;
    }
    Some(url)
}

fn is_listing(url: &Url, title: &str) -> bool {
    let path = url.path().trim_end_matches('/');
    let host = url.host_str().unwrap_or_default();
    let first = path.split('/').nth(1).unwrap_or_default();
    let title = title.trim();
    let homepage = matches!(path, "" | "/index.html" | "/index.htm" | "/home")
        && !url
            .query_pairs()
            .any(|(key, _)| matches!(key.as_ref(), "id" | "p" | "page_id" | "article"));
    homepage
        || matches!(
            first,
            "search" | "searchresults" | "tags" | "topics" | "categories" | "sitemap"
        )
        || (matches!(first, "tag" | "category" | "channel") && !is_domain(host, "wikipedia.org"))
        || (is_domain(host, "so.com") && path == "/ns")
        || (is_domain(host, "baidu.com") && host != "baijiahao.baidu.com" && path == "/s")
        || (is_domain(host, "zhihu.com") && matches!(first, "topic" | "people"))
        || matches!(
            title,
            "首页" | "主页" | "Home" | "Homepage" | "百度一下，你就知道"
        )
}

fn social_content_key(url: &Url) -> Option<(SocialPlatform, &str)> {
    let host = url.host_str()?;
    let parts = url.path_segments()?;
    let (platform, markers): (_, &[_]) = if is_domain(host, "bilibili.com") {
        (SocialPlatform::Bilibili, &["video", "read"])
    } else if is_domain(host, "x.com") || is_domain(host, "twitter.com") {
        (SocialPlatform::X, &["status"])
    } else if is_domain(host, "douyin.com") {
        (SocialPlatform::Douyin, &["video", "note"])
    } else {
        return None;
    };
    let mut ids = parts.skip_while(|part| !markers.contains(part));
    ids.next()?;
    let id = ids.next()?;
    let valid = match platform {
        SocialPlatform::Bilibili => {
            id.starts_with("BV") || id.starts_with("av") || id.starts_with("cv")
        }
        _ => id.bytes().all(|b| b.is_ascii_digit()),
    };
    (valid && id.len() >= 5 && id.bytes().all(|b| b.is_ascii_alphanumeric()))
        .then_some((platform, id))
}

fn canonicalize_url(raw: &str) -> String {
    let Some(url) = public_result_url(raw) else {
        return String::new();
    };
    if let Some((platform, id)) = social_content_key(&url) {
        return format!("{}/{}", platform.domain(), id);
    }
    let host = url.host_str().unwrap_or_default();
    let host = host.strip_prefix("www.").unwrap_or(host);
    let mut parameters: Vec<_> = url
        .query_pairs()
        .filter(|(key, _)| {
            !key.starts_with("utm_")
                && !matches!(
                    key.as_ref(),
                    "fbclid" | "gclid" | "msclkid" | "spm" | "spm_id_from" | "from" | "ocid"
                )
        })
        .collect();
    parameters.sort_unstable();
    let query = form_urlencoded::Serializer::new(String::new())
        .extend_pairs(parameters)
        .finish();
    let path = url.path().trim_end_matches('/');
    if query.is_empty() {
        format!("{host}{path}")
    } else {
        format!("{host}{path}?{query}")
    }
}

fn normalize_title_key(title: &str) -> String {
    title
        .chars()
        .filter(|c| {
            !c.is_ascii_punctuation()
                && !matches!(c, '，' | '。' | '：' | '—' | '｜' | '|' | '-' | '_')
        })
        .flat_map(char::to_lowercase)
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<&str>>()
        .join(" ")
}

/// Fast bi-gram Jaccard similarity (works uniformly for CJK & Latin titles with zero deps).
fn title_similarity(a: &str, b: &str) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    if a == b || a.contains(b) || b.contains(a) {
        let min_len = a.chars().count().min(b.chars().count()) as f64;
        let max_len = a.chars().count().max(b.chars().count()) as f64;
        if max_len > 0.0 && (min_len / max_len) >= 0.72 {
            return 1.0;
        }
    }
    let bigrams = |s: &str| -> Vec<(char, char)> {
        let chars: Vec<char> = s.chars().filter(|c| !c.is_whitespace()).collect();
        if chars.len() < 2 {
            return Vec::new();
        }
        let mut pairs: Vec<(char, char)> = chars.windows(2).map(|w| (w[0], w[1])).collect();
        pairs.sort_unstable();
        pairs.dedup();
        pairs
    };
    let ba = bigrams(a);
    let bb = bigrams(b);
    if ba.is_empty() || bb.is_empty() {
        return 0.0;
    }
    let inter = ba.iter().filter(|p| bb.binary_search(p).is_ok()).count();
    let union = ba.len() + bb.len() - inter;
    if union == 0 {
        0.0
    } else {
        (inter as f64) / (union as f64)
    }
}

fn contains_gate_wall(body: &str) -> bool {
    let head = &body[..body.floor_char_boundary(body.len().min(32 * 1024))];
    let lower = head.to_ascii_lowercase();
    GATE_MARKERS
        .iter()
        .any(|marker| head.contains(marker) || lower.contains(marker))
}

pub(crate) fn is_international_news(query: &str) -> bool {
    let lower = query.to_ascii_lowercase();
    let words: HashSet<_> = lower.split(|c: char| !c.is_ascii_alphanumeric()).collect();
    if ["news", "headlines", "breaking"].iter().any(|word| words.contains(word)) {
        return true;
    }
    let has_news = ["新闻", "资讯", "头条", "热点", "报道"]
        .iter().any(|word| query.contains(word));
    has_news && (["外网", "海外", "国际", "全球", "世界", "人工智能"]
        .iter().any(|word| query.contains(word))
        || words.iter().any(|word| word.len() >= 2 && word.bytes().all(|ch| ch.is_ascii_alphabetic())))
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

fn contains_cjk(text: &str) -> bool {
    text.chars().any(|c| {
        ('\u{4E00}'..='\u{9FFF}').contains(&c)
            || ('\u{3400}'..='\u{4DBF}').contains(&c)
            || ('\u{3040}'..='\u{30FF}').contains(&c)
    })
}

async fn fetch_bounded_text(
    url: &str,
    user_agent: &str,
    deadline: Instant,
) -> Result<String, FailureKind> {
    fetch_text(url, user_agent, deadline, MAX_SEARCH_BODY_BYTES, false).await
}

async fn fetch_text(
    raw_url: &str,
    user_agent: &str,
    deadline: Instant,
    limit: usize,
    articles: bool,
) -> Result<String, FailureKind> {
    let url = Url::parse(raw_url).map_err(|_| FailureKind::SoftError)?;
    if !is_public_https(&url)
        || (!articles
            && !url
                .host_str()
                .is_some_and(|host| ENGINE_HOSTS.contains(&host)))
    {
        return Err(FailureKind::SoftError);
    }
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(FailureKind::SoftError);
    }
    let language = if url.host_str().is_some_and(|host| {
        matches!(
            host,
            "www.bing.com"
                | "news.google.com"
                | "hn.algolia.com"
                | "en.wikipedia.org"
                | "export.arxiv.org"
        )
    }) {
        "en-US,en;q=0.9"
    } else {
        "zh-CN,zh;q=0.9,en;q=0.8"
    };
    let mut response = search_client(articles)?
        .get(url)
        .timeout(remaining.min(SEARCH_REQUEST_BUDGET))
        .header("User-Agent", user_agent)
        .header("Accept", if articles { "text/html, application/xhtml+xml;q=0.9" } else {
            "application/rss+xml, application/atom+xml, application/xml, application/json, text/html;q=0.9, */*;q=0.8"
        })
        .header("Accept-Language", language)
        .send()
        .await
        .map_err(|_| FailureKind::SoftError)?;
    match response.status().as_u16() {
        202 | 401 | 403 | 412 | 429 | 451 => return Err(FailureKind::HardWall),
        200..=299 => (),
        404 if !articles => return Ok(String::new()),
        300..=399
            if response
                .headers()
                .get("Location")
                .and_then(|value| value.to_str().ok())
                .is_some_and(|location| location.contains("wappass.baidu.com")) =>
        {
            return Err(FailureKind::HardWall)
        }
        _ => return Err(FailureKind::SoftError),
    }
    if articles
        && response
            .headers()
            .get("Content-Type")
            .and_then(|value| value.to_str().ok())
            .is_none_or(|value| {
                !value.starts_with("text/html") && !value.starts_with("application/xhtml+xml")
            })
    {
        return Err(FailureKind::SoftError);
    }
    let mut bytes = Vec::with_capacity(limit.min(8192));
    while let Some(chunk) = response.chunk().await.map_err(|_| FailureKind::SoftError)? {
        let keep = chunk.len().min(limit - bytes.len());
        bytes.extend_from_slice(&chunk[..keep]);
        if bytes.len() == limit {
            break;
        }
    }
    let body = String::from_utf8_lossy(&bytes).into_owned();
    if contains_gate_wall(&body) {
        return Err(FailureKind::HardWall);
    }
    Ok(body)
}

/// Parses RSS 2.0 `<item>` entries cleanly (supports both Bing RSS and Google News RSS).
pub(crate) fn parse_rss_items(xml: &str, source: &'static str, limit: usize) -> Vec<WebSearchHit> {
    if limit == 0 {
        return Vec::new();
    }
    let mut results = Vec::new();
    let mut cursor = 0usize;

    while let Some(rel_start) = xml[cursor..].find("<item>") {
        let item_start = cursor + rel_start + "<item>".len();
        let Some(rel_end) = xml[item_start..].find("</item>") else {
            break;
        };
        let block = &xml[item_start..item_start + rel_end];
        cursor = item_start + rel_end + "</item>".len();

        let title = extract_xml_tag(block, "title")
            .map(|s| clean_snippet(&s, 140))
            .unwrap_or_default();
        let raw_desc = extract_xml_tag(block, "description")
            .map(|s| clean_snippet(&decode_xml_entities(s), 300))
            .unwrap_or_default();
        // Google's single-article description is the linked headline and publisher.
        let repeated_title =
            !title.is_empty() && normalize_title_key(&raw_desc) == normalize_title_key(&title);
        let snippet = if repeated_title {
            String::new()
        } else {
            raw_desc
        };
        let url = extract_xml_tag(block, "link")
            .map(|s| decode_xml_entities(s.trim()))
            .unwrap_or_default();
        let pub_date = extract_xml_tag(block, "pubDate").and_then(compact_rss_date);

        if !title.is_empty() || !snippet.is_empty() {
            results.push(WebSearchHit {
                title,
                snippet,
                url: unwrap_search_link(&url),
                pub_date,
                source,
            });
            if results.len() >= limit {
                break;
            }
        }
    }
    results
}

fn compact_rss_date(raw: &str) -> Option<String> {
    chrono::DateTime::parse_from_rfc2822(raw.trim())
        .ok()
        .map(|date| date.date_naive().to_string())
}

/// Parses 360 Search HTML (`li class="res-list"`) distilled from `free-search-mcp/so360.rs`.
pub(crate) fn parse_so360_html(html: &str, limit: usize) -> Vec<WebSearchHit> {
    if limit == 0 {
        return Vec::new();
    }
    let mut results = Vec::new();
    let mut cursor = 0usize;

    while let Some(rel_start) = html[cursor..].find("res-list") {
        let marker = cursor + rel_start;
        let slice_end = html[marker..]
            .find("</li>")
            .map(|e| marker + e)
            .unwrap_or_else(|| html.floor_char_boundary(marker + 4096));
        let block = &html[marker..slice_end];
        cursor = slice_end;

        let title = extract_tag_inner_between(block, "<h3", "</h3>")
            .map(|s| clean_snippet(s, 140))
            .unwrap_or_default();
        if title.is_empty() {
            continue;
        }
        let snippet = extract_tag_inner_between(block, "class=\"res-desc", "</p>")
            .or_else(|| extract_tag_inner_between(block, "<p", "</p>"))
            .or_else(|| extract_tag_inner_between(block, "class=\"res-rich", "</div>"))
            .map(|s| clean_snippet(s, 280))
            .unwrap_or_default();
        let url = extract_tag_inner_between(block, "<h3", "</h3>")
            .and_then(|head| {
                head.find("<a ")
                    .and_then(|start| head[start..].split_once('>'))
            })
            .and_then(|(tag, _)| {
                extract_attr(tag, "data-mdurl").or_else(|| extract_attr(tag, "href"))
            })
            .map(|url| unwrap_search_link(&url))
            .unwrap_or_default();

        results.push(WebSearchHit {
            title,
            snippet,
            url,
            pub_date: None,
            source: "so360",
        });
        if results.len() >= limit {
            break;
        }
    }
    results
}

/// Search result cards are server-rendered on Bilibili's public search page.
fn parse_bilibili_html(html: &str, limit: usize) -> Vec<WebSearchHit> {
    if limit == 0 {
        return Vec::new();
    }
    let mut hits = Vec::new();
    for (start, _) in html.match_indices("<h3 class=\"bili-video-card__info--tit\"") {
        let before = &html[..start];
        let Some(anchor) = before.rfind("<a ") else {
            continue;
        };
        let Some(url) = extract_attr(&html[anchor..start], "href") else {
            continue;
        };
        let Some(url) = public_result_url(&unwrap_search_link(&url)) else {
            continue;
        };
        if !matches!(
            social_content_key(&url),
            Some((SocialPlatform::Bilibili, _))
        ) {
            continue;
        }
        let Some(title) = extract_tag_inner_between(&html[start..], "<h3", "</h3>") else {
            continue;
        };
        let title = clean_snippet(title, 140);
        if !title.is_empty() {
            hits.push(WebSearchHit {
                title,
                snippet: String::new(),
                url: url.into(),
                pub_date: None,
                source: "bilibili",
            });
        }
        if hits.len() >= limit {
            break;
        }
    }
    hits
}

/// Parses Yahoo! JAPAN organic Google-indexed HTML (`sw-Card Algo`, with `sw-CardBase` fallback).
pub(crate) fn parse_yahoojp_html(html: &str, limit: usize) -> Vec<WebSearchHit> {
    if limit == 0 {
        return Vec::new();
    }
    let mut results = Vec::new();
    let marker = if html.contains("sw-Card Algo") {
        "sw-Card Algo"
    } else {
        "sw-CardBase"
    };
    let mut cursor = 0usize;

    while let Some(rel_start) = html[cursor..].find(marker) {
        let start = cursor + rel_start;
        let next_card = html[start + marker.len()..]
            .find(marker)
            .map(|n| start + marker.len() + n)
            .unwrap_or_else(|| html.floor_char_boundary(start + 8192));
        let block = &html[start..next_card];
        cursor = next_card;

        let title = extract_tag_inner_between(block, "<h3", "</h3>")
            .map(|s| clean_snippet(s, 140))
            .or_else(|| {
                extract_tag_inner_between(block, "sw-Card__titleInner", "</a>")
                    .map(|s| clean_snippet(s, 140))
            })
            .unwrap_or_default();
        if title.is_empty() {
            continue;
        }
        let snippet = extract_tag_inner_between(block, "sw-Card__summary", "</p>")
            .or_else(|| extract_tag_inner_between(block, "sw-Card__summary", "</div>"))
            .map(|s| clean_snippet(s, 280))
            .unwrap_or_default();
        let url = block
            .find("sw-Card__titleInner")
            .and_then(|idx| {
                let open = block[..idx].rfind("<a ")?;
                let end = block[idx..].find('>')? + idx;
                extract_attr(&block[open..end], "href")
            })
            .or_else(|| {
                block.match_indices("<a ").find_map(|(i, _)| {
                    let (tag, _) = block[i..].split_once('>')?;
                    extract_attr(tag, "href").filter(|url| public_result_url(url).is_some())
                })
            })
            .map(|url| unwrap_search_link(&url))
            .unwrap_or_default();
        if public_result_url(&url).is_none() {
            continue;
        }

        results.push(WebSearchHit {
            title,
            snippet,
            url,
            pub_date: None,
            source: "yahoo_jp",
        });
        if results.len() >= limit {
            break;
        }
    }
    results
}

fn extract_tag_inner_between<'a>(
    block: &'a str,
    open_prefix: &str,
    close_tag: &str,
) -> Option<&'a str> {
    let start_tag = block.find(open_prefix)?;
    let content_start = block[start_tag..].find('>')? + start_tag + 1;
    let content_end = block[content_start..].find(close_tag)? + content_start;
    Some(&block[content_start..content_end])
}

fn extract_xml_tag<'a>(block: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = block.find(&open)? + open.len();
    let end = block[start..].find(&close)? + start;
    let mut inner = block[start..end].trim();
    if let Some(stripped) = inner
        .strip_prefix("<![CDATA[")
        .and_then(|s| s.strip_suffix("]]>"))
    {
        inner = stripped.trim();
    }
    Some(inner)
}

fn clean_snippet(raw: &str, max_chars: usize) -> String {
    let decoded = decode_xml_entities(raw);
    let stripped = strip_html_tags(&decoded);
    let normalized = stripped.split_whitespace().collect::<Vec<&str>>().join(" ");
    if normalized.chars().count() > max_chars {
        normalized.chars().take(max_chars).collect()
    } else {
        normalized
    }
}

fn strip_html_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

pub(super) fn decode_xml_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'&' {
            if let Some(semi_rel) = bytes[i..].iter().take(11).position(|&byte| byte == b';') {
                if semi_rel <= 10 {
                    let entity = &input[i + 1..i + semi_rel];
                    let decoded = match entity {
                        "amp" => Some('&'),
                        "lt" => Some('<'),
                        "gt" => Some('>'),
                        "quot" => Some('"'),
                        "apos" => Some('\''),
                        "nbsp" | "ensp" | "emsp" | "thinsp" => Some(' '),
                        _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                            u32::from_str_radix(&entity[2..], 16)
                                .ok()
                                .and_then(char::from_u32)
                        }
                        _ if entity.starts_with('#') => {
                            entity[1..].parse::<u32>().ok().and_then(char::from_u32)
                        }
                        _ => None,
                    };
                    if let Some(ch) = decoded {
                        out.push(ch);
                        i += semi_rel + 1;
                        continue;
                    }
                }
            }
        }
        if let Some(ch) = input[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_html_windows_respect_utf8_boundaries() {
        let prefix = "<a href='https://example.org/article' class='result-link'>中文搜索</a> <td class='result-snippet'>结果</td>";
        let html = format!(
            "{}{}{}",
            prefix,
            " ".repeat(3071 - prefix.len()),
            "中文".repeat(100)
        );
        assert!(!html.is_char_boundary(3072));
        let hits = parse_ddg_lite_html(&html, 5);
        assert_eq!(hits[0].title, "中文搜索");
        assert_eq!(hits[0].snippet, "结果");

        let prefix = "res-list><h3>中文标题</h3>";
        let html = format!("{}{}中文", prefix, " ".repeat(4095 - prefix.len()));
        assert!(!html.is_char_boundary(4096));
        assert_eq!(parse_so360_html(&html, 5)[0].title, "中文标题");
    }

    #[test]
    fn parses_rss_bing_html_and_so360_html_cleanly() {
        let rss = r#"<?xml version="1.0" encoding="utf-8" ?>
        <rss version="2.0"><channel>
          <item>
            <title><![CDATA[东京今天天气 &amp; 温度预报]]></title>
            <link>https://example.com/tokyo?a=1&amp;b=2</link>
            <pubDate>Sat, 28 Nov 2026 14:30:00 GMT</pubDate>
            <description>今天东京多云转晴，<b>18&#x2103;</b>，微风舒适。</description>
          </item>
        </channel></rss>"#;

        let hits = parse_rss_items(rss, "bing_cn_rss", 5);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title, "东京今天天气 & 温度预报");
        assert_eq!(hits[0].pub_date.as_deref(), Some("2026-11-28"));
        assert_eq!(hits[0].snippet, "今天东京多云转晴， 18℃ ，微风舒适。");

        let so360 = r#"<ul><li class="res-list"><h3><a data-mdurl="https://so.example.cn/news/1" href="https://www.so.com/link"><em>东京</em>晴空万里</a></h3><p class="res-desc">今日最高 18 度，适合散步。</p></li></ul>"#;
        let s_hits = parse_so360_html(so360, 5);
        assert_eq!(s_hits.len(), 1);
        assert_eq!(s_hits[0].title, "东京 晴空万里");
        assert_eq!(s_hits[0].url, "https://so.example.cn/news/1");
        assert!(s_hits[0].snippet.contains("18 度"));

        let yjp_html = r#"<div class="sw-Card Algo"><a class="sw-Card__titleInner" href="https://docs.flutter.dev/release"><h3>Flutter 3.50 Release Notes</h3></a><p class="sw-Card__summary">Flutter 3.50.1 is the latest stable release.</p></div>"#;
        let y_hits = parse_yahoojp_html(yjp_html, 5);
        assert_eq!(y_hits.len(), 1);
        assert_eq!(y_hits[0].title, "Flutter 3.50 Release Notes");
        assert!(y_hits[0].snippet.contains("3.50.1"));
        assert_eq!(y_hits[0].url, "https://docs.flutter.dev/release");

        let ddg_html = r#"<tr><td><a href="//duckduckgo.com/l/?uddg=..." class='result-link'>Flutter SDK Archive</a></td></tr><tr><td class='result-snippet'>Latest <b>Flutter</b> stable version is 3.50.1.</td></tr><tr><td><span class='link-text'>docs.flutter.dev/install/archive</span></td></tr>"#;
        let d_hits = parse_ddg_lite_html(ddg_html, 5);
        assert_eq!(d_hits.len(), 1);
        assert_eq!(d_hits[0].title, "Flutter SDK Archive");
        assert!(d_hits[0].snippet.contains("3.50.1"));
        assert_eq!(d_hits[0].url, "https://docs.flutter.dev/install/archive");
    }

    #[test]
    fn coherence_guard_rejects_off_topic_dictionary_hijacks() {
        let mixed = vec![
            WebSearchHit {
                title: "英語「latest」の意味・読み方".to_string(),
                snippet: "latest 最新の意味".to_string(),
                url: "https://ejje.weblio.jp/content/latest".to_string(),
                pub_date: None,
                source: "bing_cn_rss",
            },
            WebSearchHit {
                title: "Flutter 3.47 Decouples UI".to_string(),
                snippet: "Flutter 3.47 stable release announcement.".to_string(),
                url: "https://news.google.com/1".to_string(),
                pub_date: Some("2026-11-26".to_string()),
                source: "google_news",
            },
        ];
        let kept = filter_coherent_hits("latest stable Flutter version", mixed);
        assert_eq!(kept.len(), 1);
        assert!(kept[0].title.contains("Flutter 3.47"));
    }

    #[test]
    fn article_enrichment_keeps_the_exact_subject_and_the_indexed_explanation() {
        let mut hit = sample_hit("网络用语参考", "https://example.org/reference");
        let original = "爱你老己源自游戏中的腕豪台词。";
        hit.snippet = original.into();
        add_article_excerpt(
            &mut hit,
            Some("爱你老己"),
            "这是一个网络用语总览，不涉及所查询的具体概念。".repeat(20),
        );
        assert_eq!(hit.snippet, original);
        let addition = "人们用爱你老己表达自我关照，也会举出日常照顾自己的例子。";
        add_article_excerpt(&mut hit, Some("爱你老己"), addition.repeat(100));
        assert!(hit.snippet.starts_with(original));
        assert!(hit.snippet.contains(addition));
        assert_eq!(hit.snippet.chars().count(), MAX_ARTICLE_CHARS);
    }

    #[test]
    fn short_news_anchors_only_match_whole_words_and_specific_titles_rank_first() {
        let hits = filter_coherent_hits(
            "Anthropic AI",
            vec![
                sample_hit("New mail system", "https://example.org/mail"),
                sample_hit("AI investments", "https://example.org/investing"),
                sample_hit("Anthropic delays new AI model", "https://example.org/model"),
            ],
        );
        assert_eq!(hits.len(), 2);
        assert!(hits[0].title.starts_with("Anthropic"));
    }

    #[test]
    fn exponential_circuit_breaker_handles_hard_walls_soft_errors_and_recovery() {
        let t0 = Instant::now();

        // Hard wall (CAPTCHA/403/429) benches immediately on strike 1!
        mark_engine_outcome(SearchEngine::So360Html, Err(FailureKind::HardWall), t0);
        assert!(!is_engine_ready(
            SearchEngine::So360Html,
            t0 + Duration::from_secs(10)
        ));
        assert!(is_engine_ready(
            SearchEngine::So360Html,
            t0 + Duration::from_secs(BASE_COOLDOWN_SECS + 1)
        ));

        // A second failure within the next recovery cycle doubles cooldown.
        let t1 = t0 + Duration::from_secs(BASE_COOLDOWN_SECS + 2);
        mark_engine_outcome(SearchEngine::So360Html, Err(FailureKind::HardWall), t1);
        assert!(!is_engine_ready(
            SearchEngine::So360Html,
            t1 + Duration::from_secs(BASE_COOLDOWN_SECS + 30)
        ));
        assert!(is_engine_ready(
            SearchEngine::So360Html,
            t1 + Duration::from_secs(BASE_COOLDOWN_SECS * 2 + 1)
        ));

        // Soft error tolerates 1 blip, benches on 2nd consecutive failure, resets on success.
        mark_engine_outcome(SearchEngine::YahooJpHtml, Err(FailureKind::SoftError), t0);
        assert!(is_engine_ready(SearchEngine::YahooJpHtml, t0));
        mark_engine_outcome(SearchEngine::YahooJpHtml, Err(FailureKind::SoftError), t0);
        assert!(!is_engine_ready(
            SearchEngine::YahooJpHtml,
            t0 + Duration::from_secs(5)
        ));
        mark_engine_outcome(SearchEngine::YahooJpHtml, Ok(()), t0);
        assert!(is_engine_ready(SearchEngine::YahooJpHtml, t0));
    }

    #[test]
    fn rrf_fusion_ranks_consensus_and_direct_claimants_while_deduping_and_absorbing_snippets() {
        let direct = WebSearchHit {
            title: "东京实时天气".to_string(),
            snippet: "13.0℃ 晴朗".to_string(),
            url: "https://open-meteo.com".to_string(),
            pub_date: Some("2026-11-28".to_string()),
            source: "open_meteo",
        };
        let b1 = WebSearchHit {
            title: "Rust 2026 Release Notes".to_string(),
            snippet: "Short".to_string(),
            url: "https://www.rust-lang.org/blog/2026/".to_string(),
            pub_date: None,
            source: "bing_cn_rss",
        };
        let g1 = WebSearchHit {
            title: "Rust 2026 Release Notes".to_string(),
            snippet: "Detailed release notes with major performance gains.".to_string(),
            url: "https://rust-lang.org/blog/2026".to_string(),
            pub_date: Some("2026-11-27".to_string()),
            source: "google_news",
        };
        let fused = fuse_and_dedup_rrf(
            vec![
                (WEIGHT_DIRECT_CLAIMANT, vec![direct]),
                (WEIGHT_PRIMARY_SERP, vec![b1]),
                (WEIGHT_PRIMARY_SERP, vec![g1]),
            ],
            5,
        );
        // Direct claimant leads #1; duplicate Rust URL fused into #2 with richer snippet & date absorbed!
        assert_eq!(fused.len(), 2);
        assert_eq!(fused[0].source, "open_meteo");
        assert_eq!(fused[1].title, "Rust 2026 Release Notes");
        assert!(fused[1].snippet.contains("Detailed release notes"));
        assert_eq!(fused[1].pub_date.as_deref(), Some("2026-11-27"));
    }

    fn unscoped(keywords: &str) -> SearchQuery {
        SearchQuery {
            keywords: keywords.into(),
            exact_subject: None,
            platform: None,
            refresh: false,
        }
    }

    #[test]
    fn only_the_appropriate_locale_gets_a_regional_fallback() {
        use SearchEngine::*;
        let chinese = select_engine_plan(&unscoped("安阳甲骨文简介"));
        assert_eq!(chinese[0], &[BingCn, Baidu]);
        assert_eq!(chinese[1], &[So360Html, ChineseReference]);
        assert_eq!(chinese[2], &[MoeWiki, WikipediaSummary, WikipediaApi]);
        assert!(!chinese.iter().any(|wave| wave.contains(&YahooJpHtml)));
        for query in ["今天最新AI新闻", "latest AI news", "近期外网上的热点新闻"] {
            let waves = select_engine_plan(&unscoped(query));
            assert_eq!(waves[0], &[BingNews, GoogleNewsRss, HackerNews], "{query}");
            assert!(!waves
                .iter()
                .any(|wave| wave.contains(&YahooJpHtml) || wave.contains(&So360Html)));
        }
        let japanese = select_engine_plan(&unscoped("京都の紅葉"));
        assert_eq!(japanese.last().copied(), Some(&[YahooJpHtml][..]));
        let scientific = select_engine_plan(&unscoped("Raft distributed consensus paper"));
        assert_eq!(scientific[0][0], Arxiv);
    }

    #[test]
    fn lru_access_protects_an_entry_without_sliding_its_expiry() {
        let now = Instant::now();
        for n in 0..CACHE_MAX_ENTRIES {
            store_cache(
                format!("lru-{n}"),
                vec![sample_hit("evidence", "https://example.com/evidence")],
                now + Duration::from_secs(n as u64),
            );
        }
        let used = now + Duration::from_secs(CACHE_MAX_ENTRIES as u64);
        assert!(lookup_cache("lru-0", used).is_some());
        store_cache("lru-new".into(), Vec::new(), used);
        assert!(lookup_cache("lru-0", used).is_some());
        assert!(lookup_cache("lru-1", used).is_none());
        assert!(lookup_cache("lru-0", now + CACHE_TTL + Duration::from_secs(1)).is_none());
    }

    #[test]
    fn reddit_fallback_requires_an_actual_discussion() {
        let query = unscoped("Reddit Rust async traits");
        let hits = relevant_hits(&query, vec![
            sample_hit("About Reddit", "https://www.reddit.com/policies/info"),
            sample_hit("Reddit Rust", "https://www.reddit.com/r/rust/"),
            sample_hit("Rust async traits", "https://www.reddit.com/r/rust/comments/ab123/async_traits/"),
            sample_hit("Rust async traits", "https://notreddit.com/r/rust/comments/xy123/async_traits/"),
        ]);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].url.contains("/comments/ab123/"));
    }

    #[test]
    fn drops_homepages_and_listings_and_keeps_document_links() {
        let input = [
            "https://example.com/",
            "https://example.com/?utm_campaign=cats",
            "https://example.com/index.html",
            "https://example.com/search?q=cat",
            "https://www.zhihu.com/topic/123",
            "https://example.com/tags/cats",
            "https://www.baidu.com/s?wd=cat",
            "https://example.com/articles/cat",
            "https://baijiahao.baidu.com/s?id=123",
        ]
        .into_iter()
        .map(|url| sample_hit("cat", url))
        .collect();
        let hits = relevant_hits(&unscoped("cat"), input);
        assert_eq!(hits.len(), 2);
        assert!(hits[0].url.contains("articles/cat"));
        assert!(hits[1].url.contains("id=123"));
        for url in [
            "https://localhost/",
            "https://127.0.0.1/",
            "https://192.168.0.1/",
            "https://example.org:8443/",
            "https://user@example.org/",
        ] {
            assert!(!is_public_https(&Url::parse(url).unwrap()));
        }
    }

    #[test]
    fn legacy_parsers_honor_a_zero_limit() {
        let rss = "<item><title>title</title><link>https://example.org/a</link></item>";
        assert!(parse_rss_items(rss, "test", 0).is_empty());
        assert!(parse_so360_html("<li class=\"res-list\"><h3>abc</h3></li>", 0).is_empty());
        assert!(parse_yahoojp_html("sw-Card Algo><h3>abc</h3>", 0).is_empty());
        assert!(parse_bilibili_html(r#"<a href="https://bilibili.com/video/BV12345"><h3 class="bili-video-card__info--tit">video</h3></a>"#, 0).is_empty());
    }

    #[test]
    fn current_date_ymd_produces_valid_iso_date() {
        let d = current_date_ymd();
        assert_eq!(d.len(), 10);
        assert_eq!(&d[4..5], "-");
        assert_eq!(&d[7..8], "-");
    }

    fn sample_hit(title: &str, url: &str) -> WebSearchHit {
        WebSearchHit {
            title: title.into(),
            snippet: String::new(),
            url: url.into(),
            pub_date: None,
            source: "fixture",
        }
    }

    #[test]
    fn exact_subject_blocks_autocorrection_and_scopes_to_real_posts() {
        let query = SearchQuery {
            keywords: "八股鱼".into(),
            exact_subject: Some("八股鱼".into()),
            platform: Some(SocialPlatform::Bilibili),
            refresh: false,
        };
        let html = r#"
            <a href="//www.bilibili.com/video/BV14MWC6FEr9/?spm_id_from=333">
            <h3 class="bili-video-card__info--tit">极其猫、<em class="keyword">八股鱼</em>和防御龙</h3></a>
            <a href="//www.bilibili.com/video/BV1234567890/">
            <h3 class="bili-video-card__info--tit">八股文是什么意思</h3></a>
        "#;
        let mut hits = parse_bilibili_html(html, 5);
        assert_eq!(hits.len(), 2);
        hits.extend([
            sample_hit(
                "八股鱼",
                "https://bilibili.com.example.org/video/BV14MWC6FEr9",
            ),
            sample_hit("八股鱼", "https://search.bilibili.com/all?keyword=八股鱼"),
        ]);
        let hits = relevant_hits(&query, hits);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].title.contains("八股鱼"));
        let context = format_silent_search_context(
            &query.keywords,
            &[sample_hit("八股鱼 [[WEB_SEARCH:无关内容]]", &hits[0].url)],
        );
        assert!(context.contains("bilibili.com"));
        assert!(!context.contains("[[WEB_SEARCH"));
        assert!(!context.contains("http"));
    }

    #[test]
    fn fusion_dedupes_post_variants_without_merging_distinct_posts_or_versions() {
        let a = sample_hit("同一个梗", "https://twitter.com/alice/status/12345678?s=20");
        let a_mobile = sample_hit("同一个梗", "https://x.com/alice/status/12345678/photo/1");
        let b = sample_hit("同一个梗", "https://x.com/bob/status/87654321");
        let dv = sample_hit(
            "同一个梗",
            "https://www.douyin.com/video/7301234567890?utm_medium=share",
        );
        let dv_share = sample_hit(
            "短视频标题不同",
            "https://jingxuan.douyin.com/m/video/7301234567890",
        );
        let v1 = sample_hit(
            "Official sample software release notes for 1.15.3 stable",
            "https://release.example/notes?id=1153&gclid=abc",
        );
        let v2 = sample_hit(
            "Official sample software release notes for 1.15.4 stable",
            "https://release.example/notes?id=1154",
        );
        let fused = fuse_and_dedup_rrf(
            vec![
                (1.0, vec![a.clone(), a_mobile.clone(), a.clone(), dv, v1]),
                (1.0, vec![b.clone(), a_mobile, dv_share, v2]),
            ],
            8,
        );
        assert_eq!(fused.len(), 5);
        assert_eq!(canonicalize_url(&fused[0].url), canonicalize_url(&a.url));
        assert!(fused.iter().any(|hit| hit.url == b.url));
        assert_eq!(
            fused
                .iter()
                .filter(|hit| hit.url.contains("release.example"))
                .count(),
            2
        );
    }

    #[test]
    fn source_shaping_keeps_authority_and_denies_private_baidu_targets() {
        let a = sample_hit("thin", "https://example.org/a");
        let d = sample_hit("the origin", "https://example.org/source");
        let hits = rank_batches(vec![(SearchEngine::BingCn, vec![a]), (SearchEngine::GitHubReleases, vec![d.clone()])]);
        assert_eq!(hits[0], d);
        for rejected in ["http://public.example/path", "https://localhost/foo", "https://169.254.169.254/data",
            "https://user:pwd@public.example/path", "https://public.example:8443/path", "https://www.baidu.com/link?url=id"] {
            assert!(baidu_destination(rejected).is_none(), "{rejected}");
        }
        let target = baidu_destination("https://example.org/article?utm_source=baidu#fragment").unwrap();
        assert_eq!(canonicalize_url(target.as_str()), "example.org/article");
        let bilibili = SearchQuery { platform: Some(SocialPlatform::Bilibili), ..unscoped("八股鱼") };
        let mut item = sample_hit("八股鱼", "https://www.bilibili.com/video/BV14MWC6FEr9/");
        item.source = "bilibili";
        assert!(has_detail(&bilibili, &[item]));
    }

    #[tokio::test]
    async fn first_evidence_skips_stalled_engines() {
        let candidates = [
            SearchEngine::BilibiliHtml,
            SearchEngine::So360Html,
            SearchEngine::YahooJpHtml,
        ];
        let hits = tokio::time::timeout(
            Duration::from_secs(2),
            race_sources(
                candidates.into_iter(),
                Instant::now() + SEARCH_BUDGET,
                &unscoped("八股鱼"),
                |engine| async move {
                    if engine != SearchEngine::BilibiliHtml {
                        return std::future::pending().await;
                    }
                    let mut evidence =
                        sample_hit("八股鱼", "https://www.bilibili.com/video/BV14MWC6FEr9/");
                    evidence.snippet =
                        "A long enough body of useful evidence from this source to end the race."
                            .into();
                    Ok((true, vec![evidence]))
                },
            ),
        )
        .await
        .expect("stalled engines must be cancelled after evidence grace");
        assert_eq!(hits.len(), 1);
    }

    #[tokio::test]
    #[ignore = "Makes public search requests; availability depends on the network and index"]
    async fn live_public_platform_lookup() {
        let mut missing = Vec::new();
        for (platform, subject) in [
            (SocialPlatform::Bilibili, "八股鱼"),
            (SocialPlatform::Bilibili, "冷崩冷崩一冷崩"),
            (SocialPlatform::X, "冷崩冷崩一冷崩"),
            (SocialPlatform::Douyin, "我这窝囊的前半生"),
        ] {
            let query = SearchQuery {
                keywords: subject.into(),
                exact_subject: Some(subject.into()),
                platform: Some(platform),
                refresh: true,
            };
            let start = Instant::now();
            let hits = search_web_silently(&query).await;
            println!(
                "{platform:?} {subject}: {} hits in {} ms",
                hits.len(),
                start.elapsed().as_millis()
            );
            if hits.is_empty() {
                missing.push((platform, subject));
                continue;
            }
            assert!(hits
                .iter()
                .all(|hit| Url::parse(&hit.url).ok().is_some_and(|url| {
                    social_content_key(&url).is_some_and(|(source, _)| source == platform)
                        && (contains_subject(&hit.title, subject)
                            || contains_subject(&hit.snippet, subject))
                })));
        }
        assert!(
            missing.is_empty(),
            "public index returned no matching posts: {missing:?}"
        );
    }
}
