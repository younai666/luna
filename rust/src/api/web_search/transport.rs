use std::{
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};

use reqwest::{redirect, Client};
use ring::rand::{SecureRandom, SystemRandom};
use url::Url;

use crate::provider_endpoint::{loopback_or_public, ProviderDns, PublicWebDns};

use super::{article_request_allowed, FailureKind, SEARCH_REQUEST_BUDGET};

/// Bounded response reads; Baidu places some result cards after large inline assets.
pub(super) const MAX_SEARCH_BODY_BYTES: usize = 512 * 1024;
pub(super) const MAX_BAIDU_BODY_BYTES: usize = 1536 * 1024;
const CONNECT_BUDGET: Duration = Duration::from_millis(3800);
pub(super) const ARTICLE_BUDGET: Duration = Duration::from_millis(2500);
pub(super) const BROWSER_UA: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
pub(super) const APP_UA: &str = "Luna/1.0 (https://github.com/younai666/luna; public search)";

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

const ENGINE_HOSTS: &[&str] = &[
    "api.bilibili.com",
    "b23.tv",
    "search.brave.com",
    "www.sogou.com",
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
    "api.github.com",
    "raw.githubusercontent.com",
    "developers.openai.com",
    "platform.claude.com",
    "static.rust-lang.org",
    "rust.facepunch.com",
    "www.kernel.org",
    "www.python.org",
    "storage.googleapis.com",
    "api-docs.deepseek.com",
    "aistudio.google.com",
    "huggingface.co",
    "www.ebi.ac.uk",
    "pypi.org",
    "registry.npmjs.org",
    "crates.io",
    "api.frankfurter.dev",
    "api.gdeltproject.org",
    "www.reddit.com",
    "www.v2ex.com",
    "r.jina.ai",
    "mcp.exa.ai",
    "api.tavily.com",
    "api.you.com",
    "api.fxtwitter.com",
    "api.twitter.com",
    "x.com",
    "abs.twimg.com",
    "status.d420.de",
    "qt.gtimg.cn",
    "smartbox.gtimg.cn",
    "newsnow.busiyi.world",
    "trends24.in",
    "tweets24.com",
    "getdaytrends.com",
];

pub(super) fn search_client(articles: bool) -> Result<&'static Client, FailureKind> {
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
                && (articles && article_request_allowed(url)
                    || !articles
                        && url
                            .host_str()
                            .is_some_and(|host| ENGINE_HOSTS.contains(&host))
                        && !sogou_gate_url(url)
                        && attempt.previous().first().is_some_and(|origin| {
                            (origin.host() == url.host() && origin.host_str() != Some("r.jina.ai"))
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

pub(super) fn is_public_https(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port_or_known_default() == Some(443)
        && url.host().and_then(loopback_or_public) == Some(false)
        && url.username().is_empty()
        && url.password().is_none()
}

fn sogou_gate_url(url: &Url) -> bool {
    url.host_str() == Some("www.sogou.com") && url.path().starts_with("/antispider")
}

fn language_for(url: &Url) -> &'static str {
    if url.host_str() == Some("search.brave.com") {
        return if url
            .query_pairs()
            .any(|(key, value)| key == "q" && super::contains_cjk(&value))
        {
            "zh-CN,zh;q=0.9,en;q=0.8"
        } else {
            "en-US,en;q=0.9"
        };
    }
    let is_chinese = url
        .query_pairs()
        .any(|(key, value)| matches!(key.as_ref(), "hl" | "setlang") && value.starts_with("zh"));
    if !is_chinese
        && matches!(
            url.host_str(),
            Some(
                "www.bing.com"
                    | "news.google.com"
                    | "hn.algolia.com"
                    | "en.wikipedia.org"
                    | "export.arxiv.org"
            )
        )
    {
        "en-US,en;q=0.9"
    } else {
        "zh-CN,zh;q=0.9,en;q=0.8"
    }
}

fn bilibili_cookie() -> Result<&'static str, FailureKind> {
    static COOKIE: OnceLock<String> = OnceLock::new();
    if let Some(cookie) = COOKIE.get() {
        return Ok(cookie);
    }
    let mut bytes = [0; 8];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| FailureKind::SoftError)?;
    Ok(COOKIE.get_or_init(|| format!("buvid3={:016X}infoc", u64::from_ne_bytes(bytes))))
}

