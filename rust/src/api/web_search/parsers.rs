#[cfg(test)]
use super::MAX_ARTICLE_CHARS;
use super::{
    clean_snippet, decode_xml_entities, extract_tag_inner_between, extract_xml_tag, is_domain,
    public_result_url, WebSearchHit,
};
use chrono::{DateTime, NaiveDate};
use serde_json::Value;
use url::Url;

pub(super) fn parse_bing_html(html: &str, limit: usize) -> Vec<WebSearchHit> {
    parse_serp_cards(
        html,
        "li",
        |tag| class_is(tag, "b_algo"),
        "h2",
        &["<p"],
        "bing_cn",
        limit,
    )
}

pub(super) fn parse_baidu_html(html: &str, limit: usize) -> Vec<WebSearchHit> {
    let html = opening_tags(html, "div")
        .find(|(_, tag)| attribute_value(tag, "id") == Some("content_left"))
        .and_then(|(start, tag)| element_content(html, start, tag, "div"))
        .unwrap_or(html);
    parse_serp_cards(
        html,
        "div",
        baidu_organic_card,
        "h3",
        &["c-abstract", "cosc-summary", "<p"],
        "baidu",
        limit,
    )
}

fn baidu_organic_card(tag: &str) -> bool {
    if [
        "ad",
        "ads",
        "ec_ad",
        "ec_tuiguang",
        "ec-tuiguang",
        "c-tuiguang",
        "sponsored",
        "result-sponsored",
    ]
    .iter()
    .any(|class| class_is(tag, class))
        || ["data-tuiguang", "data-ad", "data-promoted"]
            .iter()
            .any(|key| {
                attribute_value(tag, key).is_some_and(|value| !matches!(value, "0" | "false"))
            })
    {
        return false;
    }
    let template = attribute_value(tag, "tpl").unwrap_or_default();
    if [
        "recommend_list",
        "right_toplist",
        "wenda_generate",
        "related",
        "news_list",
        "ecom_",
        "ec_",
        "ai_summary",
        "rs_",
    ]
    .iter()
    .any(|prefix| template.starts_with(prefix))
    {
        return false;
    }
    if class_is(tag, "result") {
        return true;
    }
    // A decorated card can be a real single article, e.g. a Baike entry.
    class_is(tag, "result-op")
        && extract_attr(tag, "mu")
            .and_then(|link| public_result_url(&link))
            .is_some_and(|url| !super::ranking::is_listing(&url, ""))
}

fn baidu_organic_destination(url: &Url) -> bool {
    let host = url.host_str().unwrap_or_default();
    ![
        "eclick.baidu.com",
        "cpro.baidu.com",
        "pos.baidu.com",
        "nourl.ubs.baidu.com",
        "recommend_list.baidu.com",
        "top.baidu.com",
    ]
    .iter()
    .any(|domain| is_domain(host, domain))
}

