use std::{
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};

use reqwest::{redirect, Client};
use url::Url;

use crate::provider_endpoint::{loopback_or_public, ProviderDns, PublicWebDns};

use super::{article_url_allowed, FailureKind, SEARCH_REQUEST_BUDGET};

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
                && (articles && article_url_allowed(url)
                    || !articles
                        && url
                            .host_str()
                            .is_some_and(|host| ENGINE_HOSTS.contains(&host))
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

pub(super) fn is_public_https(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port_or_known_default() == Some(443)
        && url.host().and_then(loopback_or_public) == Some(false)
        && url.username().is_empty()
        && url.password().is_none()
}

/// Calendar date in UTC+8 for requests without a device-local timestamp.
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

pub(super) async fn fetch_text(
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
