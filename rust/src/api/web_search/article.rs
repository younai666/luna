use std::time::{Duration, Instant};

use tokio::task::JoinSet;
use url::{form_urlencoded, Url};

use super::{
    ai_engines, cache_request, is_engine_ready, mark_engine_outcome, parsers, platforms, ranking,
    result_formats, transport, x_channel, FailureKind, SearchEngine, SearchQuery, WebSearchHit,
    MAX_ARTICLE_CHARS,
};

const LOCAL_ARTICLE_BUDGET: Duration = Duration::from_millis(1_600);
const READER_BUDGET: Duration = Duration::from_millis(2_800);
const MIN_READER_BUDGET: Duration = Duration::from_millis(650);
const MIN_EXA_FETCH_BUDGET: Duration = Duration::from_millis(900);
const READER_BODY_BYTES: usize = 64 * 1024;
const RAW_ARTICLE_CACHE_CHARS: usize = 8_000;
pub(crate) const DEFAULT_READ_URL_CHARS: usize = 3_600;

#[flutter_rust_bridge::frb(ignore)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ReadMode {
    #[default]
    Auto,
    Post,
    Thread,
    Comments,
}

impl ReadMode {
    pub(crate) fn from_str_name(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "post" => Self::Post,
            "thread" => Self::Thread,
            "comments" => Self::Comments,
            _ => Self::Auto,
        }
    }

    fn as_x_mode(self) -> x_channel::XReadMode {
        match self {
            Self::Auto => x_channel::XReadMode::Auto,
            Self::Post => x_channel::XReadMode::Post,
            Self::Thread => x_channel::XReadMode::Thread,
            Self::Comments => x_channel::XReadMode::Comments,
        }
    }
}

#[flutter_rust_bridge::frb(ignore)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReadUrlRequest {
    pub url: Url,
    pub mode: ReadMode,
    pub focus: Option<String>,
    pub max_chars: usize,
}

impl ReadUrlRequest {
    pub(crate) fn default_for(url: Url) -> Self {
        Self {
            url,
            mode: ReadMode::Auto,
            focus: None,
            max_chars: DEFAULT_READ_URL_CHARS,
        }
    }
}

pub(super) fn article_request_allowed(url: &Url) -> bool {
    url.as_str().len() <= 2_048
        && transport::is_public_https(url)
        && ranking::public_result_url(url.as_str()).is_some()
        && !super::baidu_redirect_url(url)
        && !url
            .host_str()
            .is_some_and(|host| ranking::is_domain(host, "r.jina.ai"))
        && !url.query_pairs().any(|(key, value)| {
            sensitive_label(&key)
                || value.contains("://")
                || looks_like_email_value(&value)
                || value.starts_with("sk-")
        })
        && !url.path_segments().into_iter().flatten().any(|segment| {
            form_urlencoded::parse(segment.as_bytes()).any(|(key, _)| sensitive_label(&key))
        })
}

fn looks_like_email_value(value: &str) -> bool {
    let Some((local, domain)) = value.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && !domain.is_empty()
        && !domain.contains('@')
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
}

fn sensitive_label(input: &str) -> bool {
    let label: String = input
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|ch| ch.to_ascii_lowercase())
        .collect();
    label.starts_with("xamz")
        || label.starts_with("xgoog")
        || label.ends_with("token")
        || label.ends_with("password")
        || matches!(
            label.as_str(),
            "apikey"
                | "auth"
                | "authorization"
                | "secret"
                | "clientsecret"
                | "pwd"
                | "passwd"
                | "signature"
                | "sig"
                | "session"
                | "sessionid"
                | "sid"
                | "credential"
                | "credentials"
                | "oauth"
                | "oauth2"
                | "reset"
                | "resetpassword"
                | "invitation"
                | "jwt"
                | "redirect"
                | "redirecturl"
                | "redirecturi"
                | "returnurl"
                | "sharekey"
                | "passcode"
                | "email"
                | "phone"
                | "refreshtoken"
                | "keypairid"
        )
}

pub(crate) fn public_article_url(raw: &str) -> Option<Url> {
    let mut url = Url::parse(raw).ok()?;
    if !article_request_allowed(&url) {
        return None;
    }
    url.set_fragment(None);
    Some(url)
}

pub(crate) async fn read_url_silently(url: &Url) -> Vec<WebSearchHit> {
    read_url_request_silently(&ReadUrlRequest::default_for(url.clone())).await
}

