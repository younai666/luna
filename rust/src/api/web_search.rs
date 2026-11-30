use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use reqwest::{redirect, Client};
use serde_json::{json, Value};
use tokio::task::JoinSet;
use url::{form_urlencoded, Url};

use crate::provider_endpoint::{loopback_or_public, ProviderDns};

/// Maximum bytes read from a single free search response (512 KiB cap; accommodates YahooJP/360 HTML).
const MAX_SEARCH_BODY_BYTES: usize = 512 * 1024;
/// Maximum formatted context characters injected silently back into the LLM (token-budgeted).
const MAX_CONTEXT_CHARS: usize = 2_800;

/// Exponential-backoff multi-reason circuit breaker constants (distilled from `free-search-mcp`).
/// - Hard walls (CAPTCHA, 403/429, consent, region block) bench an engine on strike 1.
/// - Soft network blips (timeout, 5xx, reset) bench after 2 consecutive strikes.
/// - Silent empties bench primary SERP engines after 3 consecutive empties.
const SOFT_FAILURE_THRESHOLD: u8 = 2;
const SILENT_EMPTY_THRESHOLD: u8 = 3;
const BASE_COOLDOWN_SECS: u64 = 120;
const MAX_COOLDOWN_SECS: u64 = 1_800;

/// Short-TTL in-memory query cache to avoid redundant network hits on follow-up turns.
const CACHE_TTL: Duration = Duration::from_secs(300);
const CACHE_MAX_ENTRIES: usize = 64;
const SEARCH_BUDGET: Duration = Duration::from_millis(4800);
const SEARCH_REQUEST_BUDGET: Duration = Duration::from_millis(3000);
const EVIDENCE_GRACE: Duration = Duration::from_millis(260);
const PARALLEL_SOURCES: usize = 3;
const CANDIDATES_PER_SOURCE: usize = 18;
const MAX_RESULTS: usize = 6;

/// Weighted Reciprocal Rank Fusion constants (Cormack et al. 2009 / `free-search-mcp`).
const RRF_K: f64 = 60.0;
#[cfg(test)]
const WEIGHT_DIRECT_CLAIMANT: f64 = 5.0;
const WEIGHT_PRIMARY_SERP: f64 = 1.4;
const WEIGHT_SECONDARY_SERP: f64 = 1.0;

const BROWSER_UA: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const APP_UA: &str = "LunaCompanionApp/1.0 (Android; zero-key silent web lookup)";

/// Wall/CAPTCHA gate markers — any matching response immediately trips HardWall failover.
const GATE_MARKERS: &[&str] = &[
    "请输入验证码",
    "访问异常页面",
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
    YahooJpHtml = 0,
    DuckDuckGoLite = 1,
    GoogleNewsRss = 2,
    So360Html = 3,
    BingCnRss = 4,
    DuckDuckGoInstant = 5,
    WikipediaApi = 6,
    BilibiliHtml = 7,
    OpenMeteo = 8,
}

const ENGINE_COUNT: usize = 9;
const GENERAL_ENGINE_COUNT: usize = 7;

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
            // Exponential backoff: 120s -> 240s -> 480s -> 960s -> 1800s cap.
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
pub(crate) fn reset_search_state_for_test() {
    let mut h = health_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *h = [EngineHealth::default(); ENGINE_COUNT];
    let mut c = cache_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    c.clear();
}

fn search_client() -> Result<&'static Client, FailureKind> {
    static CLIENT: OnceLock<Result<Client, reqwest::Error>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            Client::builder()
                .no_proxy()
                .dns_resolver(Arc::new(ProviderDns))
                .connect_timeout(Duration::from_secs(2))
                .redirect(redirect::Policy::custom(|attempt| {
                    let url = attempt.url();
                    if attempt.previous().len() <= 3
                        && url.scheme() == "https"
                        && url.host().and_then(loopback_or_public) == Some(false)
                        && url.username().is_empty()
                        && url.password().is_none()
                    {
                        attempt.follow()
                    } else {
                        attempt.stop()
                    }
                }))
                .build()
        })
        .as_ref()
        .map_err(|_| FailureKind::SoftError)
}

/// Returns today's calendar date as `YYYY-MM-DD` (UTC+8 civil date)
/// without pulling in any external date crate.
#[flutter_rust_bridge::frb(ignore)]
pub fn current_date_ymd() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = (secs + 8 * 3600).div_euclid(86_400);
    // Howard Hinnant's branchless civil_from_days algorithm.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mut y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    if m <= 2 {
        y += 1;
    }
    format!("{y:04}-{m:02}-{d:02}")
}

