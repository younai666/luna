// Submodule index for zero-key multi-engine web search:
// - query_cues: news/freshness/meme/niche cues, spelling folding, silent context formatting
// - weather: city slot extraction, privacy location guards, Open-Meteo / wttr.in forecasts
// - sources: Brave, Bilibili, Sogou, news RSS, MoeWiki, Wikipedia, registries, Reddit, GDELT
// - release: first-hand official model/runtime release trackers
// - research: HuggingFace Papers and Europe PMC academic lookups
// - article: public HTTPS article fetching and excerpt enrichment
// - ranking: RRF fusion, URL canonicalization, deduplication, and relevance gates
// - parsers / result_formats / transport: HTML/XML/JSON parsers and bounded HTTP client
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::{Mutex, OnceLock, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use reqwest::{redirect, Client};
use tokio::sync::Mutex as AsyncMutex;
use tokio::task::JoinSet;
use url::{form_urlencoded, Url};

use crate::provider_endpoint::ProviderDns;

#[cfg_attr(frb_expand, flutter_rust_bridge::frb(ignore))]
mod ai_engines;
#[cfg_attr(frb_expand, flutter_rust_bridge::frb(ignore))]
mod article;
#[cfg(test)]
mod live;
mod parsers;
#[cfg_attr(frb_expand, flutter_rust_bridge::frb(ignore))]
mod platforms;
#[cfg_attr(frb_expand, flutter_rust_bridge::frb(ignore))]
mod query_cues;
pub(crate) use query_cues::{
    format_silent_search_context, format_tool_search_context, has_freshness_cue, has_meme_cue,
    has_niche_cue, is_international_news, sanitize_search_query, topical_query,
};
use query_cues::{
    contains_cjk, explicitly_global_news, has_kana, is_current_year, news_terms,
    search_spelling, wants_paper,
};
mod ranking;
mod release;
mod research;
pub(crate) use release::Release;
mod result_formats;
mod sources;
#[cfg(test)]
mod tests;
mod transport;
#[cfg_attr(frb_expand, flutter_rust_bridge::frb(ignore))]
mod trends;
pub(crate) use trends::{
    fetch_trends_silently, normalize_region_slug, TrendsRequest, TrendsSource,
};
mod weather;
#[cfg_attr(frb_expand, flutter_rust_bridge::frb(ignore))]
mod x_channel;
#[cfg_attr(frb_expand, flutter_rust_bridge::frb(ignore))]
mod x_graphql;

use article::{article_request_allowed, enrich_top_articles};
pub(crate) use article::{
    public_article_url, read_url_request_silently, read_url_silently, DEFAULT_READ_URL_CHARS,
    ReadMode, ReadUrlRequest,
};
use parsers::{
    extract_attr, parse_arxiv, parse_baidu_html, parse_bing_html, parse_ddg_lite_html,
    parse_hacker_news, parse_wikipedia_json, unwrap_search_link,
};
#[cfg(test)]
pub(crate) use ranking::fuse_and_dedup_rrf;
#[cfg(test)]
use ranking::{canonicalize_url, filter_coherent_hits, social_content_key};
use ranking::{
    contains_subject, extract_subject_tokens, is_domain, public_result_url, rank_results,
    relevant_hits, SearchSignals,
};
pub(super) use result_formats::decode_xml_entities;
use result_formats::{clean_snippet, extract_tag_inner_between, extract_xml_tag};
pub(crate) use result_formats::{parse_rss_items, parse_so360_html, parse_yahoojp_html};
pub(crate) use sources::currency_code;
use transport::{
    fetch_bounded_text, fetch_text, is_public_https, APP_UA, BROWSER_UA, MAX_BAIDU_BODY_BYTES,
};
pub(crate) use weather::{
    asks_for_weather, city_aliases, contains_detailed_location, contains_other_weather_city,
    has_known_weather_place, public_weather_place,
};

const MAX_ARTICLE_CHARS: usize = 1_400;
/// Maximum formatted context characters injected silently back into the LLM (token-budgeted).
const MAX_CONTEXT_CHARS: usize = 4_000;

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
const EMPTY_CACHE_TTL: Duration = Duration::from_secs(15);
const CACHE_MAX_ENTRIES: usize = 64;
const SEARCH_BUDGET: Duration = Duration::from_secs(8);
const SEARCH_REQUEST_BUDGET: Duration = Duration::from_millis(4100);
const DIRECT_SOURCE_BUDGET: Duration = Duration::from_millis(3_500);
const EXCERPT_RESERVE: Duration = Duration::from_millis(1_350);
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
    BraveHtml,
    BilibiliJson,
    SogouHtml,
    BingNewsZh,
    GoogleNewsRssZh,
    So360Html,
    YahooJpHtml,
    MoeWiki,
    WikipediaSummary,
    OpenAiModels,
    ClaudeModels,
    RustStable,
    RustGameNews,
    LinuxStable,
    PythonStable,
    FlutterStable,
    DartStable,
    DeepSeekModels,
    GeminiModels,
    HuggingFacePapers,
    EuropePmc,
    GitHubReleases,
    PyPi,
    Npm,
    CratesIo,
    Frankfurter,
    Gdelt,
    Reddit,
    ExaMcp,
    TavilyKeyless,
    YouMcp,
    NitterPool,
    GitHubApi,
    V2exApi,
    TencentQuote,
    JinaReader,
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
type SearchFlights = HashMap<String, Weak<AsyncMutex<Option<Vec<WebSearchHit>>>>>;
static SEARCH_FLIGHTS: OnceLock<Mutex<SearchFlights>> = OnceLock::new();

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
    current_search_date().to_string()
}