pub(crate) async fn read_url_request_silently(req: &ReadUrlRequest) -> Vec<WebSearchHit> {
    let deadline = Instant::now() + super::SEARCH_BUDGET;
    let key = format!("article|{:?}|{}", req.mode, req.url);
    let mut hits = tokio::time::timeout_at(
        deadline.into(),
        cache_request(key, false, |cutoff| {
            let url = req.url.clone();
            let mode = req.mode;
            async move {
                read_article_dispatched(url, mode, RAW_ARTICLE_CACHE_CHARS, deadline.min(cutoff))
                    .await
                    .into_iter()
                    .collect()
            }
        }),
    )
    .await
    .unwrap_or_default();
    let max_chars = req.max_chars.clamp(800, RAW_ARTICLE_CACHE_CHARS);
    for hit in &mut hits {
        apply_focus_and_budget(hit, req.focus.as_deref(), max_chars);
    }
    hits
}

pub(super) async fn enrich_top_articles(
    query: &SearchQuery,
    hits: &mut [WebSearchHit],
    cutoff: Instant,
) {
    let deadline = cutoff.min(Instant::now() + transport::ARTICLE_BUDGET);
    let mut jobs = JoinSet::new();
    for (index, hit) in hits.iter().take(4).enumerate() {
        let Ok(mut url) = Url::parse(&hit.url) else {
            continue;
        };
        if url.scheme() == "http" && url.set_scheme("https").is_err() {
            continue;
        }
        if !article_request_allowed(&url)
            || !ranking::can_enrich_article(&url)
            || matches!(
                hit.source,
                "arxiv"
                    | "hf_papers"
                    | "europe_pmc"
                    | "wikipedia_summary"
                    | "github_releases"
                    | "pypi"
                    | "npm"
                    | "crates_io"
                    | "frankfurter"
                    | "reddit"
            )
        {
            continue;
        }
        url.set_fragment(None);
        let anchors = ranking::extract_subject_tokens(&hit.title);
        jobs.spawn(async move {
            let article = read_url_silently_bounded(&url, deadline)
                .await
                .into_iter()
                .next()?;
            anchors
                .iter()
                .any(|anchor| ranking::contains_subject(&article.snippet, anchor))
                .then_some((index, article.snippet, article.pub_date))
        });
        if jobs.len() == 2 {
            break;
        }
    }
    while let Ok(Some(result)) = tokio::time::timeout_at(deadline.into(), jobs.join_next()).await {
        if let Ok(Some((index, excerpt, pub_date))) = result {
            add_article_excerpt(&mut hits[index], query.exact_subject.as_deref(), excerpt);
            if hits[index].pub_date.is_none() {
                hits[index].pub_date = pub_date;
            }
        }
    }
}

async fn read_url_silently_bounded(url: &Url, deadline: Instant) -> Vec<WebSearchHit> {
    tokio::time::timeout_at(
        deadline.into(),
        cache_request(format!("article|Auto|{url}"), false, |cutoff| async move {
            read_article_dispatched(url.clone(), ReadMode::Auto, MAX_ARTICLE_CHARS, deadline.min(cutoff))
                .await
                .into_iter()
                .collect()
        }),
    )
    .await
    .unwrap_or_default()
}

async fn read_article_dispatched(
    url: Url,
    mode: ReadMode,
    limit_chars: usize,
    deadline: Instant,
) -> Option<WebSearchHit> {
    // Structured zero-login platform readers run first when the URL matches.
    if let Some(x_target) = x_channel::parse_x_url(&url) {
        if let Ok(hit) = x_channel::read_x_target(&url, &x_target, mode.as_x_mode(), deadline).await
        {
            return Some(hit);
        }
    }
    if let Some(platform_target) = platforms::detect_platform_target(&url) {
        match platforms::read_platform_target(&url, &platform_target, deadline).await {
            Ok(hit) => return Some(hit),
            Err(FailureKind::HardWall)
                if matches!(platform_target, platforms::PlatformTarget::RedditPost) =>
            {
                return None;
            }
            Err(_) => {}
        }
    }
    read_article_generic(url, limit_chars, deadline).await
}

