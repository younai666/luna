use std::collections::HashSet;

use crate::chat_time::parse_date_fmt;
use jiff::civil::Date;
use url::{form_urlencoded, Url};

use crate::provider_endpoint::loopback_or_public;

use super::{
    baidu_redirect_url, contains_cjk, has_freshness_cue, news_terms, search_spelling, sources,
    SearchQuery, SocialPlatform, WebSearchHit, RRF_K,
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
                if platform == SocialPlatform::Reddit {
                    !sources::is_reddit_thread(&url)
                } else if platform == SocialPlatform::GitHub {
                    !url.host_str().is_some_and(|h| is_domain(h, "github.com"))
                } else if platform == SocialPlatform::V2ex {
                    !url.host_str().is_some_and(|h| is_domain(h, "v2ex.com"))
                } else {
                    social_content_key(&url).is_none_or(|(source, _)| source != platform)
                }
            }) {
                return None;
            }
            hit.url = url.into();
            Some(hit)
        })
        .collect();
    if sources::chinese_headline_feed(query) {
        return hits;
    }
    if super::wants_paper(&query.keywords) && query.platform.is_none() {
        let terms = query.for_engine(super::SearchEngine::HuggingFacePapers);
        let anchors = extract_subject_tokens(&terms);
        let acronyms: Vec<_> = terms
            .split_whitespace()
            .filter(|term| term.len() >= 4 && term.bytes().all(|c| c.is_ascii_uppercase()))
            .collect();
        if !anchors.is_empty() {
            return hits
                .into_iter()
                .filter(|hit| {
                    let in_title = anchors
                        .iter()
                        .filter(|a| contains_subject(&hit.title, a))
                        .count();
                    let matched = anchors
                        .iter()
                        .filter(|a| {
                            contains_subject(&hit.title, a) || contains_subject(&hit.snippet, a)
                        })
                        .count();
                    // Papers often discuss other systems in their abstract. Keep a named
                    // model identifier such as R1 in the title when looking up its paper.
                    let mut named = anchors.iter().filter(|a| {
                        a.bytes().any(|c| c.is_ascii_digit())
                            && a.bytes().any(|c| c.is_ascii_alphabetic())
                    });
                    matched >= (anchors.len() * 2).div_ceil(3)
                        && in_title >= anchors.len().div_ceil(3)
                        && named.all(|a| contains_subject(&hit.title, a))
                        && acronyms.iter().all(|a| {
                            contains_subject(&hit.title, a) || contains_subject(&hit.snippet, a)
                        })
                })
                .collect();
        }
    }
    if let Some(release) = &query.release {
        let signals = SearchSignals::new(query, super::current_search_date());
        return hits
            .into_iter()
            .filter(|hit| release.matches(hit) && signals.recent(hit))
            .collect();
    }
    if let Some(subject) = exact_subject(query) {
        let mut qualified: Vec<_> = hits
            .into_iter()
            .filter(|hit| {
                let named = contains_subject(&hit.title, &subject)
                    || contains_subject(&hit.snippet, &subject);
                if named && query.keywords.ends_with(" Wiki") {
                    let detail = query
                        .keywords
                        .trim_end_matches(" Wiki")
                        .trim_start_matches(subject.as_ref())
                        .trim();
                    let detail = question_parts(detail).map_or(detail, |(head, _)| head);
                    let detail = detail.trim_start_matches("隐藏");
                    let terms = extract_subject_tokens(detail);
                    return terms
                        .iter()
                        .filter(|t| {
                            contains_subject(&hit.title, t) || contains_subject(&hit.snippet, t)
                        })
                        .count()
                        >= terms.len().div_ceil(2);
                }
                named
            })
            .collect();
        qualified.sort_by_key(|hit| !contains_subject(&hit.title, &subject));
        qualified
    } else {
        if reddit {
            filter_coherent_hits(&sources::reddit_terms(&query.keywords), hits)
        } else if super::topical_query(&query.keywords) {
            filter_coherent_hits(&news_terms(&query.keywords), hits)
        } else {
            filter_coherent_hits(&query.keywords, hits)
        }
    }
}