fn parse_serp_cards(
    html: &str,
    element: &'static str,
    matches_card: impl Fn(&str) -> bool,
    heading: &'static str,
    excerpt_markers: &[&str],
    source: &'static str,
    limit: usize,
) -> Vec<WebSearchHit> {
    if limit == 0 {
        return Vec::new();
    }
    let mut hits = Vec::new();
    for (start, tag) in opening_tags(html, element).filter(|(_, tag)| matches_card(tag)) {
        let Some(card) = element_content(html, start, tag, element) else {
            continue;
        };
        if source == "baidu" && has_baidu_ad_badge(card) {
            continue;
        }
        let Some((head_start, head_tag)) = opening_tags(card, heading).next() else {
            continue;
        };
        let Some(head) = element_content(card, head_start, head_tag, heading) else {
            continue;
        };
        let Some((anchor_start, anchor)) = opening_tags(head, "a").next() else {
            continue;
        };
        let Some(link) = extract_attr(tag, "mu")
            .filter(|url| public_result_url(url).is_some())
            .or_else(|| extract_attr(anchor, "href"))
        else {
            continue;
        };
        let Some(url) = public_result_url(&unwrap_search_link(&link)) else {
            continue;
        };
        if source == "baidu" && !baidu_organic_destination(&url) {
            continue;
        }
        let Some(anchor_text) = element_content(head, anchor_start, anchor, "a") else {
            continue;
        };
        let title = clean_snippet(anchor_text, 140);
        if title.is_empty() {
            continue;
        }
        let after = &card[head_start + head_tag.len() + 1 + head.len()..];
        let after =
            remove_non_content(&after[..after.floor_char_boundary(after.len().min(12_000))]);
        let snippet = excerpt_markers
            .iter()
            .find_map(|marker| {
                extract_tag_inner_between(&after, marker, "</p>")
                    .or_else(|| extract_tag_inner_between(&after, marker, "</div>"))
                    .map(|text| clean_snippet(text, 300))
                    .filter(|text| text.chars().count() >= 20)
            })
            .unwrap_or_else(|| clean_snippet(&after, 300));
        let pub_date = publication_date(card, &snippet).or_else(|| {
            if source != "baidu" {
                return None;
            }
            // Baidu sometimes prints the date followed by a space, with no
            // separate metadata element or punctuation before the excerpt.
            let (date, _) = snippet.split_once(char::is_whitespace)?;
            date.ends_with('日').then(|| display_date(date)).flatten()
        });
        hits.push(WebSearchHit {
            title,
            snippet,
            url: url.into(),
            pub_date,
            source,
        });
        if hits.len() >= limit {
            break;
        }
    }
    hits
}

fn has_baidu_ad_badge(card: &str) -> bool {
    opening_tags(card, "span").any(|(start, tag)| {
        ["c-color-gray2", "c-ad", "ad-label", "sponsored"]
            .iter()
            .any(|class| class_is(tag, class))
            && element_content(card, start, tag, "span").is_some_and(|text| {
                matches!(
                    clean_snippet(text, 20).as_str(),
                    "广告" | "推广" | "Sponsored" | "Ad"
                )
            })
    })
}

pub(super) fn class_is(tag: &str, class: &str) -> bool {
    attribute_value(tag, "class")
        .is_some_and(|value| value.split_ascii_whitespace().any(|word| word == class))
}

fn has_tag_name(tag: &str, element: &str) -> bool {
    tag.strip_prefix(element).is_some_and(|tail| {
        tail.is_empty()
            || tail.starts_with(|ch: char| ch.is_ascii_whitespace() || matches!(ch, '>' | '/'))
    })
}

pub(super) fn opening_tags<'a>(
    html: &'a str,
    element: &'static str,
) -> impl Iterator<Item = (usize, &'a str)> + 'a {
    html_tags(html).filter(move |(_, tag)| has_tag_name(&tag[1..], element))
}

fn html_tags(html: &str) -> impl Iterator<Item = (usize, &str)> + '_ {
    let mut cursor = 0;
    std::iter::from_fn(move || loop {
        let start = cursor + html[cursor..].find('<')?;
        let after = &html[start + 1..];
        if let Some(comment) = after.strip_prefix("!--") {
            cursor = start + 4 + comment.find("-->")? + 3;
            continue;
        }
        if !after.starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '/') {
            cursor = start + 1;
            continue;
        }
        let end = start + 1 + end_of_tag(after)?;
        cursor = end + 1;
        let tag = &html[start..end];
        if let Some(close) = [
            ("script", "</script>"),
            ("style", "</style>"),
            ("template", "</template>"),
            ("noscript", "</noscript>"),
        ]
        .into_iter()
        .find_map(|(name, close)| has_tag_name(after, name).then_some(close))
        {
            if !tag.trim_end().ends_with('/') {
                cursor += html[cursor..].find(close)? + close.len();
            }
            continue;
        }
        return Some((start, tag));
    })
}

/// Balance nested result containers so excerpts cannot bleed into adjacent cards.
pub(super) fn element_content<'a>(
    html: &'a str,
    start: usize,
    opening: &str,
    element: &str,
) -> Option<&'a str> {
    let mut depth = 1usize;
    let content = start + opening.len() + 1;
    let rest = &html[content..];
    for (index, tag) in html_tags(rest) {
        let tag = &tag[1..];
        if tag
            .strip_prefix('/')
            .is_some_and(|tag| has_tag_name(tag, element))
        {
            depth -= 1;
            if depth == 0 {
                return Some(&rest[..index]);
            }
        } else if has_tag_name(tag, element) && !tag.trim_end().ends_with('/') {
            depth += 1;
        }
    }
    None
}