async fn read_article_generic(
    url: Url,
    limit_chars: usize,
    deadline: Instant,
) -> Option<WebSearchHit> {
    let local_deadline = deadline.min(Instant::now() + LOCAL_ARTICLE_BUDGET);
    let local = transport::fetch_article(
        url.as_str(),
        local_deadline,
        transport::MAX_SEARCH_BODY_BYTES,
    )
    .await;
    let Ok((resolved, page)) = local else {
        return None;
    };
    if let Some(page) = page.as_deref() {
        if access_gate_title(page) {
            return None;
        }
        if let Some(article) = parse_local_bounded(&resolved, page, limit_chars) {
            if !platforms::is_reddit_block_page(&resolved, &article.snippet) {
                return Some(article);
            }
            return None;
        }
    }
    // Tier 2: Jina Reader (same-origin verified, anti-bot filtered).
    let now = Instant::now();
    if deadline.saturating_duration_since(now) >= MIN_READER_BUDGET
        && is_engine_ready(SearchEngine::JinaReader, now)
    {
        let reader_url = format!("https://r.jina.ai/{resolved}");
        let response = transport::fetch_reader(
            &reader_url,
            deadline.min(now + READER_BUDGET),
            READER_BODY_BYTES,
        )
        .await;
        let article = match response {
            Ok(raw) => {
                if let Some(hit) = parse_reader_bounded(&resolved, &raw, limit_chars) {
                    if platforms::is_reddit_block_page(&resolved, &hit.snippet) {
                        mark_engine_outcome(SearchEngine::JinaReader, Ok(()), Instant::now());
                        return None;
                    }
                    Ok(hit)
                } else {
                    Err(FailureKind::SilentEmpty)
                }
            }
            Err(error) => Err(error),
        };
        mark_engine_outcome(
            SearchEngine::JinaReader,
            article.as_ref().map(|_| ()).map_err(|error| *error),
            Instant::now(),
        );
        if let Ok(hit) = article {
            return Some(hit);
        }
    }
    // Tier 3: Exa `web_fetch_exa` fallback for reached public pages with JS shells or anti-bot walls.
    let now = Instant::now();
    if deadline.saturating_duration_since(now) >= MIN_EXA_FETCH_BUDGET
        && is_engine_ready(SearchEngine::ExaMcp, now)
    {
        let res = ai_engines::fetch_exa_article(&resolved, limit_chars, deadline).await;
        mark_engine_outcome(
            SearchEngine::ExaMcp,
            res.as_ref().map(|_| ()).map_err(|e| *e),
            Instant::now(),
        );
        if let Ok(hit) = res {
            return Some(hit);
        }
    }
    None
}

#[cfg(test)]
async fn resolve_article<F>(
    local: Result<(Url, Option<String>), FailureKind>,
    reader: impl FnOnce(Url) -> F,
) -> Option<WebSearchHit>
where
    F: std::future::Future<Output = Option<WebSearchHit>>,
{
    let (url, page) = local.ok()?;
    if let Some(page) = page.as_deref() {
        if access_gate_title(page) {
            return None;
        }
        if let Some(article) = parse_local_bounded(&url, page, MAX_ARTICLE_CHARS) {
            return Some(article);
        }
    }
    reader(url).await
}

fn access_gate_title(page: &str) -> bool {
    let Some(title) = result_formats::extract_tag_inner_between(page, "<title", "</title>") else {
        return false;
    };
    let title = title.trim().to_ascii_lowercase();
    [
        "access denied",
        "sign in",
        "log in",
        "login",
        "登录",
        "请登录",
        "please verify",
        "consent",
    ]
    .into_iter()
    .any(|gate| {
        title == gate
            || title.strip_prefix(gate).is_some_and(|rest| {
                [" | ", " - ", " to "]
                    .into_iter()
                    .any(|separator| rest.starts_with(separator))
            })
    })
}

fn parse_local_bounded(url: &Url, page: &str, max_chars: usize) -> Option<WebSearchHit> {
    let (title, snippet, pub_date) = if page
        .trim_start_matches(|ch: char| ch.is_whitespace() || ch == '\u{feff}')
        .starts_with('<')
    {
        let title = result_formats::extract_tag_inner_between(page, "<title", "</title>")
            .map(|title| result_formats::clean_snippet(title, 140));
        (
            title,
            parsers::article_excerpt_bounded(page, max_chars)?,
            parsers::publication_date(page, ""),
        )
    } else {
        (None, excerpt_text_bounded(page, max_chars)?, None)
    };
    Some(WebSearchHit {
        title: title
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| label(url)),
        snippet,
        url: url.to_string(),
        pub_date,
        source: "direct_article",
    })
}

#[cfg(test)]
fn parse_reader(url: &Url, raw: &str) -> Option<WebSearchHit> {
    parse_reader_bounded(url, raw, MAX_ARTICLE_CHARS)
}