pub(super) fn contains_gate_wall(body: &str) -> bool {
    let head = &body[..body.floor_char_boundary(body.len().min(32 * 1024))];
    let lower = head.to_ascii_lowercase();
    GATE_MARKERS
        .iter()
        .any(|marker| head.contains(marker) || lower.contains(marker))
}

pub(super) async fn fetch_bounded_text(
    url: &str,
    user_agent: &str,
    deadline: Instant,
) -> Result<String, FailureKind> {
    fetch_text(url, user_agent, deadline, MAX_SEARCH_BODY_BYTES, false).await
}

pub(super) async fn fetch_reader(
    raw_url: &str,
    deadline: Instant,
    limit: usize,
) -> Result<String, FailureKind> {
    if Url::parse(raw_url)
        .ok()
        .is_none_or(|url| url.host_str() != Some("r.jina.ai"))
    {
        return Err(FailureKind::SoftError);
    }
    fetch_text(raw_url, APP_UA, deadline, limit, false).await
}

pub(super) async fn fetch_text(
    raw_url: &str,
    user_agent: &str,
    deadline: Instant,
    limit: usize,
    articles: bool,
) -> Result<String, FailureKind> {
    fetch_response(raw_url, user_agent, deadline, limit, articles)
        .await
        .and_then(|(_, body)| body.ok_or(FailureKind::HardWall))
}

/// Missing content means the guarded request reached a verified challenge.
pub(super) async fn fetch_article(
    raw_url: &str,
    deadline: Instant,
    limit: usize,
) -> Result<(Url, Option<String>), FailureKind> {
    fetch_response(raw_url, BROWSER_UA, deadline, limit, true).await
}