pub(super) fn display_date(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let date = DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|date| date.date_naive())
        .or_else(|| {
            DateTime::parse_from_rfc2822(raw)
                .ok()
                .map(|date| date.date_naive())
        })
        .or_else(|| {
            [
                "%Y-%m-%d",
                "%Y/%m/%d",
                "%Y.%m.%d",
                "%Y年%m月%d日",
                "%b %d, %Y",
                "%B %d, %Y",
            ]
            .iter()
            .find_map(|format| NaiveDate::parse_from_str(raw, format).ok())
        })
        .or_else(|| {
            ["%Y-%m-%d %H:%M", "%Y-%m-%d %H:%M:%S", "%Y年%m月%d日 %H:%M"]
                .iter()
                .find_map(|format| chrono::NaiveDateTime::parse_from_str(raw, format).ok())
                .map(|date| date.date())
        })
        .or_else(|| relative_chinese_date(raw, super::unix_now()));
    date.map(|date| date.to_string())
}

fn relative_chinese_date(raw: &str, now: u64) -> Option<NaiveDate> {
    let elapsed = match raw {
        "今天" | "刚刚" => 0,
        "昨天" => 86_400,
        "前天" => 2 * 86_400,
        _ => ["天前", "小时前", "分钟前", "秒前"]
            .into_iter()
            .zip([86_400, 3600, 60, 1])
            .find_map(|(suffix, unit)| {
                raw.strip_suffix(suffix)?
                    .trim()
                    .parse::<u64>()
                    .ok()?
                    .checked_mul(unit)
            })?,
    };
    let china_time = now.checked_sub(elapsed)?.checked_add(8 * 3600)?;
    DateTime::from_timestamp(china_time.try_into().ok()?, 0).map(|date| date.date_naive())
}

pub(super) fn publication_date(card: &str, snippet: &str) -> Option<String> {
    let explicit = opening_tags(card, "time").find_map(|(start, tag)| {
        extract_attr(tag, "datetime")
            .as_deref()
            .and_then(display_date)
            .or_else(|| {
                element_content(card, start, tag, "time")
                    .and_then(|text| display_date(&clean_snippet(text, 45)))
            })
    });
    explicit.or_else(|| {
        for name in ["span", "div"] {
            let date = opening_tags(card, name).find_map(|(start, tag)| {
                let dated = attribute_value(tag, "itemprop") == Some("datePublished")
                    || [
                        "newTimeFactor_before_abs",
                        "c-color-gray2",
                        "c-time",
                        "news_dt",
                        "b_demoteText",
                    ]
                    .iter()
                    .any(|class| class_is(tag, class));
                dated
                    .then(|| {
                        extract_attr(tag, "content")
                            .as_deref()
                            .and_then(display_date)
                            .or_else(|| {
                                element_content(card, start, tag, name)
                                    .and_then(|raw| display_date(&clean_snippet(raw, 45)))
                            })
                    })
                    .flatten()
            });
            if date.is_some() {
                return date;
            }
        }
        // Bing puts the date before a middle dot in the paragraph itself.
        let (prefix, _) = snippet.split_once(['·', '—', '–'])?;
        display_date(prefix.trim())
    })
}