fn parse_reader_bounded(url: &Url, raw: &str, max_chars: usize) -> Option<WebSearchHit> {
    let (headers, content) = raw.split_once("Markdown Content:")?;
    let field = |name| {
        headers
            .lines()
            .find_map(|line| line.strip_prefix(name).map(str::trim))
    };
    let source = public_article_url(field("URL Source:")?)?;
    if source.origin() != url.origin()
        || headers
            .lines()
            .any(|line| line.starts_with("Warning: Target URL returned error"))
    {
        return None;
    }
    let title = field("Title:")
        .filter(|title| !title.is_empty())
        .map(|title| title.chars().take(140).collect())
        .unwrap_or_else(|| label(url));
    let mut seen = std::collections::HashSet::new();
    let pieces = content
        .lines()
        .map(str::trim)
        .filter(|line| {
            !line.is_empty()
                && seen.insert(*line)
                && !["![", "* [", "- [", "[["]
                    .into_iter()
                    .any(|prefix| line.starts_with(prefix))
        })
        .collect::<Vec<_>>()
        .join("\n");
    Some(WebSearchHit {
        title,
        snippet: excerpt_text_bounded(&pieces, max_chars)?,
        url: url.to_string(),
        pub_date: field("Published Time:").and_then(parsers::display_date),
        source: "jina_reader",
    })
}

fn excerpt_text_bounded(text: &str, max_chars: usize) -> Option<String> {
    let excerpt: String = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max_chars)
        .collect();
    (excerpt
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .take(85)
        .count()
        >= 85)
        .then_some(excerpt)
}

/// Zero-latency local focus extraction: preserves the opening ~30% lead and fills
/// remaining budget with the highest-scoring paragraphs in original document order.
pub(super) fn apply_focus_and_budget(
    hit: &mut WebSearchHit,
    focus: Option<&str>,
    max_chars: usize,
) {
    let total_chars = hit.snippet.chars().count();
    if total_chars <= max_chars {
        return;
    }
    let Some(tokens) = focus
        .map(ranking::extract_subject_tokens)
        .filter(|t| !t.is_empty())
    else {
        let mut clipped: String = hit.snippet.chars().take(max_chars.saturating_sub(24)).collect();
        clipped.push_str(&format!("\n[节选：原文约 {total_chars} 字]"));
        hit.snippet = clipped;
        return;
    };
    let paragraphs: Vec<&str> = hit
        .snippet
        .split("\n\n")
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    if paragraphs.len() <= 2 {
        let mut clipped: String = hit.snippet.chars().take(max_chars.saturating_sub(24)).collect();
        clipped.push_str(&format!("\n[节选：原文约 {total_chars} 字]"));
        hit.snippet = clipped;
        return;
    }
    let lead_budget = (max_chars * 3) / 10;
    let body_reserve = 32usize;
    let usable = max_chars.saturating_sub(body_reserve);
    let mut picked = std::collections::BTreeSet::new();
    let mut used = 0usize;
    for (idx, p) in paragraphs.iter().enumerate() {
        let len = p.chars().count() + 2;
        if idx == 0 || used + len <= lead_budget {
            picked.insert(idx);
            used += len;
        } else {
            break;
        }
    }
    let mut scored: Vec<(usize, usize)> = paragraphs
        .iter()
        .enumerate()
        .filter(|(idx, _)| !picked.contains(idx))
        .map(|(idx, p)| {
            let score = tokens
                .iter()
                .filter(|tok| ranking::contains_subject(p, tok))
                .count();
            (idx, score)
        })
        .filter(|(_, score)| *score > 0)
        .collect();
    scored.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    for (idx, _) in scored {
        let len = paragraphs[idx].chars().count() + 2;
        if used + len <= usable {
            picked.insert(idx);
            used += len;
        }
    }
    let mut out = picked
        .into_iter()
        .map(|idx| paragraphs[idx])
        .collect::<Vec<_>>()
        .join("\n\n");
    if out.chars().count() > usable {
        out = out.chars().take(usable).collect();
    }
    out.push_str(&format!("\n[节选：已围绕焦点筛选，原文约 {total_chars} 字]"));
    hit.snippet = out;
}

fn label(url: &Url) -> String {
    format!("{}{}", url.host_str().unwrap_or_default(), url.path())
        .chars()
        .take(140)
        .collect()
}