/// Selects the optimal ordered engine pool based on query script (CJK vs Latin)
/// and intent (news/fresh vs general), ensuring zero-decoy full-query engines
/// from distinct upstream vendors lead the initial parallel 2-engine race.
pub(crate) fn select_engine_plan(query: &str) -> [SearchEngine; GENERAL_ENGINE_COUNT] {
    let is_cjk = contains_cjk(query);
    let is_news = looks_like_fresh_news(query);
    if is_news {
        if is_cjk {
            [
                SearchEngine::GoogleNewsRss,
                SearchEngine::YahooJpHtml,
                SearchEngine::So360Html,
                SearchEngine::DuckDuckGoLite,
                SearchEngine::BingCnRss,
                SearchEngine::DuckDuckGoInstant,
                SearchEngine::WikipediaApi,
            ]
        } else {
            [
                SearchEngine::DuckDuckGoLite,
                SearchEngine::YahooJpHtml,
                SearchEngine::GoogleNewsRss,
                SearchEngine::So360Html,
                SearchEngine::DuckDuckGoInstant,
                SearchEngine::BingCnRss,
                SearchEngine::WikipediaApi,
            ]
        }
    } else if is_cjk {
        [
            SearchEngine::YahooJpHtml,
            SearchEngine::So360Html,
            SearchEngine::DuckDuckGoLite,
            SearchEngine::GoogleNewsRss,
            SearchEngine::BingCnRss,
            SearchEngine::DuckDuckGoInstant,
            SearchEngine::WikipediaApi,
        ]
    } else {
        [
            SearchEngine::YahooJpHtml,
            SearchEngine::DuckDuckGoLite,
            SearchEngine::GoogleNewsRss,
            SearchEngine::DuckDuckGoInstant,
            SearchEngine::So360Html,
            SearchEngine::BingCnRss,
            SearchEngine::WikipediaApi,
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
    fn is_social(&self) -> bool {
        self.exact_subject.is_some() || self.platform.is_some()
    }

    fn sources(&self) -> Vec<SearchEngine> {
        use SearchEngine::*;
        if self.is_social() {
            return match self.platform {
                Some(SocialPlatform::X | SocialPlatform::Douyin) => {
                    vec![YahooJpHtml, So360Html, DuckDuckGoLite, BingCnRss]
                }
                _ => vec![
                    BilibiliHtml,
                    YahooJpHtml,
                    So360Html,
                    DuckDuckGoLite,
                    BingCnRss,
                ],
            };
        }
        let mut sources = select_engine_plan(&self.keywords).to_vec();
        if extract_weather_city(&self.keywords).is_some() {
            sources.insert(0, OpenMeteo);
        }
        sources
    }

    fn for_engine(&self, engine: SearchEngine) -> String {
        if engine == SearchEngine::BilibiliHtml {
            return self
                .exact_subject
                .as_deref()
                .unwrap_or(&self.keywords)
                .to_owned();
        }
        match self.platform {
            Some(platform) => format!("{} site:{}", self.keywords, platform.domain()),
            None => self.keywords.clone(),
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
    let candidates = query
        .sources()
        .into_iter()
        .filter(|&engine| is_engine_ready(engine, started));
    let hits = race_sources(candidates, |engine| {
        let query = query.clone();
        async move { run_single_engine(engine, &query, started + SEARCH_BUDGET).await }
    })
    .await;
    if !hits.is_empty() {
        store_cache(cache_key, hits.clone(), started);
    }
    hits
}

async fn race_sources<Fut>(
    mut sources: impl Iterator<Item = SearchEngine>,
    mut run: impl FnMut(SearchEngine) -> Fut,
) -> Vec<WebSearchHit>
where
    Fut: std::future::Future<Output = Result<(bool, Vec<WebSearchHit>), FailureKind>>
        + Send
        + 'static,
{
    let initial_deadline = tokio::time::Instant::now() + SEARCH_BUDGET;
    let mut deadline = initial_deadline;
    let mut pending = JoinSet::new();
    let mut batches = Vec::new();
    let mut weather_pending = false;
    loop {
        while deadline == initial_deadline && pending.len() < PARALLEL_SOURCES {
            let Some(engine) = sources.next() else { break };
            weather_pending |= engine == SearchEngine::OpenMeteo;
            let job = run(engine);
            pending.spawn(async move { (engine, job.await) });
        }
        let Ok(Some(result)) = tokio::time::timeout_at(deadline, pending.join_next()).await else {
            break;
        };
        let Ok((engine, outcome)) = result else {
            continue;
        };
        if engine == SearchEngine::OpenMeteo {
            weather_pending = false;
        }
        let health = match outcome {
            Ok((parsed_any, hits)) => {
                if !hits.is_empty() {
                    if engine == SearchEngine::OpenMeteo {
                        mark_engine_outcome(engine, Ok(()), Instant::now());
                        return hits;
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
        if !weather_pending && !batches.is_empty() {
            deadline = deadline.min(tokio::time::Instant::now() + EVIDENCE_GRACE);
        }
    }
    batches.sort_by_key(|(engine, _)| *engine as usize);
    let ranked = batches
        .into_iter()
        .map(|(engine, hits)| (engine_weight(engine), hits))
        .collect();
    fuse_and_dedup_rrf(ranked, MAX_RESULTS)
}

fn engine_weight(engine: SearchEngine) -> f64 {
    match engine {
        SearchEngine::BilibiliHtml => 2.0,
        SearchEngine::YahooJpHtml | SearchEngine::DuckDuckGoLite | SearchEngine::GoogleNewsRss => {
            WEIGHT_PRIMARY_SERP
        }
        _ => WEIGHT_SECONDARY_SERP,
    }
}

fn should_penalize_empty(engine: SearchEngine) -> bool {
    matches!(
        engine,
        SearchEngine::YahooJpHtml
            | SearchEngine::DuckDuckGoLite
            | SearchEngine::So360Html
            | SearchEngine::BingCnRss
    )
}

fn lookup_cache(key: &str, now: Instant) -> Option<Vec<WebSearchHit>> {
    let guard = cache_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = guard.get(key)?;
    if now.duration_since(entry.inserted_at) <= CACHE_TTL {
        Some(entry.hits.clone())
    } else {
        None
    }
}

fn store_cache(key: String, hits: Vec<WebSearchHit>, now: Instant) {
    let mut guard = cache_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.retain(|_, v| now.duration_since(v.inserted_at) <= CACHE_TTL);
    if guard.len() >= CACHE_MAX_ENTRIES {
        if let Some(oldest_key) = guard
            .iter()
            .min_by_key(|(_, v)| v.inserted_at)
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
    let raw_hits = match engine {
        SearchEngine::OpenMeteo => {
            let Some(city) = extract_weather_city(&query.keywords) else {
                return Ok((false, Vec::new()));
            };
            let weather = fetch_open_meteo_weather(&city, deadline).await;
            return Ok((weather.is_some(), weather.into_iter().collect()));
        }
        SearchEngine::BilibiliHtml => {
            let url = format!("https://search.bilibili.com/all?keyword={encoded_query}");
            let body = fetch_bounded_text(&url, BROWSER_UA, deadline).await?;
            if contains_gate_wall(&body) {
                return Err(FailureKind::HardWall);
            }
            parse_bilibili_html(&body, limit)
        }
        SearchEngine::YahooJpHtml => {
            // Google's organic index served keylessly via Yahoo! JAPAN (`free-search-mcp/yahoojp.rs`).
            let url = format!("https://search.yahoo.co.jp/search?p={encoded_query}&ei=UTF-8");
            let body = fetch_bounded_text(&url, BROWSER_UA, deadline).await?;
            if contains_gate_wall(&body) {
                return Err(FailureKind::HardWall);
            }
            parse_yahoojp_html(&body, limit)
        }
        SearchEngine::DuckDuckGoLite => {
            // Ultra-lightweight 23KB zero-JS DuckDuckGo Lite HTML SERP.
            let url = format!("https://lite.duckduckgo.com/lite/?q={encoded_query}");
            let (status, body) = fetch_bounded_text_with_status(&url, BROWSER_UA, deadline).await?;
            if status == 202 || contains_gate_wall(&body) {
                return Err(FailureKind::HardWall);
            }
            parse_ddg_lite_html(&body, limit)
        }
        SearchEngine::GoogleNewsRss => {
            let (hl, gl, ceid) = if contains_cjk(&query.keywords) {
                ("zh-CN", "CN", "CN:zh-Hans")
            } else {
                ("en-US", "US", "US:en")
            };
            let url = format!(
                "https://news.google.com/rss/search?q={encoded_query}&hl={hl}&gl={gl}&ceid={ceid}"
            );
            let body = fetch_bounded_text(&url, BROWSER_UA, deadline).await?;
            parse_rss_items(&body, "google_news", limit)
        }
        SearchEngine::So360Html => {
            let url = format!("https://www.so.com/s?q={encoded_query}&rn=10");
            let body = fetch_bounded_text(&url, BROWSER_UA, deadline).await?;
            if contains_gate_wall(&body) {
                return Err(FailureKind::HardWall);
            }
            parse_so360_html(&body, limit)
        }
        SearchEngine::BingCnRss => {
            let url = format!("https://cn.bing.com/search?format=rss&q={encoded_query}");
            let body = fetch_bounded_text(&url, BROWSER_UA, deadline).await?;
            parse_rss_items(&body, "bing_cn_rss", limit)
        }
        SearchEngine::DuckDuckGoInstant => {
            let url = format!(
                "https://api.duckduckgo.com/?q={encoded_query}&format=json&no_html=1&skip_disambig=1"
            );
            let body = fetch_bounded_text(&url, APP_UA, deadline).await?;
            parse_ddg_instant_json(&body)
        }
        SearchEngine::WikipediaApi => {
            let primary_host = if contains_cjk(&query.keywords) {
                "zh.wikipedia.org"
            } else {
                "en.wikipedia.org"
            };
            let url = format!(
                "https://{primary_host}/w/api.php?action=query&list=search&srsearch={encoded_query}&format=json&utf8=1&srlimit={limit}"
            );
            let body = fetch_bounded_text(&url, APP_UA, deadline).await?;
            let mut hits = parse_wikipedia_json(&body, primary_host);
            if hits.is_empty() && primary_host == "zh.wikipedia.org" {
                let en_url = format!(
                    "https://en.wikipedia.org/w/api.php?action=query&list=search&srsearch={encoded_query}&format=json&utf8=1&srlimit={limit}"
                );
                if let Ok(en_body) = fetch_bounded_text(&en_url, APP_UA, deadline).await {
                    hits = parse_wikipedia_json(&en_body, "en.wikipedia.org");
                }
            }
            hits
        }
    };

    let parsed_any = !raw_hits.is_empty();
    Ok((parsed_any, relevant_hits(query, raw_hits)))
}

fn relevant_hits(query: &SearchQuery, hits: Vec<WebSearchHit>) -> Vec<WebSearchHit> {
    let hits: Vec<_> = hits
        .into_iter()
        .filter_map(|mut hit| {
            let url = public_result_url(&hit.url)?;
            if query.platform.is_some_and(|platform| {
                social_content_key(&url).is_none_or(|(source, _)| source != platform)
            }) {
                return None;
            }
            hit.url = url.into();
            Some(hit)
        })
        .collect();
    if let Some(subject) = &query.exact_subject {
        let mut qualified: Vec<_> = hits
            .into_iter()
            .filter(|hit| {
                contains_subject(&hit.title, subject) || contains_subject(&hit.snippet, subject)
            })
            .collect();
        qualified.sort_by_key(|hit| !contains_subject(&hit.title, subject));
        qualified
    } else {
        filter_coherent_hits(&query.keywords, hits)
    }
}

fn contains_subject(text: &str, subject: &str) -> bool {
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
    hits.into_iter()
        .filter(|hit| {
            let hay = format!("{} {}", hit.title, hit.snippet).to_ascii_lowercase();
            anchors.iter().any(|tok| hay.contains(tok))
        })
        .collect()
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
        "info",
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
    host == domain
        || host
            .strip_suffix(domain)
            .is_some_and(|prefix| prefix.ends_with('.'))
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
                    "fbclid" | "gclid" | "spm" | "spm_id_from" | "from"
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
    let lower = body.to_ascii_lowercase();
    GATE_MARKERS
        .iter()
        .any(|marker| body.contains(marker) || lower.contains(marker))
}

fn looks_like_fresh_news(query: &str) -> bool {
    let lower = query.to_ascii_lowercase();
    query.contains("新闻")
        || query.contains("最新")
        || query.contains("今天")
        || query.contains("刚刚")
        || query.contains("热搜")
        || query.contains("发布")
        || query.contains("上映")
        || query.contains("价格")
        || query.contains("汇率")
        || query.contains("股价")
        || lower.contains("news")
        || lower.contains("latest")
        || lower.contains("today")
        || lower.contains("release")
        || lower.contains("price")
}

/// Extracts a clean city token when a search query is asking about live weather.
pub(crate) fn extract_weather_city(query: &str) -> Option<String> {
    let lower = query.to_ascii_lowercase();
    let is_weather = query.contains("天气")
        || query.contains("气温")
        || query.contains("温度")
        || lower.contains("weather")
        || lower.contains("forecast");
    if !is_weather {
        return None;
    }
    let mut stripped = query.to_string();
    for zh_word in [
        "交叉验证核实",
        "交叉验证",
        "核实",
        "今天",
        "明天",
        "现在",
        "实时",
        "当前",
        "天气",
        "预报",
        "气温",
        "温度",
        "怎么样",
        "多少度",
        "的",
    ] {
        stripped = stripped.replace(zh_word, " ");
    }
    const EN_WEATHER_STOPWORDS: &[&str] = &[
        "weather",
        "forecast",
        "temperature",
        "temp",
        "today",
        "tomorrow",
        "now",
        "right",
        "current",
        "currently",
        "in",
        "at",
        "of",
        "for",
        "the",
        "and",
        "is",
        "what",
        "whats",
        "how",
        "please",
        "check",
        "verify",
        "cross",
    ];
    let city = stripped
        .split(|c: char| {
            c.is_whitespace()
                || matches!(
                    c,
                    '?' | '？' | ',' | '，' | '.' | '。' | '!' | '！' | ':' | '：'
                )
        })
        .map(str::trim)
        .find(|tok| {
            !tok.is_empty() && !EN_WEATHER_STOPWORDS.contains(&tok.to_ascii_lowercase().as_str())
        })?;
    if city.chars().count() >= 2 && city.chars().count() <= 24 {
        Some(city.to_string())
    } else {
        None
    }
}

async fn fetch_open_meteo_weather(city: &str, deadline: Instant) -> Option<WebSearchHit> {
    let encoded_city: String = form_urlencoded::byte_serialize(city.as_bytes()).collect();
    let lang = if contains_cjk(city) { "zh" } else { "en" };
    let geo_url = format!(
        "https://geocoding-api.open-meteo.com/v1/search?name={encoded_city}&count=1&language={lang}&format=json"
    );
    let geo_body = fetch_bounded_text(&geo_url, APP_UA, deadline).await.ok()?;
    let geo_root: Value = serde_json::from_str(&geo_body).ok()?;
    let first = geo_root.get("results")?.as_array()?.first()?;
    let lat = first.get("latitude")?.as_f64()?;
    let lon = first.get("longitude")?.as_f64()?;
    let name = first.get("name").and_then(Value::as_str).unwrap_or(city);
    let country = first.get("country").and_then(Value::as_str).unwrap_or("");

    let forecast_url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat:.4}&longitude={lon:.4}&current=temperature_2m,relative_humidity_2m,apparent_temperature,weather_code,wind_speed_10m&daily=temperature_2m_max,temperature_2m_min&timezone=auto&forecast_days=2"
    );
    let wx_body = fetch_bounded_text(&forecast_url, APP_UA, deadline)
        .await
        .ok()?;
    let wx_root: Value = serde_json::from_str(&wx_body).ok()?;
    let cur = wx_root.get("current")?;
    let temp = cur.get("temperature_2m").and_then(Value::as_f64)?;
    let feels = cur
        .get("apparent_temperature")
        .and_then(Value::as_f64)
        .unwrap_or(temp);
    let humidity = cur
        .get("relative_humidity_2m")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let wind = cur
        .get("wind_speed_10m")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let code = cur.get("weather_code").and_then(Value::as_u64).unwrap_or(0);
    let cond = wmo_weather_desc(code);

    let hi = wx_root
        .get("daily")
        .and_then(|d| d.get("temperature_2m_max"))
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(Value::as_f64);
    let lo = wx_root
        .get("daily")
        .and_then(|d| d.get("temperature_2m_min"))
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(Value::as_f64);

    let range = match (lo, hi) {
        (Some(l), Some(h)) => format!("，今日区间 {l:.1}℃ ~ {h:.1}℃"),
        _ => String::new(),
    };
    let place = if country.is_empty() {
        name.to_string()
    } else {
        format!("{name}（{country}）")
    };
    Some(WebSearchHit {
        title: format!("{place}实时天气"),
        snippet: format!(
            "当前 {cond}，气温 {temp:.1}℃（体感 {feels:.1}℃），湿度 {humidity:.0}%，风速 {wind:.1} km/h{range}"
        ),
        url: "https://open-meteo.com".to_string(),
        pub_date: Some(current_date_ymd()),
        source: "open_meteo",
    })
}

fn wmo_weather_desc(code: u64) -> &'static str {
    match code {
        0 => "晴朗",
        1 => "大部晴朗",
        2 => "局部多云",
        3 => "阴天",
        45 | 48 => "有雾",
        51 | 53 | 55 => "毛毛雨",
        61 | 63 | 65 => "降雨",
        71 | 73 | 75 => "降雪",
        80 | 81 | 82 => "阵雨",
        95 | 96 | 99 => "雷阵雨",
        _ => "多云",
    }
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
    for hit in hits {
        let host = extract_host_label(&hit.url).unwrap_or_default();
        let entry = json!({
            "source": clean(&host),
            "date": hit.pub_date.as_deref().map(clean),
            "title": clean(&hit.title),
            "excerpt": clean(&hit.snippet),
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
    fetch_bounded_text_with_status(url, user_agent, deadline)
        .await
        .map(|(_, body)| body)
}

async fn fetch_bounded_text_with_status(
    url: &str,
    user_agent: &str,
    deadline: Instant,
) -> Result<(u16, String), FailureKind> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(FailureKind::SoftError);
    }
    let mut response = search_client()?
        .get(url)
        .timeout(remaining.min(SEARCH_REQUEST_BUDGET))
        .header("User-Agent", user_agent)
        .header(
            "Accept",
            "application/rss+xml, application/xml, application/json, text/html;q=0.9, */*;q=0.8",
        )
        .header("Accept-Language", "zh-CN,zh;q=0.9,en;q=0.8")
        .header("Accept-Encoding", "identity")
        .send()
        .await
        .map_err(|_| FailureKind::SoftError)?;
    let status = response.status().as_u16();
    match status {
        401 | 403 | 412 | 429 | 451 => return Err(FailureKind::HardWall),
        200..=299 => (),
        _ => return Err(FailureKind::SoftError),
    }
    let mut bytes = Vec::with_capacity(8192);
    while let Some(chunk) = response.chunk().await.map_err(|_| FailureKind::SoftError)? {
        let keep = chunk.len().min(MAX_SEARCH_BODY_BYTES - bytes.len());
        bytes.extend_from_slice(&chunk[..keep]);
        if bytes.len() == MAX_SEARCH_BODY_BYTES {
            break;
        }
    }
    Ok((status, String::from_utf8_lossy(&bytes).into_owned()))
}

/// Parses RSS 2.0 `<item>` entries cleanly (supports both Bing RSS and Google News RSS).
pub(crate) fn parse_rss_items(xml: &str, source: &'static str, limit: usize) -> Vec<WebSearchHit> {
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
            .map(|s| clean_snippet(&s, 280))
            .unwrap_or_default();
        // Google News RSS descriptions often just echo the title + publisher; drop redundant duplicates.
        let snippet = if !title.is_empty() && raw_desc == title {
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
                url,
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

/// Extracts a compact `YYYY-MM-DD` or short date token from RFC 2822 `<pubDate>`.
fn compact_rss_date(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    // RFC 2822 example: "Sat, 28 Nov 2026 14:30:00 GMT"
    let parts: Vec<&str> = trimmed.split_whitespace().collect();
    if parts.len() >= 4 {
        let day: u32 = parts[1].parse().ok()?;
        let month = match parts[2] {
            "Jan" => 1,
            "Feb" => 2,
            "Mar" => 3,
            "Apr" => 4,
            "May" => 5,
            "Jun" => 6,
            "Jul" => 7,
            "Aug" => 8,
            "Sep" => 9,
            "Oct" => 10,
            "Nov" => 11,
            "Dec" => 12,
            _ => return None,
        };
        let year: u32 = parts[3].parse().ok()?;
        if (2000..=2100).contains(&year) && (1..=31).contains(&day) {
            return Some(format!("{year:04}-{month:02}-{day:02}"));
        }
    }
    None
}

/// Parses 360 Search HTML (`li class="res-list"`) distilled from `free-search-mcp/so360.rs`.
pub(crate) fn parse_so360_html(html: &str, limit: usize) -> Vec<WebSearchHit> {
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
        let url = extract_attr(block, "data-mdurl")
            .or_else(|| extract_attr(block, "href"))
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
    let mut hits = Vec::new();
    for (start, _) in html.match_indices("<h3 class=\"bili-video-card__info--tit\"") {
        let before = &html[..start];
        let Some(anchor) = before.rfind("<a ") else {
            continue;
        };
        let Some(url) = extract_attr(&html[anchor..start], "href") else {
            continue;
        };
        let Some(url) = public_result_url(&url) else {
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
            .or_else(|| extract_attr(block, "href"))
            .unwrap_or_default();
        if url.contains("search.yahoo.co.jp") || url.contains("rdsig.yahoo.co.jp") {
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

/// Parses DuckDuckGo Lite HTML (`result-link` + `result-snippet` + `link-text`).
pub(crate) fn parse_ddg_lite_html(html: &str, limit: usize) -> Vec<WebSearchHit> {
    let mut results = Vec::new();
    let mut cursor = 0usize;

    while let Some(rel_start) = html[cursor..].find("result-link") {
        let marker = cursor + rel_start;
        let next_marker = html[marker + 11..]
            .find("result-link")
            .map(|n| marker + 11 + n)
            .unwrap_or_else(|| html.floor_char_boundary(marker + 3072));
        let block = &html[marker..next_marker];
        cursor = next_marker;

        let title = block
            .find('>')
            .and_then(|gt| {
                let end = block[gt + 1..].find("</a>")? + gt + 1;
                Some(clean_snippet(&block[gt + 1..end], 140))
            })
            .unwrap_or_default();
        if title.is_empty() {
            continue;
        }
        let snippet = extract_tag_inner_between(block, "result-snippet", "</td>")
            .map(|s| clean_snippet(s, 280))
            .unwrap_or_default();
        let display_url = extract_tag_inner_between(block, "link-text", "</span>")
            .map(|s| clean_snippet(s, 180))
            .unwrap_or_default();
        let url = if display_url.is_empty() {
            String::new()
        } else if display_url.starts_with("http") {
            display_url
        } else {
            format!("https://{display_url}")
        };

        results.push(WebSearchHit {
            title,
            snippet,
            url,
            pub_date: None,
            source: "ddg_lite",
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

fn extract_attr(block: &str, attr_name: &str) -> Option<String> {
    let pattern = format!("{attr_name}=\"");
    let idx = block.find(&pattern)?;
    let start = idx + pattern.len();
    let end = block[start..].find('"')? + start;
    let raw = decode_xml_entities(block[start..end].trim());
    if raw.starts_with("//") {
        Some(format!("https:{raw}"))
    } else if raw.starts_with("http://") || raw.starts_with("https://") {
        Some(raw)
    } else {
        None
    }
}

pub(crate) fn parse_wikipedia_json(body: &str, host: &str) -> Vec<WebSearchHit> {
    let Ok(root) = serde_json::from_str::<Value>(body) else {
        return Vec::new();
    };
    let Some(items) = root
        .get("query")
        .and_then(|q| q.get("search"))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for item in items {
        let title = item
            .get("title")
            .and_then(Value::as_str)
            .map(|s| clean_snippet(s, 120))
            .unwrap_or_default();
        let snippet = item
            .get("snippet")
            .and_then(Value::as_str)
            .map(|s| clean_snippet(s, 280))
            .unwrap_or_default();
        if title.is_empty() && snippet.is_empty() {
            continue;
        }
        let encoded_title: String = form_urlencoded::byte_serialize(title.as_bytes()).collect();
        out.push(WebSearchHit {
            title,
            snippet,
            url: format!("https://{host}/wiki/{encoded_title}"),
            pub_date: None,
            source: "wikipedia",
        });
    }
    out
}

pub(crate) fn parse_ddg_instant_json(body: &str) -> Vec<WebSearchHit> {
    let Ok(root) = serde_json::from_str::<Value>(body) else {
        return Vec::new();
    };
    let mut out = Vec::new();

    if let Some(ans) = root.get("Answer").and_then(Value::as_str) {
        let clean = clean_snippet(ans, 280);
        if !clean.is_empty() {
            out.push(WebSearchHit {
                title: "Instant Answer".to_string(),
                snippet: clean,
                url: String::new(),
                pub_date: None,
                source: "ddg",
            });
        }
    }

    let heading = root
        .get("Heading")
        .and_then(Value::as_str)
        .map(|s| clean_snippet(s, 120))
        .unwrap_or_default();
    if let Some(abs) = root.get("AbstractText").and_then(Value::as_str) {
        let clean = clean_snippet(abs, 300);
        if !clean.is_empty() {
            out.push(WebSearchHit {
                title: if heading.is_empty() {
                    "Summary".to_string()
                } else {
                    heading
                },
                snippet: clean,
                url: root
                    .get("AbstractURL")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                pub_date: None,
                source: "ddg",
            });
        }
    }

    if let Some(topics) = root.get("RelatedTopics").and_then(Value::as_array) {
        for topic in topics.iter().take(4) {
            if let Some(text) = topic.get("Text").and_then(Value::as_str) {
                let clean = clean_snippet(text, 240);
                if !clean.is_empty() {
                    out.push(WebSearchHit {
                        title: clean.chars().take(48).collect(),
                        snippet: clean,
                        url: topic
                            .get("FirstURL")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        pub_date: None,
                        source: "ddg",
                    });
                }
            }
        }
    }
    out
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

fn decode_xml_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'&' {
            if let Some(semi_rel) = input[i..].find(';') {
                if semi_rel <= 10 {
                    let entity = &input[i + 1..i + semi_rel];
                    let decoded = match entity {
                        "amp" => Some('&'),
                        "lt" => Some('<'),
                        "gt" => Some('>'),
                        "quot" => Some('"'),
                        "apos" => Some('\''),
                        "nbsp" => Some(' '),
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
        let prefix = "result-link>中文搜索</a> result-snippet>结果</td>";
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
    fn exponential_circuit_breaker_handles_hard_walls_soft_errors_and_recovery() {
        reset_search_state_for_test();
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

        // Second trip doubles cooldown (exponential backoff: 120s -> 240s).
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

    #[test]
    fn locale_and_intent_planner_and_weather_city_work_cleanly() {
        assert_eq!(
            select_engine_plan("今天最新AI新闻")[0],
            SearchEngine::GoogleNewsRss
        );
        assert_eq!(
            select_engine_plan("今天最新AI新闻")[1],
            SearchEngine::YahooJpHtml
        );
        assert_eq!(
            select_engine_plan("latest AI news")[0],
            SearchEngine::DuckDuckGoLite
        );
        assert_eq!(
            select_engine_plan("京都红叶攻略")[1],
            SearchEngine::So360Html
        );

        assert_eq!(
            extract_weather_city("东京今天天气怎么样").as_deref(),
            Some("东京")
        );
        assert_eq!(
            extract_weather_city("Tokyo weather today").as_deref(),
            Some("Tokyo")
        );
        assert_eq!(
            extract_weather_city("current weather in Beijing").as_deref(),
            Some("Beijing")
        );
        assert_eq!(
            extract_weather_city("Berlin forecast now").as_deref(),
            Some("Berlin")
        );
        assert_eq!(extract_weather_city("你今天开心吗"), None);
        assert!(contains_gate_wall("系统检测到异常，请输入验证码继续"));

        let ctx = format_silent_search_context(
            "Rust latest",
            &[WebSearchHit {
                title: "Rust 1.100.1".to_string(),
                snippet: "Fixes Iterator inference regression.".to_string(),
                url: "https://www.rust-lang.org/blog/2026/11/27/Rust-1.100.1.html".to_string(),
                pub_date: Some("2026-11-27".to_string()),
                source: "yahoo_jp",
            }],
        );
        assert!(ctx.contains("rust-lang.org"));
        assert!(ctx.contains("Fixes Iterator inference regression."));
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

    #[tokio::test]
    async fn first_evidence_skips_stalled_engines() {
        let candidates = [
            SearchEngine::BilibiliHtml,
            SearchEngine::So360Html,
            SearchEngine::YahooJpHtml,
        ];
        let hits = tokio::time::timeout(
            Duration::from_secs(2),
            race_sources(candidates.into_iter(), |engine| async move {
                if engine != SearchEngine::BilibiliHtml {
                    return std::future::pending().await;
                }
                Ok((
                    true,
                    vec![sample_hit(
                        "八股鱼",
                        "https://www.bilibili.com/video/BV14MWC6FEr9/",
                    )],
                ))
            }),
        )
        .await
        .expect("stalled engines must be cancelled after evidence grace");
        assert_eq!(hits.len(), 1);
    }

    #[tokio::test]
    #[ignore = "Makes public search requests; availability depends on the network and index"]
    async fn live_public_platform_lookup() {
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
            assert!(
                !hits.is_empty(),
                "public index did not return {subject} on {platform:?}"
            );
            assert!(hits
                .iter()
                .all(|hit| Url::parse(&hit.url).ok().is_some_and(|url| {
                    social_content_key(&url).is_some_and(|(source, _)| source == platform)
                        && (contains_subject(&hit.title, subject)
                            || contains_subject(&hit.snippet, subject))
                })));
        }
    }
}