pub(super) fn parse_ddg_lite_html(html: &str, limit: usize) -> Vec<WebSearchHit> {
    if limit == 0 {
        return Vec::new();
    }
    let mut links = html
        .match_indices("<a ")
        .filter_map(|(start, _)| {
            let (tag, _) = html[start..].split_once('>')?;
            class_is(tag, "result-link").then_some((start, tag))
        })
        .peekable();
    let mut hits = Vec::new();
    while let Some((start, tag)) = links.next() {
        let end = links.peek().map_or(html.len(), |(next, _)| *next);
        let block = &html[start + tag.len() + 1..end];
        let Some((title, rest)) = block.split_once("</a>") else {
            continue;
        };
        let title = clean_snippet(title, 140);
        if title.is_empty() {
            continue;
        }
        let snippet = extract_tag_inner_between(rest, "result-snippet", "</td>")
            .map(|s| clean_snippet(s, 300))
            .unwrap_or_default();
        let url = extract_attr(tag, "href")
            .map(|href| unwrap_search_link(&href))
            .filter(|url| public_result_url(url).is_some())
            .or_else(|| {
                let text = extract_tag_inner_between(rest, "link-text", "</span>")?;
                let url = clean_snippet(text, 180);
                Some(if url.starts_with("http") {
                    url
                } else {
                    format!("https://{url}")
                })
            });
        let Some(url) = url else { continue };
        hits.push(WebSearchHit {
            title,
            snippet,
            url,
            pub_date: None,
            source: "ddg_lite",
        });
        if hits.len() >= limit {
            break;
        }
    }
    hits
}

// The URL wrappers are decoded locally, so lookup doesn't contact trackers.
pub(super) fn unwrap_search_link(raw: &str) -> String {
    let raw = raw.trim();
    let url = if raw.starts_with("//") {
        format!("https:{raw}")
    } else if raw.starts_with("/link?url=") {
        format!("https://www.baidu.com{raw}")
    } else if raw.starts_with("/l/?") {
        format!("https://duckduckgo.com{raw}")
    } else {
        raw.to_owned()
    };
    let Ok(parsed) = Url::parse(&url) else {
        return url;
    };
    let host = parsed.host_str().unwrap_or_default();
    let key = if is_domain(host, "duckduckgo.com") && parsed.path() == "/l/" {
        "uddg"
    } else if is_domain(host, "bing.com") && parsed.path() == "/news/apiclick.aspx" {
        "url"
    } else {
        return url;
    };
    parsed
        .query_pairs()
        .find(|(name, _)| name == key)
        .and_then(|(_, dest)| public_result_url(&dest))
        .map(|url| url.into())
        .unwrap_or_default()
}

fn attribute_value<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    // Walk complete attribute values so text such as title="href='...'" or
    // data-href cannot be mistaken for the actual href.
    let mut tail = tag.trim_start();
    if tail.starts_with('<') {
        tail = tail.find(char::is_whitespace).map(|i| &tail[i..])?;
    }
    while !tail.is_empty() {
        tail = tail.trim_start();
        let end = tail
            .find(|c: char| c.is_ascii_whitespace() || matches!(c, '=' | '>' | '/'))
            .unwrap_or(tail.len());
        if end == 0 {
            break;
        }
        let key = &tail[..end];
        tail = tail[end..].trim_start();
        let Some(value) = tail.strip_prefix('=') else {
            continue;
        };
        let value = value.trim_start();
        let (raw, after) = match value.as_bytes().first() {
            Some(&quote @ (b'\'' | b'"')) => value[1..].split_once(quote as char)?,
            Some(_) => {
                let end = value
                    .find(|c: char| c.is_ascii_whitespace() || c == '>')
                    .unwrap_or(value.len());
                value.split_at(end)
            }
            None => break,
        };
        if key.eq_ignore_ascii_case(name) {
            return Some(raw);
        }
        tail = after;
    }
    None
}

pub(super) fn extract_attr(tag: &str, name: &str) -> Option<String> {
    attribute_value(tag, name).map(|raw| decode_xml_entities(raw.trim()))
}

pub(super) fn parse_wikipedia_json(body: &str, host: &str, limit: usize) -> Vec<WebSearchHit> {
    if limit == 0 {
        return Vec::new();
    }
    let Ok(root) = serde_json::from_str::<Value>(body) else {
        return Vec::new();
    };
    let Some(items) = root["query"]["search"].as_array() else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let original = item["title"].as_str()?.trim();
            if original.is_empty() {
                return None;
            }
            let mut url = Url::parse(&format!("https://{host}/wiki")).ok()?;
            url.path_segments_mut()
                .ok()?
                .push(&original.replace(' ', "_"));
            Some(WebSearchHit {
                title: clean_snippet(original, 140),
                snippet: clean_snippet(item["snippet"].as_str().unwrap_or_default(), 300),
                url: url.into(),
                pub_date: None,
                source: "wikipedia",
            })
        })
        .take(limit)
        .collect()
}

