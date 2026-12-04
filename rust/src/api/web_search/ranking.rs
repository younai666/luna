use std::collections::HashSet;

use url::{form_urlencoded, Url};

use crate::provider_endpoint::loopback_or_public;

use super::{
    baidu_redirect_url, contains_cjk, is_international_news, news_terms, sources, SearchQuery,
    SocialPlatform, WebSearchHit, RRF_K,
};

pub(super) fn relevant_hits(query: &SearchQuery, hits: Vec<WebSearchHit>) -> Vec<WebSearchHit> {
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

pub(super) fn contains_subject(text: &str, subject: &str) -> bool {
    if subject.is_empty() {
        return false;
    }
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

pub(super) fn extract_subject_tokens(query: &str) -> Vec<String> {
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

pub(super) fn is_domain(host: &str, domain: &str) -> bool {
    let host = host.trim_end_matches('.');
    host == domain
        || host
            .strip_suffix(domain)
            .is_some_and(|prefix| prefix.ends_with('.'))
}

pub(super) fn article_url_allowed(url: &Url) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    ![
        "arxiv.org",
        "news.google.com",
        "zhihu.com",
        "weixin.qq.com",
        "twitter.com",
        "x.com",
        "xiaohongshu.com",
        "bilibili.com",
        "douyin.com",
        "reddit.com",
    ]
    .iter()
    .any(|domain| is_domain(host, domain))
        && !baidu_redirect_url(url)
        && !url.query_pairs().any(|(key, _)| {
            matches!(
                key.to_ascii_lowercase().as_str(),
                "token"
                    | "access_token"
                    | "api_key"
                    | "key"
                    | "password"
                    | "secret"
                    | "auth"
                    | "signature"
                    | "session"
                    | "sessionid"
            )
        })
}

pub(super) fn public_result_url(raw: &str) -> Option<Url> {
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

pub(super) fn is_listing(url: &Url, title: &str) -> bool {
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

pub(super) fn social_content_key(url: &Url) -> Option<(SocialPlatform, &str)> {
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

pub(super) fn canonicalize_url(raw: &str) -> String {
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

pub(super) fn normalize_title_key(title: &str) -> String {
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