pub(super) fn add_article_excerpt(
    hit: &mut WebSearchHit,
    exact_subject: Option<&str>,
    excerpt: String,
) {
    let snippet_chars = hit.snippet.chars().count();
    if excerpt.chars().count() <= snippet_chars
        || exact_subject.is_some_and(|subject| !ranking::contains_subject(&excerpt, subject))
    {
        return;
    }
    if hit.snippet.is_empty() || excerpt.contains(&hit.snippet) {
        hit.snippet = excerpt;
    } else {
        // Keep facts from the indexed snippet even if the article supplies new details.
        hit.snippet.push('\n');
        hit.snippet.extend(
            excerpt
                .chars()
                .take(MAX_ARTICLE_CHARS.saturating_sub(snippet_chars + 1)),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_urls_require_public_https_without_private_paths_or_parameters() {
        for raw in [
            "http://example.org/article",
            "https://127.0.0.1/a",
            "https://[::1]/article",
            "https://169.254.169.254/item",
            "https://router.internal/guide",
            "https://host.local/p",
            "https://example.org:8443/a",
            "https://user:pass@example.org/a",
            "https://example.org/reset-password/a",
            "https://example.org/a?access%5Ftoken=private",
            "https://example.org/a?X-Amz-Signature=signed",
            "https://example.org/a?redirect=https://localhost/",
            "https://r.jina.ai/https://example.org",
        ] {
            assert!(public_article_url(raw).is_none(), "{raw}");
        }
        let url = public_article_url("https://example.org/guide?id=10#section").unwrap();
        assert_eq!(url.as_str(), "https://example.org/guide?id=10");
    }

    #[tokio::test]
    async fn reader_is_only_used_when_a_reached_public_page_has_no_usable_local_body() {
        let url = public_article_url("https://example.org/article").unwrap();
        let prose = "The report describes the final measurements and explains how the original result was verified. ";
        let local = format!("<article><p>{}</p></article>", prose.repeat(3));
        let hit = resolve_article(Ok((url.clone(), Some(local))), |_| async {
            panic!("an article that parses locally needs no reader")
        })
        .await
        .unwrap();
        assert_eq!(hit.source, "direct_article");

        let markdown = format!("Title: Public test article\nURL Source: {url}\nPublished Time: 2026-12-08T01:02:03+00:00\n\nMarkdown Content:\n{}", prose.repeat(300));
        for page in [None, Some("<div id='root'></div>".into())] {
            let raw = &markdown;
            let hit = resolve_article(Ok((url.clone(), page)), |url| async move {
                parse_reader(&url, raw)
            })
            .await
            .unwrap();
            assert_eq!(hit.source, "jina_reader");
            assert_eq!(hit.pub_date.as_deref(), Some("2026-12-08"));
            assert_eq!(hit.snippet.chars().count(), MAX_ARTICLE_CHARS);
        }
        assert!(parse_reader(&url, &markdown.replace("example.org", "localhost")).is_none());
        assert!(parse_reader(
            &url,
            &markdown.replace(
                "Markdown Content:",
                "Warning: Target URL returned error 403\nMarkdown Content:"
            )
        )
        .is_none());
        assert!(resolve_article(Err(FailureKind::SoftError), |_| async {
            panic!("a failed connection cannot authorize a reader relay")
        })
        .await
        .is_none());
        assert!(resolve_article(
            Ok((
                url,
                Some(format!(
                    "<title>Sign in - Account</title><main><p>{prose}{prose}</p></main>"
                ))
            )),
            |_| async { panic!("a sign-in page must not be relayed") }
        )
        .await
        .is_none());
    }

    #[test]
    fn landing_page_fallback_reads_homepage_and_focus_crops_in_order() {
        let home_url = public_article_url("https://www.rust-lang.org/").unwrap();
        let homepage = r#"<!doctype html><html><head>
            <title>Rust Programming Language</title>
            <meta name="description" content="A language empowering everyone to build reliable and efficient software.">
        </head><body>
            <header><nav><a href="/learn">Learn</a></nav></header>
            <main><h1>Rust</h1><h2>Why Rust?</h2><p>Performance</p><p>Reliability</p><p>Productivity</p></main>
        </body></html>"#;
        let hit = parse_local_bounded(&home_url, homepage, 2_400).unwrap();
        assert_eq!(hit.title, "Rust Programming Language");
        assert!(hit.snippet.contains("reliable and efficient software"));
        assert!(!hit.snippet.contains("Learn"));

        let mut long_hit = WebSearchHit {
            title: "Guide".into(),
            snippet: format!(
                "Intro lead paragraph.\n\n{}\n\nTarget ownership borrow checker explanation here.\n\n{}",
                "Unrelated filler text sentence. ".repeat(30),
                "Trailing notes paragraph. ".repeat(30),
            ),
            url: home_url.to_string(),
            pub_date: None,
            source: "direct_article",
        };
        apply_focus_and_budget(&mut long_hit, Some("ownership borrow"), 520);
        assert!(long_hit.snippet.starts_with("Intro lead paragraph."));
        assert!(long_hit.snippet.contains("ownership borrow checker"));
        assert!(long_hit.snippet.contains("已围绕焦点筛选"));
        assert!(long_hit.snippet.chars().count() <= 520);
    }
}