fn nitter_client() -> Result<&'static Client, FailureKind> {
    static CLIENT: OnceLock<Client> = OnceLock::new();
    if let Some(client) = CLIENT.get() {
        return Ok(client);
    }
    // Dynamic third-party Nitter mirrors MUST use PublicWebDns + no_proxy and
    // stay on the exact same HTTPS host to eliminate SSRF/redirect risks.
    let client = Client::builder()
        .referer(false)
        .no_proxy()
        .dns_resolver(Arc::new(PublicWebDns))
        .connect_timeout(CONNECT_BUDGET)
        .redirect(redirect::Policy::custom(|attempt| {
            let url = attempt.url();
            if attempt.previous().len() <= 2
                && is_public_https(url)
                && attempt
                    .previous()
                    .first()
                    .is_some_and(|origin| origin.host() == url.host())
            {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()
        .map_err(|_| FailureKind::SoftError)?;
    Ok(CLIENT.get_or_init(|| client))
}

async fn read_bounded_body(
    mut response: reqwest::Response,
    limit: usize,
) -> Result<String, FailureKind> {
    let mut bytes = Vec::with_capacity(limit.min(8192));
    while let Some(chunk) = response.chunk().await.map_err(|_| FailureKind::SoftError)? {
        let keep = chunk.len().min(limit - bytes.len());
        bytes.extend_from_slice(&chunk[..keep]);
        if bytes.len() == limit {
            break;
        }
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

pub(super) async fn fetch_nitter_text(
    raw_url: &str,
    deadline: Instant,
) -> Result<String, FailureKind> {
    let url = Url::parse(raw_url).map_err(|_| FailureKind::SoftError)?;
    if !is_public_https(&url) {
        return Err(FailureKind::SoftError);
    }
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(FailureKind::SoftError);
    }
    let response = nitter_client()?
        .get(url)
        .timeout(remaining.min(SEARCH_REQUEST_BUDGET))
        .header("User-Agent", BROWSER_UA)
        .header(
            "Accept",
            "text/html, application/xhtml+xml;q=0.9, */*;q=0.8",
        )
        .header("Accept-Language", "en-US,en;q=0.9")
        .send()
        .await
        .map_err(|_| FailureKind::SoftError)?;
    match response.status().as_u16() {
        202 | 401 | 403 | 412 | 429 | 451 => return Err(FailureKind::HardWall),
        200..=299 => (),
        _ => return Err(FailureKind::SoftError),
    }
    let body = read_bounded_body(response, MAX_SEARCH_BODY_BYTES).await?;
    if contains_gate_wall(&body) {
        return Err(FailureKind::HardWall);
    }
    Ok(body)
}

pub(super) async fn fetch_fixed_get(
    raw_url: &str,
    headers: &[(&str, &str)],
    deadline: Instant,
    limit: usize,
    check_html_gate: bool,
) -> Result<(u16, reqwest::header::HeaderMap, String), FailureKind> {
    let url = Url::parse(raw_url).map_err(|_| FailureKind::SoftError)?;
    if !is_public_https(&url)
        || !url
            .host_str()
            .is_some_and(|host| ENGINE_HOSTS.contains(&host))
    {
        return Err(FailureKind::SoftError);
    }
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(FailureKind::SoftError);
    }
    let mut request = search_client(false)?
        .get(url)
        .timeout(remaining.min(SEARCH_REQUEST_BUDGET));
    for &(name, value) in headers {
        request = request.header(name, value);
    }
    let response = request.send().await.map_err(|_| FailureKind::SoftError)?;
    let status = response.status().as_u16();
    let resp_headers = response.headers().clone();
    let body = read_bounded_body(response, limit).await?;
    if check_html_gate && contains_gate_wall(&body) {
        return Err(FailureKind::HardWall);
    }
    Ok((status, resp_headers, body))
}

pub(super) async fn fetch_fixed_post(
    raw_url: &str,
    json_body: Option<&str>,
    headers: &[(&str, &str)],
    deadline: Instant,
    limit: usize,
) -> Result<(u16, reqwest::header::HeaderMap, String), FailureKind> {
    let url = Url::parse(raw_url).map_err(|_| FailureKind::SoftError)?;
    if !is_public_https(&url)
        || !url
            .host_str()
            .is_some_and(|host| ENGINE_HOSTS.contains(&host))
    {
        return Err(FailureKind::SoftError);
    }
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(FailureKind::SoftError);
    }
    let mut request = search_client(false)?
        .post(url)
        .timeout(remaining.min(SEARCH_REQUEST_BUDGET));
    for &(name, value) in headers {
        request = request.header(name, value);
    }
    if let Some(body) = json_body {
        request = request.body(body.to_owned());
    }
    let response = request.send().await.map_err(|_| FailureKind::SoftError)?;
    let status = response.status().as_u16();
    let resp_headers = response.headers().clone();
    let body = read_bounded_body(response, limit).await?;
    Ok((status, resp_headers, body))
}

pub(super) async fn resolve_fixed_redirect(
    raw_url: &str,
    expected_host: &str,
    deadline: Instant,
) -> Result<Url, FailureKind> {
    static NO_REDIRECT: OnceLock<Client> = OnceLock::new();
    let url = Url::parse(raw_url).map_err(|_| FailureKind::SoftError)?;
    if !is_public_https(&url)
        || url.host_str() != Some(expected_host)
        || !ENGINE_HOSTS.contains(&expected_host)
    {
        return Err(FailureKind::SoftError);
    }
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(FailureKind::SoftError);
    }
    let client = NO_REDIRECT.get_or_init(|| {
        Client::builder()
            .dns_resolver(Arc::new(ProviderDns))
            .referer(false)
            .connect_timeout(CONNECT_BUDGET)
            .redirect(redirect::Policy::none())
            .build()
            .expect("fixed no-redirect client")
    });
    let response = client
        .get(url.clone())
        .header("User-Agent", BROWSER_UA)
        .timeout(remaining.min(Duration::from_millis(2_500)))
        .send()
        .await
        .map_err(|_| FailureKind::SoftError)?;
    if !response.status().is_redirection() {
        return Err(FailureKind::SoftError);
    }
    let location = response
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|value| value.to_str().ok())
        .ok_or(FailureKind::SoftError)?;
    url.join(location).map_err(|_| FailureKind::SoftError)
}