fn exact_subject(query: &SearchQuery) -> Option<std::borrow::Cow<'_, str>> {
    if sources::moe_requested(query) || sources::wikipedia_requested(query) {
        Some(sources::wiki_subject(query).into())
    } else if query.platform == Some(SocialPlatform::Bilibili) {
        query
            .exact_subject
            .as_deref()
            .map(sources::bilibili_subject)
    } else {
        query.exact_subject.as_deref().map(Into::into)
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
    search_spelling(text)
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Extract a short subject and a predicate for secondary Chinese keyword searches.
pub(super) fn question_parts(query: &str) -> Option<(&str, &str)> {
    let (head, tail) = ["为什么", "为何", "怎么", "如何", "摊还", "有多"]
        .iter()
        .filter_map(|cue| query.split_once(cue))
        .min_by_key(|(head, _)| head.len())?;
    let head = head.trim().trim_end_matches('是');
    let head = head.rsplit_once('的').map_or(head, |(_, noun)| noun);
    let tail = tail
        .trim()
        .trim_start_matches(['会', '能'])
        .trim_end_matches('的');
    ((2..=6).contains(&head.chars().count()) && !head.contains(' ')).then_some((head, tail))
}

pub(crate) fn filter_coherent_hits(query: &str, hits: Vec<WebSearchHit>) -> Vec<WebSearchHit> {
    let anchors = extract_subject_tokens(query);
    if anchors.is_empty() {
        return hits;
    }
    let mixed = anchors
        .iter()
        .any(|t| t.is_ascii() && t.bytes().any(|c| c.is_ascii_alphabetic()))
        && anchors.iter().any(|t| !t.is_ascii());
    let minimum =
        if query.split_whitespace().any(|part| part.ends_with('吗')) && query.contains(' ') {
            anchors.len().div_ceil(3).min(3)
        } else if anchors.iter().all(|word| word.is_ascii()) {
            anchors.len().div_ceil(2)
        } else {
            anchors.len().div_ceil(3).min(5)
        };
    let subject = question_parts(query).map(|(head, _)| head);
    let subject_parts = subject
        .and_then(|s| s.split_once('上'))
        .filter(|(a, b)| a.chars().count() >= 2 && b.chars().count() >= 2);
    let required = query
        .split_whitespace()
        .filter(|word| {
            let acronym =
                (2..=6).contains(&word.len()) && word.bytes().all(|c| c.is_ascii_uppercase());
            let single_character = word.chars().count() == 1
                && contains_cjk(word)
                && (query.contains("怎么读") || query.contains("读音"));
            acronym || single_character || (super::has_kana(word) && query.contains(' '))
        })
        .collect::<Vec<_>>();
    let phrases: Vec<_> = query
        .split_whitespace()
        .filter(|s| {
            contains_cjk(s)
                && (3..=8).contains(&s.chars().count())
                && !has_freshness_cue(s)
                && !["现在", "为什么", "怎么", "如何", "什么", "对比", "区别"]
                    .iter()
                    .any(|cue| s.contains(cue))
        })
        .collect();
    let comparison = query.contains("区别") || query.contains("对比");
    let predicate = query
        .split_once("有没有")
        .map(|(_, predicate)| {
            predicate
                .split('的')
                .filter(|part| part.chars().count() >= 2)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let mut qualified: Vec<_> = hits
        .into_iter()
        .filter_map(|hit| {
            let title = search_spelling(headline_content(&hit.title)).to_ascii_lowercase();
            let snippet = search_spelling(&hit.snippet).to_ascii_lowercase();
            let mentions =
                |term: &str| contains_subject(&title, term) || contains_subject(&snippet, term);
            if hit.source == "europe_pmc" {
                let names = super::research::life_science_terms(query)?;
                return names.split_whitespace().all(mentions).then_some((100, hit));
            }
            if subject.is_some_and(|term| !mentions(term))
                && !subject_parts.is_some_and(|(a, b)| mentions(a) && mentions(b))
                || !required.iter().all(|term| mentions(term))
                || required
                    .iter()
                    .any(|term| super::has_kana(term) && !contains_subject(&title, term))
                || query.contains("游戏") && !mentions("游戏") && !mentions("game")
                || comparison && !phrases.iter().all(|term| mentions(term))
                || !predicate.iter().all(|term| mentions(term))
                || !phrases.is_empty()
                    && subject.is_none()
                    && !mixed
                    && query.contains(' ')
                    && !phrases.iter().any(|term| mentions(term))
            {
                return None;
            }
            let mut matched = 0;
            let mut latin = false;
            let mut cjk = false;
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
                    let score = 2 * usize::from(contains(&title)) + usize::from(contains(&snippet));
                    if score > 0 {
                        matched += 1;
                        latin |= token.is_ascii();
                        cjk |= !token.is_ascii();
                    }
                    score
                })
                .sum();
            (matched >= minimum
                && (!mixed || latin && (cjk || !contains_cjk(&title) && matched >= 2)))
                .then_some((score, hit))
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
        "arxiv",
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
    let query = search_spelling(query);
    let mut tokens: Vec<String> = Vec::new();

    // 1. Significant Latin / numeric tokens (>= 2 chars, excluding generic stopwords).
    for raw in query.split(|c: char| !c.is_ascii_alphanumeric()) {
        let lower = raw.to_ascii_lowercase();
        if lower.len() >= 2
            && lower.is_ascii()
            && !LATIN_STOPWORDS.contains(&lower.as_str())
            && !super::is_current_year(&lower)
            && !tokens.contains(&lower)
        {
            tokens.push(lower);
        }
    }

    // 2. Significant CJK character bigrams (stripping generic time/question words).
    let cleaned_cjk = [
        "今天",
        "今日",
        "最新",
        "剛剛",
        "刚刚",
        "現在",
        "现在",
        "最近",
        "今年",
        "时效",
        "为什么",
        "为何",
        "触发",
        "如何",
        "怎么",
        "什么",
        "什麼",
        "怎么样",
        "怎麼樣",
        "多少",
        "版本",
        "论文",
        "模型",
        "新闻",
        "新聞",
        "天气",
        "更新",
        "發布",
        "发布",
        "热搜",
        "这是什么梗",
        "是什么梗",
        "来源",
        "起源",
        "来历",
        "网络新梗",
        "網路新梗",
        "游戏机制",
        "遊戲機制",
        "百科",
        "资讯",
        "热点",
        "头条",
    ]
    .into_iter()
    .fold(query, |text, noise| text.replace(noise, " "));
    for seg in
        cleaned_cjk.split(|c| !matches!(c, '\u{3400}'..='\u{9fff}' | '\u{3040}'..='\u{30ff}'))
    {
        let cjk_chars: Vec<_> = seg.chars().collect();
        for win in cjk_chars.windows(2) {
            let bg: String = win.iter().collect();
            if !tokens.contains(&bg) {
                tokens.push(bg);
            }
        }
    }

    tokens
}

/// Weighted Reciprocal Rank Fusion + canonical URL & fuzzy title deduplication
/// with field-wise snippet absorption (distilled from `free-search-mcp/rank.rs`).
#[cfg(test)]
pub(crate) fn fuse_and_dedup_rrf(
    batches: Vec<(f64, Vec<WebSearchHit>)>,
    limit: usize,
) -> Vec<WebSearchHit> {
    rank_results(batches, None, limit)
}

pub(super) fn rank_results(
    batches: Vec<(f64, Vec<WebSearchHit>)>,
    signals: Option<&SearchSignals>,
    limit: usize,
) -> Vec<WebSearchHit> {
    struct MergedSlot {
        hit: WebSearchHit,
        canon_url: String,
        norm_title: String,
        score: f64,
        quality: f64,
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
            let quality = signals.map_or(1.0, |signals| signals.rank_factor(&hit));
            let rrf_vote = weight * quality / (RRF_K + (rank as f64) + 1.0);
            let canon_url = canonicalize_url(&hit.url);
            if canon_url.is_empty() {
                continue;
            }
            let social = Url::parse(&hit.url).ok().is_some_and(|url| {
                social_content_key(&url).is_some() || sources::is_reddit_thread(&url)
            });
            let norm_title = if social {
                String::new()
            } else {
                normalize_title_key(&hit.title)
            };

            let matched_idx = slots
                .iter()
                .position(|existing| existing.canon_url == canon_url)
                .or_else(|| {
                    slots.iter().position(|existing| {
                        !norm_title.is_empty()
                            && numeric_parts(&existing.hit.title).eq(numeric_parts(&hit.title))
                            && title_similarity(&existing.norm_title, &norm_title) >= 0.92
                    })
                });

            if let Some(idx) = matched_idx {
                let slot = &mut slots[idx];
                if voted.insert(idx) {
                    slot.score += rrf_vote;
                }
                if slot.canon_url == canon_url {
                    if hit.snippet.chars().count() > slot.hit.snippet.chars().count() {
                        slot.hit.snippet = hit.snippet;
                    }
                    if slot.hit.pub_date.is_none() {
                        slot.hit.pub_date = hit.pub_date;
                    }
                } else if quality > slot.quality {
                    // Keep the best document intact when different publishers use the same title.
                    slot.hit = hit;
                    slot.canon_url = canon_url;
                    slot.norm_title = norm_title;
                    slot.quality = quality;
                }
            } else {
                voted.insert(slots.len());
                slots.push(MergedSlot {
                    hit,
                    canon_url,
                    norm_title,
                    score: rrf_vote,
                    quality,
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

    if signals.is_none() || slots.len() <= limit || limit < 3 {
        return slots.into_iter().take(limit).map(|slot| slot.hit).collect();
    }
    // Preserve cross-publisher evidence when an engine fills several top slots
    // with posts from the same site. Keep the surplus for a single-source result.
    let mut publishers = std::collections::HashMap::<String, usize>::new();
    let (mut chosen, mut overflow) = (Vec::new(), Vec::new());
    for slot in slots {
        let key = publisher_key(&slot.hit).unwrap_or_else(|| slot.hit.source.to_owned());
        let count = publishers.entry(key).or_default();
        if *count < 2 && chosen.len() < limit {
            *count += 1;
            chosen.push(slot.hit);
        } else {
            overflow.push(slot.hit);
        }
    }
    chosen.extend(overflow.into_iter().take(limit - chosen.len()));
    chosen
}

pub(super) struct SearchSignals {
    exact: Option<String>,
    question_subject: Option<String>,
    anchors: Vec<String>,
    fresh: bool,
    today_only: bool,
    topical: bool,
    meme: bool,
    today: Date,
}

impl SearchSignals {
    pub(super) fn new(query: &SearchQuery, today: Date) -> Self {
        let generic_headlines = sources::chinese_headline_feed(query);
        let core = if super::topical_query(&query.keywords) {
            news_terms(&query.keywords)
        } else {
            query.keywords.clone()
        };
        Self {
            exact: query
                .release
                .as_ref()
                .map(|release| release.entity.clone())
                .or_else(|| {
                    (!generic_headlines)
                        .then(|| exact_subject(query))
                        .flatten()
                        .map(|value| value.into_owned())
                }),
            question_subject: question_parts(&query.keywords).map(|(head, _)| head.to_owned()),
            anchors: if generic_headlines {
                Vec::new()
            } else {
                extract_subject_tokens(&core)
            },
            fresh: has_freshness_cue(&query.keywords) || super::topical_query(&query.keywords),
            today_only: ["今天", "今日", "today"]
                .iter()
                .any(|cue| contains_subject(&query.keywords, cue)),
            topical: super::topical_query(&query.keywords),
            meme: super::has_meme_cue(&query.keywords),
            today,
        }
    }

    fn title_relevance(&self, title: &str) -> f64 {
        if let Some(exact) = &self.exact {
            return f64::from(u8::from(contains_subject(title, exact)));
        }
        if self.anchors.is_empty() {
            return 0.65;
        }
        let (matched, total) = self
            .anchors
            .iter()
            .fold((0, 0), |(matched, total), anchor| {
                let weight = if anchor.is_ascii() && anchor.len() >= 4 {
                    3
                } else {
                    1
                };
                (
                    matched + weight * usize::from(contains_subject(title, anchor)),
                    total + weight,
                )
            });
        matched as f64 / total as f64
    }

    fn age(&self, hit: &WebSearchHit) -> Option<i64> {
        let date = parse_date_fmt("%Y-%m-%d", hit.pub_date.as_deref()?)?;
        let age = date.duration_until(self.today).as_hours() / 24;
        (age >= -1).then_some(age.max(0))
    }

    pub(super) fn recent(&self, hit: &WebSearchHit) -> bool {
        self.age(hit).is_some_and(|age| age <= 30)
            || matches!(hit.source, "github_releases" | "pypi" | "npm" | "crates_io")
    }

    fn rank_factor(&self, hit: &WebSearchHit) -> f64 {
        let age = self.age(hit);
        let freshness = match (age, self.fresh) {
            (Some(0), _) if self.today_only => 2.12,
            (Some(0..=7), true) => 1.65,
            (Some(8..=30), true) => 1.4,
            (Some(31..=180), true) => 0.82,
            (Some(_), true) => 0.40,
            (None, true) => 0.78,
            (Some(0..=7), false) => 1.13,
            (Some(8..=30), false) => 1.06,
            _ => 1.0,
        };
        let origin = if self.meme && has_origin_detail(hit) {
            1.6
        } else {
            1.0
        };
        let information = self.information(hit);
        let detail =
            if self.anchors.len() >= 2 && !self.topical && self.exact.is_none() && information < 20
            {
                0.55
            } else if self.question_subject.as_ref().is_some_and(|subject| {
                hit.title.strip_prefix(subject).is_some_and(|tail| {
                    tail.is_empty() || tail.starts_with(|ch: char| !ch.is_alphanumeric())
                })
            }) {
                2.0
            } else {
                1.0
            };
        site_quality(hit)
            * detail
            * freshness
            * (0.62 + 0.92 * self.title_relevance(&hit.title))
            * (1.0 + information.min(160) as f64 / 650.0)
            * origin
    }

    fn information(&self, hit: &WebSearchHit) -> usize {
        let density = information_chars(hit);
        if density != 0
            || !self.topical
            || registered_feed_publisher(hit).is_none()
            || !matches!(hit.source, "google_news" | "google_news_rss_zh")
            || !hit.title.contains(['：', ':', '，', ',', '、'])
        {
            return density;
        }
        // Some feed entries repeat a detailed event headline as the excerpt.
        // Admit only fact-bearing headlines with a publisher and a verified date.
        self.age(hit).map_or(0, |_| {
            headline_content(&hit.title)
                .chars()
                .filter(|ch| ch.is_alphanumeric())
                .count()
                * 2
        })
    }

    pub(super) fn quality_gate(&self, hits: &[WebSearchHit]) -> bool {
        let mut independent = HashSet::new();
        let mut has_origin = false;
        for hit in hits {
            let information = self.information(hit);
            if matches!(
                hit.source,
                "official_news"
                    | "official_release"
                    | "github_releases"
                    | "pypi"
                    | "npm"
                    | "crates_io"
                    | "frankfurter"
                    | "tencent_quote"
            ) && !hit.snippet.trim().is_empty()
            {
                return true;
            }
            if information < 48
                || self.title_relevance(&hit.title) < 0.5
                || site_quality(hit) < 0.7
                || self.fresh && self.age(hit).is_none_or(|age| age > 30)
                || self.today_only && self.age(hit) != Some(0)
            {
                continue;
            }
            if let Some(domain) = publisher_key(hit) {
                independent.insert(domain);
                has_origin |= has_origin_detail(hit);
            }
        }
        independent.len() >= 2 && (!self.meme || has_origin)
    }
}

fn has_origin_detail(hit: &WebSearchHit) -> bool {
    [
        "最早",
        "源于",
        "源自",
        "出自",
        "起源于",
        "来自",
        "originated",
        "first appeared",
        "comes from",
    ]
    .iter()
    .any(|cue| contains_subject(&hit.snippet, cue))
}

pub(super) fn information_chars(hit: &WebSearchHit) -> usize {
    let body = hit.snippet.trim();
    if body.is_empty() || contains_subject(&hit.title, body) {
        return 0;
    }
    let distinct: HashSet<_> = body.chars().filter(|ch| ch.is_alphanumeric()).collect();
    if distinct.len() < 12 {
        return 0;
    }
    body.chars().filter(|ch| ch.is_alphanumeric()).count()
}

fn publisher_key(hit: &WebSearchHit) -> Option<String> {
    let url = Url::parse(&hit.url).ok()?;
    let host = url.host_str()?.trim_end_matches('.');
    if is_domain(host, "news.google.com") {
        return registered_feed_publisher(hit).map(|name| format!("feed:{name}"));
    }
    if baidu_redirect_url(&url) {
        // An opaque redirect alone does not identify the originating publisher.
        return None;
    }
    let mut labels = host.rsplit('.');
    let suffix = labels.next()?;
    let label = labels.next()?;
    let country_namespace =
        suffix.len() == 2 && matches!(label, "com" | "net" | "org" | "co" | "gov" | "ac" | "edu");
    let publisher = if country_namespace {
        labels.next()?
    } else {
        label
    };
    Some(publisher.to_owned())
}

fn registered_feed_publisher(hit: &WebSearchHit) -> Option<&str> {
    if !matches!(hit.source, "google_news" | "google_news_rss_zh") {
        return None;
    }
    let (_, publisher) = hit.title.rsplit_once(" - ")?;
    (2..=48)
        .contains(&publisher.chars().count())
        .then_some(publisher)
}

fn headline_content(title: &str) -> &str {
    title
        .rsplit_once(" - ")
        .map_or(title, |(headline, _)| headline)
}

fn site_quality(hit: &WebSearchHit) -> f64 {
    let Ok(url) = Url::parse(&hit.url) else {
        return 0.0;
    };
    let Some(host) = url.host_str() else {
        return 0.0;
    };
    let is_one_of = |domains: &[&str]| domains.iter().any(|domain| is_domain(host, domain));
    if host == "news.qq.com" {
        return 1.30;
    }
    if is_one_of(&[
        "csdn.net",
        "jb51.net",
        "51cto.com",
        "php.cn",
        "dovov.com",
        "voidcc.com",
        "wenku.baidu.com",
        "zhidao.baidu.com",
        "baijiahao.baidu.com",
        "sohu.com",
        "163.com",
        "360doc.com",
    ]) {
        return 0.24;
    }
    let combined = format!("{} {}", hit.title, hit.snippet).to_ascii_lowercase();
    let marketing = [
        "立即咨询",
        "好评率",
        "已服务",
        "推荐权威专家",
        "点击查看",
        "一文看懂",
        "小编为大家",
        "全网最全",
        "点击下载",
        "免费领取",
        "本文未经授权",
        "转载自网络",
        "免责声明",
        "click here",
        "affiliate links",
        "sponsored by",
    ]
    .into_iter()
    .filter(|phrase| combined.contains(phrase))
    .count();
    if marketing >= 2 || (marketing > 0 && hit.pub_date.is_none()) {
        return 0.35;
    }
    if is_one_of(&[
        "github.com",
        "github.io",
        "wikipedia.org",
        "moegirl.org.cn",
        "moegirl.org",
        "wikimedia.org",
        "wiki.gg",
        "fandom.com",
        "arxiv.org",
        "doi.org",
        "acm.org",
        "ieee.org",
        "nature.com",
        "science.org",
        "reuters.com",
        "apnews.com",
        "bbc.com",
        "xinhuanet.com",
        "news.cn",
        "people.com.cn",
        "cctv.com",
        "chinanews.com.cn",
        "chinanews.com",
        "ce.cn",
        "gmw.cn",
        "thepaper.cn",
        "developer.mozilla.org",
        "docs.rs",
        "rust-lang.org",
        "python.org",
        "kubernetes.io",
    ]) || host.ends_with(".gov")
        || host.ends_with(".edu")
        || host.ends_with(".gov.cn")
    {
        return 1.52;
    }
    if host.starts_with("docs.") || host.starts_with("developer.") {
        return 1.16;
    }
    if social_content_key(&url).is_some()
        || sources::is_reddit_thread(&url)
        || is_domain(host, "v2ex.com") && url.path().starts_with("/t/")
        || is_domain(host, "zhihu.com")
            && matches!(url.path().split('/').nth(1), Some("question" | "p"))
    {
        return 1.24;
    }
    if baidu_redirect_url(&url) {
        return 0.60;
    }
    if matches!(
        registered_feed_publisher(hit),
        Some(
            "新华社"
                | "新华网"
                | "人民网"
                | "央视网"
                | "央视新闻"
                | "中国新闻网"
                | "中央社"
                | "BBC"
                | "Reuters"
                | "Associated Press"
        )
    ) {
        return 1.30;
    }
    1.0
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

pub(super) fn can_enrich_article(url: &Url) -> bool {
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
}

pub(super) fn public_result_url(raw: &str) -> Option<Url> {
    let url = Url::parse(raw.trim()).ok()?;
    let host = url.host_str()?;
    if !matches!(url.scheme(), "https" | "http")
        || url.host().and_then(loopback_or_public) != Some(false)
        || !url.username().is_empty()
        || url.password().is_some()
        || [
            "doubleclick.net",
            "googleadservices.com",
            "adservice.google.com",
            "googlesyndication.com",
            "eclick.baidu.com",
            "e.baidu.com",
            "pos.baidu.com",
            "baiduad.com",
            "cpro.baidu.com",
            "wappass.baidu.com",
            "login.microsoftonline.com",
            "accounts.google.com",
            "passport.baidu.com",
            "guanggao.baidu.com",
            "linkhaitao.com",
            "zh-jxy.com",
            "ingdie.com",
            "itranslater.com",
            "thinbug.com",
            "coder-solution.art",
            "saoniuhuo.com",
            "it1352.com",
        ]
        .iter()
        .any(|domain| is_domain(host, domain))
        || url.path_segments().is_some_and(|mut paths| {
            paths.any(|part| {
                matches!(
                    part.to_ascii_lowercase().as_str(),
                    "baidu.php"
                        | "aclick"
                        | "adclick"
                        | "login"
                        | "log-in"
                        | "signin"
                        | "sign-in"
                        | "captcha"
                )
            })
        })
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
        || ((is_domain(host, "so.com") || is_domain(host, "360kan.com"))
            && matches!(path, "/s" | "/ns"))
        || (is_domain(host, "baidu.com") && host != "baijiahao.baidu.com" && path == "/s")
        || (is_domain(host, "zhihu.com") && matches!(first, "topic" | "people"))
        || matches!(
            title,
            "首页" | "主页" | "Home" | "Homepage" | "百度一下，你就知道"
        )
        || [
            "请登录后查看",
            "登录后查看完整",
            "访问验证",
            "Verify you are human",
            "Access denied",
        ]
        .into_iter()
        .any(|gate| title.starts_with(gate))
}

pub(super) fn social_content_key(url: &Url) -> Option<(SocialPlatform, &str)> {
    let host = url.host_str()?;
    let parts = url.path_segments()?;
    let (platform, markers): (_, &[_]) = if is_domain(host, "bilibili.com") {
        (SocialPlatform::Bilibili, &["video", "read"])
    } else if is_domain(host, "x.com") || is_domain(host, "twitter.com") {
        (SocialPlatform::X, &["status", "article"])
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
    if sources::is_reddit_thread(&url) {
        let id = url
            .path()
            .split('/')
            .nth(4)
            .expect("validated Reddit thread");
        return format!("reddit.com/comments/{id}");
    }
    let host = url.host_str().unwrap_or_default();
    let host = host.strip_prefix("www.").unwrap_or(host);
    let mut parameters: Vec<_> = url
        .query_pairs()
        .filter(|(key, _)| {
            let key = key.to_ascii_lowercase();
            !key.starts_with("utm_")
                && !matches!(
                    key.as_str(),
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
    let title = [" | ", " - ", "｜", " - "]
        .into_iter()
        .find_map(|separator| {
            let (main, tail) = title.rsplit_once(separator)?;
            (main.chars().count() >= 12
                && tail.chars().count() <= 30
                && !tail.chars().any(|ch| ch.is_ascii_digit()))
            .then_some(main)
        })
        .unwrap_or(title);
    search_spelling(title)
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