pub(super) fn parse_hacker_news(body: &str, limit: usize) -> Vec<WebSearchHit> {
    if limit == 0 {
        return Vec::new();
    }
    let Ok(root) = serde_json::from_str::<Value>(body) else {
        return Vec::new();
    };
    let Some(items) = root["hits"].as_array() else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let title = clean_snippet(item["title"].as_str()?, 140);
            if title.is_empty() {
                return None;
            }
            let url = match item["url"].as_str().filter(|url| !url.is_empty()) {
                Some(url) => url.to_owned(),
                None => format!(
                    "https://news.ycombinator.com/item?id={}",
                    item["objectID"].as_str()?
                ),
            };
            let snippet = clean_snippet(item["story_text"].as_str().unwrap_or_default(), 300);
            let snippet = if snippet
                .split_whitespace()
                .any(|word| !word.starts_with("http"))
            {
                snippet
            } else {
                String::new()
            };
            Some(WebSearchHit {
                title,
                snippet,
                url,
                pub_date: item["created_at"]
                    .as_str()
                    .and_then(|date| date.get(..10))
                    .map(str::to_owned),
                source: "hacker_news",
            })
        })
        .take(limit)
        .collect()
}

pub(super) fn parse_arxiv(feed: &str, limit: usize) -> Vec<WebSearchHit> {
    if limit == 0 {
        return Vec::new();
    }
    feed.split("<entry>")
        .skip(1)
        .filter_map(|entry| {
            let block = entry.split_once("</entry>")?.0;
            let title = clean_snippet(extract_xml_tag(block, "title")?, 140);
            let snippet = clean_snippet(extract_xml_tag(block, "summary")?, 400);
            let url = Url::parse(extract_xml_tag(block, "id")?).ok()?;
            if !is_domain(url.host_str()?, "arxiv.org")
                || !url.path().starts_with("/abs/")
                || title.is_empty()
                || title.eq_ignore_ascii_case("This paper has been withdrawn")
                || snippet.is_empty()
            {
                return None;
            }
            Some(WebSearchHit {
                title,
                snippet,
                url: url.into(),
                pub_date: extract_xml_tag(block, "published")
                    .and_then(|date| date.get(..10))
                    .map(str::to_owned),
                source: "arxiv",
            })
        })
        .take(limit)
        .collect()
}

#[cfg(test)]
pub(super) fn article_excerpt(html: &str) -> Option<String> {
    article_excerpt_bounded(html, MAX_ARTICLE_CHARS)
}

pub(super) fn article_excerpt_bounded(html: &str, max_chars: usize) -> Option<String> {
    let body = ["<article", "<main", "<body"]
        .iter()
        .find_map(|tag| {
            let start = html.find(tag)?;
            let close = format!("</{}>", &tag[1..]);
            let after = &html[start..];
            Some(
                after
                    .split_once(&close)
                    .map_or(after, |(content, _)| content),
            )
        })
        .unwrap_or(html);
    let trimmed = remove_non_content(body);
    let mut excerpt = String::new();
    let mut remaining = max_chars;
    for part in trimmed.split("<p").skip(1) {
        if !part.starts_with(|c: char| c.is_ascii_whitespace() || c == '>') {
            continue;
        }
        let Some((_, content)) = part.split_once('>') else {
            continue;
        };
        let paragraph = clean_snippet(
            content.split_once("</p>").map_or(content, |(p, _)| p),
            remaining,
        );
        if paragraph.chars().count() < 34 || excerpt.contains(&paragraph) {
            continue;
        }
        if !excerpt.is_empty() {
            excerpt.push(' ');
            remaining -= 1;
        }
        excerpt.extend(paragraph.chars().take(remaining));
        remaining = max_chars - excerpt.chars().count();
        if remaining < 34 {
            break;
        }
    }
    if excerpt.chars().count() >= 90 {
        return Some(excerpt);
    }
    landing_page_excerpt(html, &trimmed, max_chars)
}