async fn fetch_response(
    raw_url: &str,
    user_agent: &str,
    deadline: Instant,
    limit: usize,
    articles: bool,
) -> Result<(Url, Option<String>), FailureKind> {
    let url = Url::parse(raw_url).map_err(|_| FailureKind::SoftError)?;
    if !is_public_https(&url)
        || (articles && !article_request_allowed(&url))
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
    let language = language_for(&url);
    let bilibili = !articles && url.host_str() == Some("api.bilibili.com");
    let sogou = !articles && url.host_str() == Some("www.sogou.com");
    let reader = !articles && url.host_str() == Some("r.jina.ai");
    let accept = if articles {
        "text/html, application/xhtml+xml;q=0.9, text/plain;q=0.8"
    } else {
        match url.host_str() {
            Some("api.bilibili.com") => "application/json, text/javascript, */*;q=0.01",
            Some("r.jina.ai") => "text/plain",
            Some("www.sogou.com" | "search.brave.com") => "text/html, application/xhtml+xml;q=0.9, */*;q=0.8",
            _ => "application/rss+xml, application/atom+xml, application/xml, application/json, text/html;q=0.9, */*;q=0.8",
        }
    };
    let mut request = search_client(articles)?
        .get(url)
        .timeout(remaining.min(SEARCH_REQUEST_BUDGET))
        .header("User-Agent", user_agent)
        .header("Accept", accept)
        .header("Accept-Language", language);
    if bilibili {
        request = request
            .header("Referer", "https://www.bilibili.com/")
            .header("Cookie", bilibili_cookie()?);
    }
    if reader {
        request = request.header("X-Timeout", "2");
    }
    let mut response = request.send().await.map_err(|_| FailureKind::SoftError)?;
    let status = response.status().as_u16();
    let effective_url = response.url().clone();
    let article_wall_status = matches!(status, 403 | 412 | 429);
    if articles {
        if !(response.status().is_success() || article_wall_status) {
            return Err(FailureKind::SoftError);
        }
        if response
            .headers()
            .get("cf-mitigated")
            .is_some_and(|value| value == "challenge")
        {
            return Ok((effective_url, None));
        }
        let readable = response
            .headers()
            .get("Content-Type")
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| {
                matches!(
                    value.split(';').next(),
                    Some("text/html" | "application/xhtml+xml" | "text/plain")
                )
            });
        if !readable {
            return Err(FailureKind::SoftError);
        }
    } else {
        match status {
            202 | 401 | 403 | 412 | 429 | 451 => return Err(FailureKind::HardWall),
            200..=299 => (),
            404 => return Ok((effective_url, Some(String::new()))),
            300..=399
                if response
                    .headers()
                    .get("Location")
                    .and_then(|value| value.to_str().ok())
                    .is_some_and(|location| {
                        location.contains("wappass.baidu.com")
                            || sogou
                                && response
                                    .url()
                                    .join(location)
                                    .is_ok_and(|url| sogou_gate_url(&url))
                    }) =>
            {
                return Err(FailureKind::HardWall)
            }
            _ => return Err(FailureKind::SoftError),
        }
    }
    let limit = if articles && article_wall_status {
        limit.min(32 * 1024)
    } else {
        limit
    };
    let mut bytes = Vec::with_capacity(limit.min(8192));
    while let Some(chunk) = response.chunk().await.map_err(|_| FailureKind::SoftError)? {
        let keep = chunk.len().min(limit - bytes.len());
        bytes.extend_from_slice(&chunk[..keep]);
        if bytes.len() == limit {
            break;
        }
    }
    let body = String::from_utf8_lossy(&bytes).into_owned();
    if contains_gate_wall(&body) || sogou && body.contains("search.sogoucdn.com/anticaptcha/") {
        return if articles {
            Ok((effective_url, None))
        } else {
            Err(FailureKind::HardWall)
        };
    }
    if articles && article_wall_status {
        return Err(FailureKind::SoftError);
    }
    Ok((effective_url, Some(body)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn news_language_uses_edition_without_leaking_across_requests() {
        let cases = [
            ("https://www.bing.com/news/search?setlang=zh-hans", "zh-CN"),
            ("https://www.bing.com/news/search?setlang=en-US", "en-US"),
            ("https://news.google.com/rss/search?hl=zh-CN", "zh-CN"),
            ("https://news.google.com/rss/search?hl=en-US", "en-US"),
            ("https://search.brave.com/search?q=Rust+release", "en-US"),
            (
                "https://search.brave.com/search?q=%E8%8A%B1%E7%81%AF",
                "zh-CN",
            ),
        ];
        for (raw, expected) in cases {
            let url = Url::parse(raw).unwrap();
            assert!(language_for(&url).starts_with(expected), "{raw}");
        }
    }

    #[test]
    fn anonymous_cookie_is_process_local_and_sogou_gate_has_a_fixed_host() {
        let cookie = bilibili_cookie().unwrap();
        let identifier = cookie
            .strip_prefix("buvid3=")
            .unwrap()
            .strip_suffix("infoc")
            .unwrap();
        assert!(identifier.len() == 16 && identifier.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_eq!(bilibili_cookie().unwrap(), cookie);
        assert!(sogou_gate_url(
            &Url::parse("https://www.sogou.com/antispider/").unwrap()
        ));
        assert!(!sogou_gate_url(
            &Url::parse("https://example.org/antispider/").unwrap()
        ));
    }
}
