use super::MAX_ARTICLE_CHARS;
use super::{
    clean_snippet, decode_xml_entities, extract_tag_inner_between, extract_xml_tag, is_domain,
    public_result_url, WebSearchHit,
};
use serde_json::Value;
use url::Url;

pub(super) fn parse_bing_html(html: &str, limit: usize) -> Vec<WebSearchHit> {
    parse_serp_cards(
        html,
        "<li class=",
        |tag| class_is(tag, "b_algo"),
        "h2",
        &["<p"],
        "bing_cn",
        limit,
    )
}

pub(super) fn parse_baidu_html(html: &str, limit: usize) -> Vec<WebSearchHit> {
    // Ignore script bundles, ads, and header widgets before the result column.
    let html = html
        .find("id=\"content_left\"")
        .map_or(html, |start| &html[start..]);
    parse_serp_cards(
        html,
        "<div class=",
        |tag| class_is(tag, "result") || class_is(tag, "result-op"),
        "h3",
        &["c-abstract", "cosc-summary", "<p"],
        "baidu",
        limit,
    )
}

fn parse_serp_cards(
    html: &str,
    marker: &str,
    matches_card: impl Fn(&str) -> bool,
    heading: &str,
    excerpt_markers: &[&str],
    source: &'static str,
    limit: usize,
) -> Vec<WebSearchHit> {
    if limit == 0 {
        return Vec::new();
    }
    let head_open = format!("<{heading}");
    let head_close = format!("</{heading}>");
    let mut cards = html
        .match_indices(marker)
        .filter_map(|(index, _)| {
            let rest = &html[index..];
            let tag = &rest[..rest.find('>')?];
            matches_card(tag).then_some((index, tag))
        })
        .peekable();
    let mut hits = Vec::new();
    while let Some((start, tag)) = cards.next() {
        let end = cards.peek().map_or(html.len(), |(next, _)| *next);
        let card = &html[start..end];
        let Some(head) = extract_tag_inner_between(card, &head_open, &head_close) else {
            continue;
        };
        let Some(anchor) = head.find("<a ").and_then(|i| head[i..].split_once('>')) else {
            continue;
        };
        let Some(link) = extract_attr(tag, "mu")
            .filter(|url| public_result_url(url).is_some())
            .or_else(|| extract_attr(anchor.0, "href"))
        else {
            continue;
        };
        let title = clean_snippet(anchor.1, 140);
        if title.is_empty() {
            continue;
        }
        let Some((_, after)) = card.split_once(&head_close) else {
            continue;
        };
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
        hits.push(WebSearchHit {
            title,
            snippet,
            url: unwrap_search_link(&link),
            pub_date: None,
            source,
        });
        if hits.len() >= limit {
            break;
        }
    }
    hits
}

fn class_is(tag: &str, class: &str) -> bool {
    attribute_value(tag, "class")
        .is_some_and(|value| value.split_ascii_whitespace().any(|word| word == class))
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

pub(super) fn article_excerpt(html: &str) -> Option<String> {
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
    let mut remaining = MAX_ARTICLE_CHARS;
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
        remaining = MAX_ARTICLE_CHARS - excerpt.chars().count();
        if remaining < 34 {
            break;
        }
    }
    (excerpt.chars().count() >= 90).then_some(excerpt)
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