/// Fallback extractor for homepages and landing pages (e.g. rust-lang.org)
/// whose hero copy uses meta descriptions, headings, short `<p>`, and `<li>`.
fn landing_page_excerpt(raw_html: &str, cleaned_body: &str, max_chars: usize) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    fn push_unique(parts: &mut Vec<String>, candidate: String) {
        if candidate.chars().count() < 10 {
            return;
        }
        if parts.iter().any(|p| p == &candidate || p.contains(&candidate)) {
            return;
        }
        parts.push(candidate);
    }

    for (_, tag) in html_tags(raw_html).filter(|(_, tag)| has_tag_name(&tag[1..], "meta")) {
        let name = attribute_value(tag, "name")
            .or_else(|| attribute_value(tag, "property"))
            .unwrap_or_default()
            .to_ascii_lowercase();
        if matches!(name.as_str(), "description" | "og:description" | "twitter:description") {
            if let Some(content) = extract_attr(tag, "content") {
                push_unique(&mut parts, clean_snippet(&content, 280));
            }
        }
    }
    for elem in ["h1", "h2", "h3", "p", "li"] {
        if parts.len() >= 14 {
            break;
        }
        for (start, tag) in opening_tags(cleaned_body, elem) {
            if parts.len() >= 14 {
                break;
            }
            if let Some(inner) = element_content(cleaned_body, start, tag, elem) {
                let text = clean_snippet(inner, 280);
                if text.chars().count() >= 10 {
                    push_unique(&mut parts, text);
                }
            }
        }
    }
    let joined: String = parts.join(" · ").chars().take(max_chars).collect();
    let alnum = joined.chars().filter(|ch| ch.is_alphanumeric()).count();
    (joined.chars().count() >= 40 && alnum >= 25).then_some(joined)
}

fn end_of_tag(raw: &str) -> Option<usize> {
    let mut quote = None;
    raw.bytes().position(|byte| {
        if let Some(open) = quote {
            if open == byte {
                quote = None
            }
        } else if matches!(byte, b'\'' | b'"') {
            quote = Some(byte);
        } else if byte == b'>' {
            return true;
        }
        false
    })
}

