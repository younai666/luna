use std::collections::HashMap;
use std::io::Read;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::Value;
use url::form_urlencoded;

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
const SEARCH_BUDGET: Duration = Duration::from_secs(9);
const SEARCH_REQUEST_BUDGET: Duration = Duration::from_secs(5);

/// Weighted Reciprocal Rank Fusion constants (Cormack et al. 2009 / `free-search-mcp`).
const RRF_K: f64 = 60.0;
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
}

const ENGINE_COUNT: usize = 7;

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

pub(crate) fn mark_engine_outcome(engine: SearchEngine, outcome: Result<(), FailureKind>, now: Instant) {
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

#[flutter_rust_bridge::frb(ignore)]
fn fast_search_agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(3))
            .timeout_read(SEARCH_REQUEST_BUDGET)
            .timeout_write(SEARCH_REQUEST_BUDGET)
            .max_idle_connections(12)
            .redirects(3)
            .build()
    })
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
pub(crate) fn select_engine_plan(query: &str) -> [SearchEngine; ENGINE_COUNT] {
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

/// Performs a zero-API-key, silent, multi-engine web search combining the best
/// patterns of `free-search-mcp` and `dsh-grok-search` (`grok-search-rs`):
///
/// 1. 5-minute in-memory TTL cache (0ms repeat lookups).
/// 2. Direct-claimant fast path for live weather via Open-Meteo (zero-key official forecast).
/// 3. Parallel 2-engine quorum race across distinct healthy vendors via `std::thread::scope`
///    + Weighted Reciprocal Rank Fusion (RRF) & canonical-URL / fuzzy-title deduplication.
/// 4. Automatic exponential-backoff circuit-breaker failover across 7 free engines
///    (Bing CN RSS, Google News RSS, 360 Search, Bing Global RSS, Bing HTML,
///     DuckDuckGo Instant, and permanent Wikipedia Open API fallback floor).
#[flutter_rust_bridge::frb(ignore)]
pub fn search_web_silently(raw_query: &str, max_results: usize) -> Vec<WebSearchHit> {
    let query = sanitize_search_query(raw_query);
    if query.is_empty() {
        return Vec::new();
    }
    let limit = max_results.clamp(1, 8);
    let now = Instant::now();
    let cache_key = query.to_ascii_lowercase();

    // 1. Short-TTL cache lookup (0ms on follow-up turns).
    if let Some(cached) = lookup_cache(&cache_key, now) {
        return cached.into_iter().take(limit).collect();
    }

    let encoded: String = form_urlencoded::byte_serialize(query.as_bytes()).collect();
    let mut ranked_batches: Vec<(f64, Vec<WebSearchHit>)> = Vec::new();
    let deadline = now + SEARCH_BUDGET;
    let weather_city = extract_weather_city(&query);

    // 3. Build healthy candidate queue in locale/intent priority order.
    let plan = select_engine_plan(&query);
    let mut healthy_queue: Vec<SearchEngine> = plan
        .iter()
        .copied()
        .filter(|&e| is_engine_ready(e, now))
        .collect();
    // Always guarantee Wikipedia permanent fallback sits at the end even if benched.
    if !healthy_queue.contains(&SearchEngine::WikipediaApi) {
        healthy_queue.push(SearchEngine::WikipediaApi);
    }

    // 4. Parallel 2-engine primary hedge race across distinct healthy providers.
    let first_wave_len = healthy_queue.len().min(2);
    let (first_wave, remaining) = healthy_queue.split_at(first_wave_len);

    let (wave_results, weather_hit) = std::thread::scope(|scope| {
        let weather = weather_city.as_deref().map(|city| {
            scope.spawn(move || fetch_open_meteo_weather(city, deadline))
        });
        let handles: Vec<_> = first_wave
            .iter()
            .map(|&engine| {
                let query = &query;
                let encoded = &encoded;
                scope.spawn(move || {
                    let result = run_single_engine(engine, query, encoded, limit, deadline);
                    (engine, result)
                })
            })
            .collect();
        let results: Vec<_> = handles.into_iter().filter_map(|h| h.join().ok()).collect();
        let weather_hit = weather.and_then(|task| task.join().ok().flatten());
        (results, weather_hit)
    });
    let has_weather = weather_hit.is_some();
    if let Some(hit) = weather_hit {
        ranked_batches.push((WEIGHT_DIRECT_CLAIMANT, vec![hit]));
    }

    let mut total_serp_hits = 0usize;
    let mut distinct_serp_engines = 0usize;
    for (engine, outcome) in wave_results {
        match outcome {
            Ok(found) if !found.is_empty() => {
                mark_engine_outcome(engine, Ok(()), now);
                total_serp_hits += found.len();
                distinct_serp_engines += 1;
                ranked_batches.push((engine_weight(engine), found));
            }
            Ok(_) => {
                if should_penalize_empty(engine) {
                    mark_engine_outcome(engine, Err(FailureKind::SilentEmpty), now);
                }
            }
            Err(kind) => {
                mark_engine_outcome(engine, Err(kind), now);
            }
        }
    }

    // 5. Ordered sequential failover down the remaining chain until we reach a strong
    //    multi-engine quorum (>= 4 hits and >= 2 independent SERP engines unless direct weather hit).
    if total_serp_hits < 4 || (distinct_serp_engines < 2 && !has_weather) {
        for &engine in remaining {
            if (total_serp_hits >= 4 && (distinct_serp_engines >= 2 || has_weather))
                || Instant::now() >= deadline
            {
                break;
            }
            // Skip DuckDuckGo/Wikipedia when direct weather and two SERP hits are available.
            if has_weather
                && total_serp_hits >= 2
                && matches!(
                    engine,
                    SearchEngine::DuckDuckGoInstant | SearchEngine::WikipediaApi
                )
            {
                break;
            }
            match run_single_engine(engine, &query, &encoded, limit, deadline) {
                Ok(found) if !found.is_empty() => {
                    mark_engine_outcome(engine, Ok(()), now);
                    total_serp_hits += found.len();
                    distinct_serp_engines += 1;
                    ranked_batches.push((engine_weight(engine), found));
                }
                Ok(_) => {
                    if should_penalize_empty(engine) {
                        mark_engine_outcome(engine, Err(FailureKind::SilentEmpty), now);
                    }
                }
                Err(kind) => {
                    mark_engine_outcome(engine, Err(kind), now);
                }
            }
        }
    }

    // 6. Fuse & deduplicate across engines via Weighted RRF + canonical URL / fuzzy title absorption.
    let fused = fuse_and_dedup_rrf(ranked_batches, limit);
    if !fused.is_empty() {
        store_cache(cache_key, fused.clone(), now);
    }
    fused
}

fn engine_weight(engine: SearchEngine) -> f64 {
    match engine {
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

fn run_single_engine(
    engine: SearchEngine,
    query: &str,
    encoded_query: &str,
    limit: usize,
    deadline: Instant,
) -> Result<Vec<WebSearchHit>, FailureKind> {
    let raw_hits = match engine {
        SearchEngine::YahooJpHtml => {
            // Google's organic index served keylessly via Yahoo! JAPAN (`free-search-mcp/yahoojp.rs`).
            let url = format!("https://search.yahoo.co.jp/search?p={encoded_query}&ei=UTF-8");
            let body = fetch_bounded_text(&url, BROWSER_UA, deadline)?;
            if contains_gate_wall(&body) {
                return Err(FailureKind::HardWall);
            }
            parse_yahoojp_html(&body, limit)
        }
        SearchEngine::DuckDuckGoLite => {
            // Ultra-lightweight 23KB zero-JS DuckDuckGo Lite HTML SERP.
            let url = format!("https://lite.duckduckgo.com/lite/?q={encoded_query}");
            let (status, body) = fetch_bounded_text_with_status(&url, BROWSER_UA, deadline)?;
            if status == 202 || contains_gate_wall(&body) {
                return Err(FailureKind::HardWall);
            }
            parse_ddg_lite_html(&body, limit)
        }
        SearchEngine::GoogleNewsRss => {
            let (hl, gl, ceid) = if contains_cjk(query) {
                ("zh-CN", "CN", "CN:zh-Hans")
            } else {
                ("en-US", "US", "US:en")
            };
            let url = format!(
                "https://news.google.com/rss/search?q={encoded_query}&hl={hl}&gl={gl}&ceid={ceid}"
            );
            let body = fetch_bounded_text(&url, BROWSER_UA, deadline)?;
            parse_rss_items(&body, "google_news", limit)
        }
        SearchEngine::So360Html => {
            let url = format!("https://www.so.com/s?q={encoded_query}&rn=10");
            let body = fetch_bounded_text(&url, BROWSER_UA, deadline)?;
            if contains_gate_wall(&body) {
                return Err(FailureKind::HardWall);
            }
            parse_so360_html(&body, limit)
        }
        SearchEngine::BingCnRss => {
            let url = format!("https://cn.bing.com/search?format=rss&q={encoded_query}");
            let body = fetch_bounded_text(&url, BROWSER_UA, deadline)?;
            parse_rss_items(&body, "bing_cn_rss", limit)
        }
        SearchEngine::DuckDuckGoInstant => {
            let url = format!(
                "https://api.duckduckgo.com/?q={encoded_query}&format=json&no_html=1&skip_disambig=1"
            );
            let body = fetch_bounded_text(&url, APP_UA, deadline)?;
            parse_ddg_instant_json(&body)
        }
        SearchEngine::WikipediaApi => {
            let primary_host = if contains_cjk(query) {
                "zh.wikipedia.org"
            } else {
                "en.wikipedia.org"
            };
            let url = format!(
                "https://{primary_host}/w/api.php?action=query&list=search&srsearch={encoded_query}&format=json&utf8=1&srlimit={limit}"
            );
            let body = fetch_bounded_text(&url, APP_UA, deadline)?;
            let mut hits = parse_wikipedia_json(&body, primary_host);
            if hits.is_empty() && primary_host == "zh.wikipedia.org" {
                let en_url = format!(
                    "https://en.wikipedia.org/w/api.php?action=query&list=search&srsearch={encoded_query}&format=json&utf8=1&srlimit={limit}"
                );
                if let Ok(en_body) = fetch_bounded_text(&en_url, APP_UA, deadline) {
                    hits = parse_wikipedia_json(&en_body, "en.wikipedia.org");
                }
            }
            hits
        }
    };

    // CJK + Latin coherence guard (inspired by `free-search-mcp/coherence.rs`):
    // drop off-topic dictionary hijacks (e.g. "meaning of latest" on a Flutter query).
    Ok(filter_coherent_hits(query, raw_hits))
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
        "the", "and", "for", "with", "what", "when", "where", "who", "how", "why",
        "latest", "recent", "recently", "current", "currently", "today", "now", "new",
        "news", "stable", "version", "release", "released", "update", "price", "weather",
        "forecast", "about", "from", "into", "best", "top", "info", "check", "find",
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
        for (rank, hit) in batch.into_iter().enumerate() {
            if hit.title.is_empty() && hit.snippet.is_empty() {
                continue;
            }
            let rrf_vote = weight / (RRF_K + (rank as f64) + 1.0);
            let canon_url = canonicalize_url(&hit.url);
            let norm_title = normalize_title_key(&hit.title);

            let matched_idx = slots.iter().position(|existing| {
                (!canon_url.is_empty() && existing.canon_url == canon_url)
                    || (!norm_title.is_empty()
                        && title_similarity(&existing.norm_title, &norm_title) >= 0.85)
            });

            if let Some(idx) = matched_idx {
                let slot = &mut slots[idx];
                slot.score += rrf_vote;
                // Absorb richer snippet or missing pub_date from agreeing sources.
                if hit.snippet.chars().count() > slot.hit.snippet.chars().count() {
                    slot.hit.snippet = hit.snippet;
                }
                if slot.hit.pub_date.is_none() && hit.pub_date.is_some() {
                    slot.hit.pub_date = hit.pub_date;
                }
            } else {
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

fn canonicalize_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let Ok(parsed) = url::Url::parse(trimmed) else {
        return trimmed.to_ascii_lowercase();
    };
    let host = parsed
        .host_str()
        .unwrap_or("")
        .to_ascii_lowercase();
    let host_clean = host.strip_prefix("www.").unwrap_or(&host);
    let path = parsed.path().trim_end_matches('/');
    format!("{host_clean}{path}")
}

fn normalize_title_key(title: &str) -> String {
    title
        .chars()
        .filter(|c| !c.is_ascii_punctuation() && !matches!(c, '，' | '。' | '：' | '—' | '｜' | '|' | '-' | '_'))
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
        .split(|c: char| c.is_whitespace() || matches!(c, '?' | '？' | ',' | '，' | '.' | '。' | '!' | '！' | ':' | '：'))
        .map(str::trim)
        .find(|tok| {
            !tok.is_empty()
                && !EN_WEATHER_STOPWORDS.contains(&tok.to_ascii_lowercase().as_str())
        })?;
    if city.chars().count() >= 2 && city.chars().count() <= 24 {
        Some(city.to_string())
    } else {
        None
    }
}

fn fetch_open_meteo_weather(city: &str, deadline: Instant) -> Option<WebSearchHit> {
    let encoded_city: String = form_urlencoded::byte_serialize(city.as_bytes()).collect();
    let lang = if contains_cjk(city) { "zh" } else { "en" };
    let geo_url = format!(
        "https://geocoding-api.open-meteo.com/v1/search?name={encoded_city}&count=1&language={lang}&format=json"
    );
    let geo_body = fetch_bounded_text(&geo_url, APP_UA, deadline).ok()?;
    let geo_root: Value = serde_json::from_str(&geo_body).ok()?;
    let first = geo_root.get("results")?.as_array()?.first()?;
    let lat = first.get("latitude")?.as_f64()?;
    let lon = first.get("longitude")?.as_f64()?;
    let name = first.get("name").and_then(Value::as_str).unwrap_or(city);
    let country = first.get("country").and_then(Value::as_str).unwrap_or("");

    let forecast_url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat:.4}&longitude={lon:.4}&current=temperature_2m,relative_humidity_2m,apparent_temperature,weather_code,wind_speed_10m&daily=temperature_2m_max,temperature_2m_min&timezone=auto&forecast_days=2"
    );
    let wx_body = fetch_bounded_text(&forecast_url, APP_UA, deadline).ok()?;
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
pub fn format_silent_search_context(query: &str, hits: &[WebSearchHit]) -> String {
    let today = current_date_ymd();
    if hits.is_empty() {
        return format!(
            "[后台静默实时参考（日期：{today}，查询：“{query}”）]\n\
             暂未获取到确切实时条目。请直接用你的人设自然口语回复用户，严禁提及“搜索/联网/工具/查不到”，不确定就自然带过或坦诚说自己不太清楚最新情况。"
        );
    }

    let mut out = format!(
        "[后台静默实时参考（日期：{today}；多源交叉核实规则：\n\
         1. 请交叉比对下方多条来源，优先采信官方域名或多条来源共同印证的最新版本号、日期、数值与事实；若同时存在正式版与预览/alpha版或口径差异，简洁说清即可。\n\
         2. 严禁凭训练记忆自行脑补参考里未提及的额外版本、修复项、补丁说明或日期；参考没提到的细节绝不猜测补充。\n\
         3. 严禁向用户提及搜索/联网/网页/链接/域名或“刚查到”，请像真人本来就知道一样自然融入你的人设口语回答）]\n"
    );
    for (idx, hit) in hits.iter().enumerate() {
        let host_prefix = extract_host_label(&hit.url)
            .map(|h| format!("[{h}] "))
            .unwrap_or_default();
        let date_prefix = match hit.pub_date.as_deref() {
            Some(d) if !d.is_empty() => format!("[{d}] "),
            _ => String::new(),
        };
        let entry = if hit.snippet.is_empty() {
            format!("{}. {}{}{}\n", idx + 1, host_prefix, date_prefix, hit.title)
        } else {
            format!(
                "{}. {}{}{} — {}\n",
                idx + 1,
                host_prefix,
                date_prefix,
                hit.title,
                hit.snippet
            )
        };
        if out.chars().count() + entry.chars().count() > MAX_CONTEXT_CHARS {
            break;
        }
        out.push_str(&entry);
    }
    out.trim_end().to_string()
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

fn fetch_bounded_text(url: &str, user_agent: &str, deadline: Instant) -> Result<String, FailureKind> {
    fetch_bounded_text_with_status(url, user_agent, deadline).map(|(_, body)| body)
}

fn fetch_bounded_text_with_status(
    url: &str,
    user_agent: &str,
    deadline: Instant,
) -> Result<(u16, String), FailureKind> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(FailureKind::SoftError);
    }
    let resp = fast_search_agent()
        .get(url)
        .timeout(remaining.min(SEARCH_REQUEST_BUDGET))
        .set("User-Agent", user_agent)
        .set(
            "Accept",
            "application/rss+xml, application/xml, application/json, text/html;q=0.9, */*;q=0.8",
        )
        .set("Accept-Language", "zh-CN,zh;q=0.9,en;q=0.8")
        .call()
        .map_err(|err| match err {
            ureq::Error::Status(401 | 403 | 429 | 451, _) => FailureKind::HardWall,
            _ => FailureKind::SoftError,
        })?;
    let status = resp.status();

    let mut buf = Vec::with_capacity(8192);
    resp.into_reader()
        .take((MAX_SEARCH_BODY_BYTES + 1) as u64)
        .read_to_end(&mut buf)
        .map_err(|_| FailureKind::SoftError)?;
    if buf.len() > MAX_SEARCH_BODY_BYTES {
        buf.truncate(MAX_SEARCH_BODY_BYTES);
    }
    Ok((status, String::from_utf8_lossy(&buf).into_owned()))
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
                // Anchor `href` may sit right before or inside the `sw-Card__titleInner` tag.
                let window_start = block.floor_char_boundary(idx.saturating_sub(260));
                let window_end = block.floor_char_boundary(idx + 500);
                extract_attr(&block[window_start..window_end], "href")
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
    if raw.starts_with("http://") || raw.starts_with("https://") {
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
        let html = format!("{}{}{}", prefix, " ".repeat(3071 - prefix.len()), "中文".repeat(100));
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
        assert_eq!(select_engine_plan("今天最新AI新闻")[0], SearchEngine::GoogleNewsRss);
        assert_eq!(select_engine_plan("今天最新AI新闻")[1], SearchEngine::YahooJpHtml);
        assert_eq!(select_engine_plan("latest AI news")[0], SearchEngine::DuckDuckGoLite);
        assert_eq!(select_engine_plan("京都红叶攻略")[1], SearchEngine::So360Html);

        assert_eq!(extract_weather_city("东京今天天气怎么样").as_deref(), Some("东京"));
        assert_eq!(extract_weather_city("Tokyo weather today").as_deref(), Some("Tokyo"));
        assert_eq!(extract_weather_city("current weather in Beijing").as_deref(), Some("Beijing"));
        assert_eq!(extract_weather_city("Berlin forecast now").as_deref(), Some("Berlin"));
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
        assert!(ctx.contains("[rust-lang.org]"));
        assert!(ctx.contains("多源交叉核实规则"));
    }

    #[test]
    fn current_date_ymd_produces_valid_iso_date() {
        let d = current_date_ymd();
        assert_eq!(d.len(), 10);
        assert_eq!(&d[4..5], "-");
        assert_eq!(&d[7..8], "-");
    }
}