fn current_search_date() -> jiff::civil::Date {
    crate::chat_time::utc_date_from_timestamp(unix_now() as i64 + 8 * 3600)
        .unwrap_or_else(|| jiff::civil::date(1970, 1, 1))
}

/// Each slice is one parallel wave, from first-hand sources to fallbacks.
fn select_engine_plan(query: &SearchQuery) -> Vec<&'static [SearchEngine]> {
    use SearchEngine::*;
    let keywords = &query.keywords;
    let japanese = has_kana(keywords);
    if query.platform == Some(SocialPlatform::Bilibili) {
        vec![
            &[BilibiliJson, BraveHtml, BingCn],
            &[Baidu, SogouHtml, DuckDuckGoLite],
            &[So360Html],
        ]
    } else if query.platform == Some(SocialPlatform::X) {
        vec![
            &[TavilyKeyless, ExaMcp, NitterPool],
            &[BraveHtml, DuckDuckGoLite, BingCn],
            &[Baidu],
        ]
    } else if query.platform == Some(SocialPlatform::GitHub) {
        if let Some((GitHubReleases, _)) = sources::registry_query(keywords) {
            vec![&[GitHubReleases], &[GitHubApi, BraveHtml, BingCn]]
        } else {
            vec![
                &[GitHubApi, BraveHtml, DuckDuckGoLite],
                &[ExaMcp, BingCn],
            ]
        }
    } else if query.platform == Some(SocialPlatform::V2ex) {
        vec![
            &[V2exApi, BraveHtml, BingCn],
            &[TavilyKeyless, Baidu],
        ]
    } else if query.platform == Some(SocialPlatform::Reddit) {
        vec![
            &[Reddit, ExaMcp, BraveHtml],
            &[DuckDuckGoLite, BingCn],
        ]
    } else if query.platform.is_some() {
        vec![
            &[BraveHtml, BingCn, Baidu],
            &[DuckDuckGoLite, SogouHtml],
            &[So360Html],
        ]
    } else if platforms::stock_query_term(keywords).is_some() {
        vec![&[TencentQuote], &[BingCn, Baidu, BraveHtml]]
    } else if let Some((engine, _)) = sources::registry_query(keywords) {
        let primary: &'static [SearchEngine] = match engine {
            GitHubReleases => &[GitHubReleases],
            PyPi => &[PyPi],
            Npm => &[Npm],
            CratesIo => &[CratesIo],
            _ => unreachable!("registry route"),
        };
        vec![primary, &[BraveHtml, BingCn], &[Baidu, DuckDuckGoLite]]
    } else if let Some(release) = &query.release {
        release.waves(query.refresh)
    } else if sources::currency_pair(keywords).is_some() {
        vec![&[Frankfurter], &[BingCn, Baidu], &[DuckDuckGoLite]]
    } else if sources::moe_requested(query) {
        vec![
            &[MoeWiki, BraveHtml, BingCn],
            &[WikipediaSummary, Baidu, SogouHtml],
            &[So360Html],
        ]
    } else if sources::wikipedia_requested(query) {
        vec![
            &[WikipediaSummary, BraveHtml, WikipediaApi],
            &[BingCn, Baidu],
        ]
    } else if sources::reddit_requested(keywords) {
        vec![
            &[Reddit, BraveHtml, DuckDuckGoLite],
            &[BingCn, Baidu],
            &[So360Html],
        ]
    } else if research::life_science_terms(keywords).is_some() {
        vec![
            &[EuropePmc, BingCn, DuckDuckGoLite],
            &[Baidu, WikipediaApi, SogouHtml],
        ]
    } else if wants_paper(keywords) {
        vec![
            &[Arxiv, HuggingFacePapers, DuckDuckGoLite],
            &[BingCn, Baidu, BraveHtml],
        ]
    } else if has_meme_cue(keywords) {
        vec![
            &[BilibiliJson, MoeWiki, BraveHtml],
            &[BingCn, Baidu, BingNewsZh],
            &[SogouHtml, DuckDuckGoLite],
            &[So360Html],
        ]
    } else if query.exact_subject.is_none()
        && has_freshness_cue(keywords)
        && contains_cjk(keywords)
        && !topical_query(keywords)
    {
        vec![
            &[BingCn, GoogleNewsRssZh, Baidu],
            &[BingNewsZh, DuckDuckGoLite, SogouHtml],
        ]
    } else if explicitly_global_news(keywords)
        || !contains_cjk(keywords) && has_freshness_cue(keywords) && query.exact_subject.is_none()
    {
        vec![
            &[BingNews, GoogleNewsRss, BraveHtml],
            &[HackerNews, Gdelt, DuckDuckGoLite],
            &[BingNewsZh, GoogleNewsRssZh, BingCn],
        ]
    } else if !japanese && contains_cjk(keywords) && topical_query(keywords) {
        let supporting: &'static [SearchEngine] = if is_international_news(keywords) {
            &[BingNews, GoogleNewsRss, HackerNews]
        } else {
            &[BingCn, SogouHtml, Baidu]
        };
        vec![
            &[BingNewsZh, GoogleNewsRssZh, TavilyKeyless],
            &[BraveHtml, ExaMcp, BingCn],
            supporting,
            &[DuckDuckGoLite, WikipediaApi],
            &[So360Html],
        ]
    } else if is_international_news(keywords) {
        vec![
            &[BingNews, GoogleNewsRss, ExaMcp],
            &[TavilyKeyless, BraveHtml, HackerNews],
            &[Gdelt, DuckDuckGoLite, WikipediaApi],
        ]
    } else if japanese {
        vec![
            &[BraveHtml, DuckDuckGoLite, WikipediaApi],
            &[BingCn, Baidu],
            &[YahooJpHtml],
        ]
    } else if (has_niche_cue(keywords) || query.exact_subject.is_some()) && contains_cjk(keywords) {
        let first_wave: &'static [SearchEngine] = if query
            .exact_subject
            .as_deref()
            .unwrap_or(keywords)
            .bytes()
            .any(|ch| ch.is_ascii_alphabetic())
        {
            &[BraveHtml, WikipediaSummary, BilibiliJson]
        } else {
            &[BraveHtml, MoeWiki, BilibiliJson]
        };
        vec![
            first_wave,
            &[BingCn, SogouHtml, WikipediaApi],
            &[Baidu, DuckDuckGoLite],
            &[So360Html],
        ]
    } else if has_niche_cue(keywords) || query.exact_subject.is_some() {
        vec![
            &[BraveHtml, WikipediaSummary, Reddit],
            &[ExaMcp, DuckDuckGoLite, WikipediaApi],
        ]
    } else if contains_cjk(keywords) {
        vec![
            &[BingCn, TavilyKeyless, BraveHtml],
            &[Baidu, SogouHtml, ChineseReference],
            &[WikipediaApi, DuckDuckGoLite, BilibiliJson],
            &[So360Html],
        ]
    } else {
        vec![
            &[TavilyKeyless, ExaMcp, BraveHtml],
            &[DuckDuckGoLite, WikipediaApi, BingNews],
            &[YouMcp, HackerNews, BingCn],
            &[Baidu, SogouHtml],
        ]
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SocialPlatform {
    Bilibili,
    X,
    Douyin,
    GitHub,
    V2ex,
    Reddit,
}

impl SocialPlatform {
    fn domain(self) -> &'static str {
        match self {
            Self::Bilibili => "bilibili.com",
            Self::X => "x.com",
            Self::Douyin => "douyin.com",
            Self::GitHub => "github.com",
            Self::V2ex => "v2ex.com",
            Self::Reddit => "reddit.com",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SearchQuery {
    pub keywords: String,
    pub exact_subject: Option<String>,
    pub release: Option<Release>,
    pub platform: Option<SocialPlatform>,
    pub refresh: bool,
}

impl SearchQuery {
    pub(super) fn mainland_keywords(&self) -> String {
        search_spelling(&self.keywords)
    }

    pub(super) fn for_engine(&self, engine: SearchEngine) -> String {
        let keywords = match engine {
            SearchEngine::Baidu
            | SearchEngine::BingCn
            | SearchEngine::ChineseReference
            | SearchEngine::SogouHtml
            | SearchEngine::So360Html => self.mainland_keywords(),
            _ => self.keywords.clone(),
        };
        if let Some(platform) = self.platform {
            if engine == SearchEngine::ExaMcp && platform == SocialPlatform::X {
                return keywords;
            }
            return format!("{keywords} site:{}", platform.domain());
        }
        if let Some(release) = &self.release {
            return release.terms(engine, self.refresh);
        }
        if engine == SearchEngine::EuropePmc {
            return research::life_science_terms(&keywords).unwrap_or_default();
        }
        if wants_paper(&self.keywords)
            && matches!(
                engine,
                SearchEngine::Arxiv
                    | SearchEngine::HuggingFacePapers
                    | SearchEngine::DuckDuckGoLite
                    | SearchEngine::BraveHtml
            )
        {
            let words: Vec<_> = keywords
                .split_whitespace()
                .filter(|w| {
                    w.is_ascii()
                        && !matches!(
                            w.to_ascii_lowercase().as_str(),
                            "arxiv" | "paper" | "papers" | "preprint"
                        )
                })
                .collect();
            if !words.is_empty() {
                let terms = words.join(" ");
                return if engine == SearchEngine::Arxiv {
                    if words.len() <= 3 {
                        format!("\"{terms}\"")
                    } else {
                        terms
                    }
                } else if engine == SearchEngine::HuggingFacePapers {
                    terms
                } else {
                    format!("{terms} site:arxiv.org")
                };
            }
        }
        if self.exact_subject.is_none()
            && matches!(
                engine,
                SearchEngine::So360Html | SearchEngine::SogouHtml | SearchEngine::WikipediaApi
            )
        {
            if let Some((question, name)) = keywords.rsplit_once(' ') {
                if question.ends_with('吗') && (2..=12).contains(&name.chars().count()) {
                    return name.into();
                }
            }
            if let Some((subject, detail)) = ranking::question_parts(&keywords) {
                return if engine == SearchEngine::WikipediaApi || detail.chars().count() < 2 {
                    subject.into()
                } else {
                    format!("{subject} {detail}")
                };
            }
        }
        if sources::reddit_requested(&self.keywords) && engine != SearchEngine::Reddit {
            return format!(
                "{} site:reddit.com/r/",
                sources::reddit_terms(&self.keywords)
            );
        }
        match engine {
            SearchEngine::Baidu if has_meme_cue(&keywords) => self
                .exact_subject
                .as_deref()
                .map(|topic| format!("{} 梗 出处", search_spelling(topic)))
                .unwrap_or(keywords),
            SearchEngine::BingNewsZh if has_meme_cue(&keywords) => self
                .exact_subject
                .as_deref()
                .map(search_spelling)
                .unwrap_or(keywords),
            SearchEngine::BingNewsZh | SearchEngine::GoogleNewsRssZh => news_terms(&self.keywords),
            SearchEngine::WikipediaApi if has_niche_cue(&keywords) => {
                self.exact_subject.clone().unwrap_or(keywords)
            }
            SearchEngine::ChineseReference => {
                let domain = if self.keywords.contains("百科") {
                    "baike.baidu.com"
                } else {
                    "zhihu.com"
                };
                format!("{keywords} site:{domain}")
            }
            SearchEngine::BingNews | SearchEngine::GoogleNewsRss | SearchEngine::HackerNews
                if is_international_news(&self.keywords) =>
            {
                news_terms(&self.keywords)
            }
            _ => keywords,
        }
    }
}

/// One bounded, cancellable race. Irrelevant results never count as evidence.
pub(crate) async fn search_web_silently(query: &SearchQuery) -> Vec<WebSearchHit> {
    let cache_key = format!(
        "search|{:?}|{:?}|{:?}|{}",
        query.release,
        query.platform,
        query.exact_subject.as_deref().map(str::to_ascii_lowercase),
        query.keywords.to_ascii_lowercase()
    );
    cache_request(cache_key, query.refresh, |deadline| {
        search_uncached(query, deadline)
    })
    .await
}

async fn search_uncached(query: &SearchQuery, deadline: Instant) -> Vec<WebSearchHit> {
    let weather = (query.platform.is_none() && !wants_paper(&query.keywords))
        .then(|| weather::normalized_location(&query.keywords))
        .flatten();
    if let Some(location) = weather {
        return weather::search(&location, deadline)
            .await
            .into_iter()
            .collect();
    }
    let signals = SearchSignals::new(query, current_search_date());
    let mut batches = Vec::new();
    let mut hits = Vec::new();
    let waves = select_engine_plan(query);
    let search_cutoff = deadline - EXCERPT_RESERVE;
    for (index, wave) in waves.iter().enumerate() {
        let now = Instant::now();
        if now >= search_cutoff {
            break;
        }
        let budget = match (index, *wave) {
            (0, [SearchEngine::EuropePmc, ..]) => SEARCH_REQUEST_BUDGET,
            (0, [_]) if query.release.is_some() => SEARCH_REQUEST_BUDGET,
            (0, [_]) => DIRECT_SOURCE_BUDGET,
            (0, _) => Duration::from_millis(2_900),
            (1, _) => Duration::from_millis(1_850),
            (_, _) => Duration::from_millis(1_300),
        };
        let wave_deadline = search_cutoff.min(now + budget);
        let candidates = wave
            .iter()
            .copied()
            .filter(|&engine| is_engine_ready(engine, now));
        let next = race_sources(
            candidates,
            wave_deadline,
            |batch| batch.len() >= 2 && signals.quality_gate(&rank_batches(batch, &signals)),
            |engine| {
                let query = query.clone();
                async move { run_single_engine(engine, &query, wave_deadline).await }
            },
        )
        .await;
        if next.is_empty() {
            if !hits.is_empty() && signals.quality_gate(&hits) {
                break;
            }
            continue;
        }
        batches.extend(next);
        hits = rank_batches(&batches, &signals);
        if index == 0
            && query.refresh
            && hits.first().is_some_and(|h| h.source == "official_release")
        {
            continue;
        }
        if signals.quality_gate(&hits) {
            break;
        }
    }
    if query.platform == Some(SocialPlatform::X) && !hits.is_empty() {
        x_channel::enrich_x_hits_fxembed(&mut hits, deadline - Duration::from_millis(20)).await;
    } else if !signals.quality_gate(&hits) {
        enrich_top_articles(query, &mut hits, deadline - Duration::from_millis(20)).await;
    }
    if has_freshness_cue(&query.keywords) && !topical_query(&query.keywords) {
        hits.retain(|hit| {
            hit.pub_date.is_none() || hit.source == "official_release" || signals.recent(hit)
        });
    }
    hits.retain(|hit| !hit.snippet.is_empty() || hit.pub_date.is_some());
    hits
}

async fn race_sources<Fut>(
    mut sources: impl Iterator<Item = SearchEngine>,
    cutoff: Instant,
    sufficient: impl Fn(&[(SearchEngine, Vec<WebSearchHit>)]) -> bool,
    mut run: impl FnMut(SearchEngine) -> Fut,
) -> Vec<(SearchEngine, Vec<WebSearchHit>)>
where
    Fut: std::future::Future<Output = Result<(bool, Vec<WebSearchHit>), FailureKind>>
        + Send
        + 'static,
{
    let mut pending = JoinSet::new();
    let mut batches = Vec::new();
    loop {
        while pending.len() < PARALLEL_SOURCES {
            let Some(engine) = sources.next() else { break };
            let job = run(engine);
            pending.spawn(async move { (engine, job.await) });
        }
        let Ok(Some(result)) = tokio::time::timeout_at(cutoff.into(), pending.join_next()).await
        else {
            break;
        };
        let Ok((engine, outcome)) = result else {
            continue;
        };
        let health = match outcome {
            Ok((parsed_any, hits)) => {
                if !hits.is_empty() {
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
        if !pending.is_empty() && sufficient(&batches) {
            break;
        }
    }
    batches.sort_by_key(|(engine, _)| *engine as usize);
    batches
}

fn rank_batches(
    batches: &[(SearchEngine, Vec<WebSearchHit>)],
    signals: &SearchSignals,
) -> Vec<WebSearchHit> {
    // Preserve the verified publisher record before fusion, deduplication and
    // truncation. A web excerpt must never replace its version, date or scope.
    let mut pinned = Vec::new();
    let mut ranked = Vec::new();
    for (engine, hits) in batches {
        if hits
            .first()
            .is_some_and(|hit| hit.source == "official_release")
        {
            pinned.extend(hits.iter().cloned());
        } else {
            ranked.push((engine_weight(*engine), hits.clone()));
        }
    }
    let mut results = rank_results(ranked, Some(signals), MAX_RESULTS);
    results.retain(|hit| !pinned.iter().any(|direct| direct.url == hit.url));
    pinned.extend(
        results
            .into_iter()
            .take(MAX_RESULTS.saturating_sub(pinned.len())),
    );
    pinned
}

fn engine_weight(engine: SearchEngine) -> f64 {
    match engine {
        SearchEngine::BilibiliJson => 2.0,
        SearchEngine::Frankfurter
        | SearchEngine::TencentQuote
        | SearchEngine::GitHubApi
        | SearchEngine::V2exApi
        | SearchEngine::GitHubReleases
        | SearchEngine::PyPi
        | SearchEngine::Npm
        | SearchEngine::CratesIo => WEIGHT_DIRECT_CLAIMANT,
        SearchEngine::ExaMcp
        | SearchEngine::TavilyKeyless
        | SearchEngine::YouMcp
        | SearchEngine::NitterPool => 1.8,
        SearchEngine::MoeWiki | SearchEngine::WikipediaSummary => 2.0,
        SearchEngine::Arxiv | SearchEngine::HuggingFacePapers | SearchEngine::EuropePmc => 2.5,
        SearchEngine::BingCn
        | SearchEngine::Baidu
        | SearchEngine::BraveHtml
        | SearchEngine::BingNews
        | SearchEngine::BingNewsZh
        | SearchEngine::GoogleNewsRss
        | SearchEngine::GoogleNewsRssZh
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
            | SearchEngine::BraveHtml
            | SearchEngine::SogouHtml
            | SearchEngine::Gdelt
            | SearchEngine::Reddit
            | SearchEngine::MoeWiki
    )
}

async fn cache_request<F>(
    key: String,
    refresh: bool,
    run: impl FnOnce(Instant) -> F,
) -> Vec<WebSearchHit>
where
    F: std::future::Future<Output = Vec<WebSearchHit>>,
{
    let started = Instant::now();
    let deadline = started + SEARCH_BUDGET;
    let recent = refresh.then_some(started);
    if let Some(cached) = lookup_cache(&key, started, recent) {
        return cached;
    }
    let flight = {
        let mut flights = SEARCH_FLIGHTS
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        flights.retain(|_, lock| lock.strong_count() != 0);
        if let Some(flight) = flights.get(&key).and_then(Weak::upgrade) {
            flight
        } else {
            let flight = Arc::new(AsyncMutex::new(None));
            flights.insert(key.clone(), Arc::downgrade(&flight));
            flight
        }
    };
    let Ok(mut completed) = tokio::time::timeout_at(deadline.into(), flight.lock()).await else {
        return Vec::new();
    };
    if let Some(hits) = completed.as_ref() {
        return hits.clone();
    }
    if let Some(cached) = lookup_cache(&key, Instant::now(), recent) {
        return cached;
    }
    let Ok(hits) = tokio::time::timeout_at(deadline.into(), run(deadline)).await else {
        return Vec::new();
    };
    *completed = Some(hits.clone());
    store_cache(key, hits.clone(), Instant::now());
    hits
}

fn lookup_cache(key: &str, now: Instant, since: Option<Instant>) -> Option<Vec<WebSearchHit>> {
    let mut guard = cache_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    lookup_cache_entry(&mut guard, key, now, since)
}

fn lookup_cache_entry(
    entries: &mut HashMap<String, CacheEntry>,
    key: &str,
    now: Instant,
    since: Option<Instant>,
) -> Option<Vec<WebSearchHit>> {
    let entry = entries.get_mut(key)?;
    if !entry.is_fresh(now) {
        entries.remove(key);
        return None;
    }
    if since.is_some_and(|since| entry.inserted_at < since) {
        return None;
    }
    entry.last_used = entry.last_used.max(now);
    Some(entry.hits.clone())
}

impl CacheEntry {
    fn is_fresh(&self, now: Instant) -> bool {
        let ttl = if self.hits.is_empty() {
            EMPTY_CACHE_TTL
        } else {
            CACHE_TTL
        };
        now.saturating_duration_since(self.inserted_at) <= ttl
    }
}

fn store_cache(key: String, hits: Vec<WebSearchHit>, now: Instant) {
    let mut guard = cache_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    store_cache_entry(&mut guard, key, hits, now);
}

fn store_cache_entry(
    entries: &mut HashMap<String, CacheEntry>,
    key: String,
    hits: Vec<WebSearchHit>,
    now: Instant,
) {
    entries.retain(|_, v| v.is_fresh(now));
    if !entries.contains_key(&key) && entries.len() >= CACHE_MAX_ENTRIES {
        if let Some(oldest_key) = entries
            .iter()
            .min_by_key(|(_, v)| v.last_used)
            .map(|(k, _)| k.clone())
        {
            entries.remove(&oldest_key);
        }
    }
    entries.insert(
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
        SearchEngine::OpenAiModels
        | SearchEngine::ClaudeModels
        | SearchEngine::RustStable
        | SearchEngine::RustGameNews
        | SearchEngine::LinuxStable
        | SearchEngine::PythonStable
        | SearchEngine::FlutterStable
        | SearchEngine::DartStable
        | SearchEngine::DeepSeekModels
        | SearchEngine::GeminiModels => {
            let hits = release::fetch(engine, deadline).await?;
            return Ok((true, hits));
        }
        SearchEngine::YahooJpHtml => {
            let url = format!("https://search.yahoo.co.jp/search?p={encoded_query}&ei=UTF-8");
            let body = fetch_bounded_text(&url, BROWSER_UA, deadline).await?;
            parse_yahoojp_html(&body, limit)
        }
        SearchEngine::DuckDuckGoLite => {
            let market = if contains_cjk(&engine_query) {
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
            let host = if contains_cjk(&engine_query) {
                "zh.wikipedia.org"
            } else {
                "en.wikipedia.org"
            };
            let url = format!("https://{host}/w/api.php?action=query&list=search&srsearch={encoded_query}&format=json&utf8=1&srlimit={limit}");
            let body = fetch_bounded_text(&url, APP_UA, deadline).await?;
            parse_wikipedia_json(&body, host, limit)
        }
        SearchEngine::HuggingFacePapers | SearchEngine::EuropePmc => {
            research::fetch(engine, &engine_query, deadline).await?
        }
        SearchEngine::Arxiv => {
            let field = if engine_query.starts_with('"') {
                "ti"
            } else {
                "all"
            };
            let url = format!("https://export.arxiv.org/api/query?search_query={field}%3A{encoded_query}&max_results=6");
            let body = fetch_bounded_text(&url, APP_UA, deadline).await?;
            parse_arxiv(&body, limit)
        }
        SearchEngine::ExaMcp => ai_engines::search_exa(query, limit, deadline).await?,
        SearchEngine::TavilyKeyless => ai_engines::search_tavily(query, limit, deadline).await?,
        SearchEngine::YouMcp => ai_engines::search_you(query, limit, deadline).await?,
        SearchEngine::NitterPool => x_channel::search_nitter_pool(query, limit, deadline).await?,
        SearchEngine::GitHubApi => platforms::search_github(query, limit, deadline).await?,
        SearchEngine::V2exApi => platforms::search_v2ex_node_or_hot(query, limit, deadline).await?,
        SearchEngine::TencentQuote => platforms::search_stock_quote(query, deadline).await?,
        SearchEngine::BraveHtml
        | SearchEngine::BilibiliJson
        | SearchEngine::SogouHtml
        | SearchEngine::BingNewsZh
        | SearchEngine::GoogleNewsRssZh
        | SearchEngine::MoeWiki
        | SearchEngine::WikipediaSummary
        | SearchEngine::GitHubReleases
        | SearchEngine::PyPi
        | SearchEngine::Npm
        | SearchEngine::CratesIo
        | SearchEngine::Frankfurter
        | SearchEngine::Gdelt
        | SearchEngine::Reddit => sources::search(engine, query, deadline, limit).await?,
        SearchEngine::OpenMeteo | SearchEngine::Wttr | SearchEngine::JinaReader => {
            unreachable!("direct source uses a separate route")
        }
    };

    if engine == SearchEngine::Baidu {
        resolve_baidu_links(&mut raw_hits, query, deadline).await;
    }
    let parsed_any = !raw_hits.is_empty();
    let hits = if matches!(
        engine,
        SearchEngine::Frankfurter
            | SearchEngine::TencentQuote
            | SearchEngine::GitHubApi
            | SearchEngine::V2exApi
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

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn is_weather_header_line(line: &str) -> bool {
    line.contains("当地时间")
        || line.contains("温度 ℃")
        || line.contains("温度℃")
        || line.contains("每3小时提供一个预报值")
}

fn format_quick_weather_summary(city: &str, snippet: &str) -> Option<String> {
    let mut temps = Vec::<f64>::new();
    let mut max_rain = 0.0_f64;
    let mut max_prob = 0_u64;
    let mut fallback = None;

    for raw_line in snippet.lines() {
        let line = raw_line.trim();
        if line.is_empty() || is_weather_header_line(line) {
            continue;
        }
        if fallback.is_none() {
            fallback = Some(line);
        }
        if let Some(temp_idx) = line.find('℃') {
            let before = line[..temp_idx].trim_end();
            if let Some(temp) = before
                .split_whitespace()
                .next_back()
                .and_then(|token| token.parse::<f64>().ok())
            {
                temps.push(temp);
            }
        }
        if let Some(after_rain) = line.split_once("降水 ").map(|(_, rest)| rest) {
            if let Some(rain) = after_rain
                .split_once("mm")
                .and_then(|(num, _)| num.trim().parse::<f64>().ok())
            {
                if rain > max_rain {
                    max_rain = rain;
                }
            }
        }
        if let Some(prob) = line
            .split_whitespace()
            .next_back()
            .and_then(|token| token.strip_suffix('%'))
            .and_then(|num| num.parse::<u64>().ok())
        {
            max_prob = max_prob.max(prob);
        }
    }

    if let Some(&first_temp) = temps.first() {
        let min_temp = temps.iter().copied().fold(first_temp, f64::min);
        let max_temp = temps.iter().copied().fold(first_temp, f64::max);
        let rain_note = if max_rain > 0.0 || max_prob >= 30 {
            if max_prob > 0 {
                format!("有雨，最高降水概率{max_prob}%")
            } else {
                format!("有降水约{max_rain:.1}mm")
            }
        } else {
            "无明显降水".to_owned()
        };
        if temps.len() >= 2 && (max_temp - min_temp).abs() >= 0.1 {
            return Some(format!(
                "{city} {first_temp:.1}℃（未来24小时 {min_temp:.1}~{max_temp:.1}℃，{rain_note}）"
            ));
        }
        return Some(format!("{city} {first_temp:.1}℃（{rain_note}）"));
    }

    let line = fallback?;
    Some(format!("{city}：{}", line.chars().take(80).collect::<String>()))
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) async fn quick_city_weather(hint_text: &str) -> Option<String> {
    let city = weather::extract_known_city(hint_text)?;
    let query = format!("{city} 今天天气");
    let location = weather::normalized_location(&query)?;
    let deadline = Instant::now() + Duration::from_millis(1500);
    let hit = tokio::time::timeout(
        Duration::from_millis(1500),
        weather::search(&location, deadline),
    )
    .await
    .ok()??;
    format_quick_weather_summary(city, &hit.snippet)
}