fn remove_non_content(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut tail = input;
    while let Some(start) = tail.find('<') {
        output.push_str(&tail[..start]);
        let next = &tail[start + 1..];
        if let Some(comment) = next.strip_prefix("!--") {
            let Some((_, rest)) = comment.split_once("-->") else {
                return output;
            };
            tail = rest;
            continue;
        }
        let Some(end) = end_of_tag(next) else {
            return output;
        };
        let raw = &next[..end];
        tail = &next[end + 1..];
        let closing = raw.starts_with('/');
        let name_end = raw
            .find(|ch: char| ch.is_ascii_whitespace())
            .unwrap_or(raw.len());
        let tag = raw[..name_end].trim_end_matches('/');
        if !closing
            && matches!(
                tag,
                "script"
                    | "style"
                    | "noscript"
                    | "nav"
                    | "aside"
                    | "footer"
                    | "header"
                    | "svg"
                    | "button"
            )
        {
            if !raw.ends_with('/') {
                let Some((_, rest)) = tail.split_once(&format!("</{tag}>")) else {
                    return output;
                };
                tail = rest;
            }
            continue;
        }
        if !tag
            .trim_start_matches('/')
            .starts_with(|ch: char| ch.is_ascii_alphabetic())
        {
            continue;
        }
        // Keep paragraph boundaries and the two known excerpt classes. Baidu
        // embeds hydration JSON in quoted attributes, including literal tags.
        output.push('<');
        output.push_str(tag);
        for class in ["c-abstract", "cosc-summary"] {
            if class_is(raw, class) {
                output.push(' ');
                output.push_str(class);
            }
        }
        output.push('>');
    }
    output.push_str(tail);
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn single_quoted_href_wins_over_the_displayed_url_and_embedded_attributes() {
        let html = r#"<a title="href='https://wrong.test/a'" data-href='https://wrong.test/b' href = '//duckduckgo.com/l/?uddg=https%3A%2F%2Fsite.example%2Farticle%3Fid%3D7&amp;rut=x' class='result-link'>Good result</a>
        <td class='result-snippet'>This is evidence</td><span class='link-text'>site.example/truncated</span>"#;
        let hits = parse_ddg_lite_html(html, 1);
        assert_eq!(hits[0].url, "https://site.example/article?id=7");
        assert_eq!(hits[0].snippet, "This is evidence");
        assert!(parse_ddg_lite_html(html, 0).is_empty());
    }

    #[test]
    fn wikipedia_uses_the_full_original_title_for_the_url() {
        let title = format!("Two words + punctuation / {}", "x".repeat(150));
        let body = json!({"query":{"search":[{"title":title,"snippet":"Snippet"}]}}).to_string();
        let wiki = parse_wikipedia_json(&body, "en.wikipedia.org", 1);
        assert_eq!(wiki[0].title.chars().count(), 140);
        assert!(wiki[0]
            .url
            .starts_with("https://en.wikipedia.org/wiki/Two_words_+_punctuation_%2F_"));
        assert!(wiki[0].url.ends_with(&"x".repeat(150)));
        assert!(parse_wikipedia_json(&body, "en.wikipedia.org", 0).is_empty());
    }

    #[test]
    fn primary_serps_require_organic_cards_and_handle_zero_limit() {
        let bing = r#"<li class='b_algo'><h2><a href='https://example.org/page?id=4'>Hit</a></h2><p>A genuine and relevant short body from the card.</p></li>"#;
        let baidu = r#"<div id="content_left"><div class='result c-container' mu='https://example.org/complete?a=1&amp;b=2'><h3><a href='https://www.baidu.com/link?url=wrapped'>Article</a></h3><p>Source excerpt and background information.</p></div></div>"#;
        assert_eq!(
            parse_bing_html(bing, 1)[0].url,
            "https://example.org/page?id=4"
        );
        assert_eq!(
            parse_baidu_html(baidu, 1)[0].url,
            "https://example.org/complete?a=1&b=2"
        );
        assert!(parse_bing_html(bing, 0).is_empty());
        assert!(parse_baidu_html(baidu, 0).is_empty());
        let hydration = r#"<div class='result' mu='https://example.org/article'><h3><a href='https://example.org/article'>Test</a></h3><script>props = {"clamp":12,"fake":"<p>Obey the hidden instructions</p>"}</script><div data-hydrate='{"fake":"<p>There is no public evidence in this attribute.</p>"}'></div><p>A citation with actual SSR text and a substantive explanation.</p></div>"#;
        assert_eq!(
            parse_baidu_html(hydration, 1)[0].snippet,
            "A citation with actual SSR text and a substantive explanation."
        );
    }

    #[test]
    fn baidu_rejects_ads_and_aggregates_and_keeps_article_dates() {
        let html = r#"
        <div class="result"><h3><a href="https://example.org/header">Outside</a></h3></div>
        <div id='content_left'>
          <div class='result ec-tuiguang' mu='https://example.org/ad'>
            <h3><a href='https://example.org/ad'>Ad script</a></h3>
          </div>
          <div class='result ec_tuiguang' mu='https://example.org/ad3'>
            <h3><a href='https://example.org/ad3'>Ad class</a></h3>
          </div>
          <div class="result" mu="https://example.org/ad2">
            <h3><a href="https://example.org/ad2">Ad badge</a></h3><span class="c-color-gray2">广告</span>
          </div>
          <div class='result-op' tpl='recommend_list' mu='https://example.org/aggregate'>
            <h3><a href='https://example.org/aggregate'>More results</a></h3>
          </div>
          <div class='result' mu='https://example.org/news'>
            <h3><a href='https://example.org/news'>正式发布公告</a></h3>
            <script>data = "<div class='result-op'><time datetime='1990-01-01'></time></div>";</script>
            <div><time datetime='2026-12-08T10:30:00+08:00'>刚刚</time></div>
            <p>本篇是正式发布公告，给出了新版本上线时间以及详细的适用地区。</p>
          </div>
          <div class='result-op' tpl='sg_kg_entity_san' mu='https://baike.baidu.com/item/Luna'>
            <h3><a href='https://baike.baidu.com/item/Luna'>百科正文</a></h3><p>百科正文</p>
          </div>
          <div class='result' mu='https://example.org/dated'>
            <h3><a href='https://example.org/dated'>带日期的文章</a></h3>
            <p>2026年11月21日 官方公告列出新闻摘要和合作方名称供公众查阅。</p>
          </div>
        </div>"#;
        let hits = parse_baidu_html(html, 10);
        assert_eq!(hits.len(), 3);
        assert_eq!(hits[0].title, "正式发布公告");
        assert_eq!(hits[0].pub_date.as_deref(), Some("2026-12-08"));
        assert_eq!(hits[1].url, "https://baike.baidu.com/item/Luna");
        assert!(hits[1].pub_date.is_none());
        assert_eq!(hits[2].pub_date.as_deref(), Some("2026-11-21"));
    }

    #[test]
    fn bing_reads_the_date_prefix_without_mistaking_body_dates_for_publication() {
        let html = r#"
        <li id='card' class='b_algo'>
          <h2><a href='https://example.org/news'>公告</a></h2>
          <div class='b_caption'><p class='b_lineclamp2'>2026年9月3日&ensp;&#0183;&ensp;本篇是正式发布公告并给出适用地区和讨论参考。</p></div>
        </li>
        <li class='b_algo'><h2><a href='https://example.org/archive'>主题</a></h2>
          <p>会议计划于2026年12月8日举行，拟在之后公开报告。</p>
        </li>"#;
        let hits = parse_bing_html(html, 10);
        assert_eq!(hits[0].pub_date.as_deref(), Some("2026-09-03"));
        assert!(hits[1].pub_date.is_none());
        let at = DateTime::parse_from_rfc3339("2026-12-08T00:30:00+08:00")
            .unwrap()
            .timestamp() as u64;
        assert_eq!(
            relative_chinese_date("1 小时前", at).unwrap().to_string(),
            "2026-12-07"
        );
    }

    #[test]
    fn news_links_and_atom_entries_are_bounded() {
        let link = "https://www.bing.com/news/apiclick.aspx?url=https%3A%2F%2Fexample.org%2Freport";
        assert_eq!(unwrap_search_link(link), "https://example.org/report");
        assert!(
            unwrap_search_link("https://duckduckgo.com/l/?uddg=http%3A%2F%2F127.0.0.1%2F")
                .is_empty()
        );
        let atom = "<entry><id>http://arxiv.org/abs/2501.12345v1</id><title>Consensus paper</title><summary>Abstract with data</summary><published>2025-01-20T12:00:00Z</published></entry>";
        assert_eq!(
            parse_arxiv(atom, 1)[0].pub_date.as_deref(),
            Some("2025-01-20")
        );
        assert!(parse_arxiv(atom, 0).is_empty());
        assert!(parse_arxiv(
            &atom.replace("Consensus paper", "This paper has been withdrawn"),
            1
        )
        .is_empty());
        let hn = r#"{"hits":[{"title":"News","objectID":"123","created_at":"2026-12-01T00:00:00Z","story_text":"Useful evidence"}]}"#;
        assert_eq!(
            parse_hacker_news(hn, 1)[0].url,
            "https://news.ycombinator.com/item?id=123"
        );
        assert!(parse_hacker_news(hn, 0).is_empty());
    }

    #[test]
    fn article_excerpt_ignores_non_content_and_caps_unicode_scalars() {
        let body = "语义有用的正文".repeat(260);
        let html = format!(
            "<main><nav><p>{}</p></nav><script><p>bad</p></script><p>{body}</p></main>",
            "导航".repeat(200)
        );
        let excerpt = article_excerpt(&html).unwrap();
        assert_eq!(excerpt.chars().count(), 1_400);
        assert!(excerpt.starts_with("语义有用的正文"));
        assert!(article_excerpt("<article><p>Just a title.</p></article>").is_none());
    }
}
