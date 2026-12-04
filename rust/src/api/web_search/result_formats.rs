use super::{
    extract_attr, public_result_url,
    ranking::{normalize_title_key, social_content_key},
    unwrap_search_link, SocialPlatform, WebSearchHit,
};

/// Parses RSS 2.0 item entries from Bing and Google News.
pub(crate) fn parse_rss_items(xml: &str, source: &'static str, limit: usize) -> Vec<WebSearchHit> {
    if limit == 0 {
        return Vec::new();
    }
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
            .map(|s| clean_snippet(&decode_xml_entities(s), 300))
            .unwrap_or_default();
        // Google's single-article description is the linked headline and publisher.
        let repeated_title =
            !title.is_empty() && normalize_title_key(&raw_desc) == normalize_title_key(&title);
        let snippet = if repeated_title {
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
                url: unwrap_search_link(&url),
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

fn compact_rss_date(raw: &str) -> Option<String> {
    chrono::DateTime::parse_from_rfc2822(raw.trim())
        .ok()
        .map(|date| date.date_naive().to_string())
}

/// Parses 360 Search HTML (`li class="res-list"`) distilled from `free-search-mcp/so360.rs`.
pub(crate) fn parse_so360_html(html: &str, limit: usize) -> Vec<WebSearchHit> {
    if limit == 0 {
        return Vec::new();
    }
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
        let url = extract_tag_inner_between(block, "<h3", "</h3>")
            .and_then(|head| {
                head.find("<a ")
                    .and_then(|start| head[start..].split_once('>'))
            })
            .and_then(|(tag, _)| {
                extract_attr(tag, "data-mdurl").or_else(|| extract_attr(tag, "href"))
            })
            .map(|url| unwrap_search_link(&url))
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
pub(super) fn parse_bilibili_html(html: &str, limit: usize) -> Vec<WebSearchHit> {
    if limit == 0 {
        return Vec::new();
    }
    let mut hits = Vec::new();
    for (start, _) in html.match_indices("<h3 class=\"bili-video-card__info--tit\"") {
        let before = &html[..start];
        let Some(anchor) = before.rfind("<a ") else {
            continue;
        };
        let Some(url) = extract_attr(&html[anchor..start], "href") else {
            continue;
        };
        let Some(url) = public_result_url(&unwrap_search_link(&url)) else {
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
    if limit == 0 {
        return Vec::new();
    }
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
            .or_else(|| {
                block.match_indices("<a ").find_map(|(i, _)| {
                    let (tag, _) = block[i..].split_once('>')?;
                    extract_attr(tag, "href").filter(|url| public_result_url(url).is_some())
                })
            })
            .map(|url| unwrap_search_link(&url))
            .unwrap_or_default();
        if public_result_url(&url).is_none() {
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

pub(super) fn extract_tag_inner_between<'a>(
    block: &'a str,
    open_prefix: &str,
    close_tag: &str,
) -> Option<&'a str> {
    let start_tag = block.find(open_prefix)?;
    let content_start = block[start_tag..].find('>')? + start_tag + 1;
    let content_end = block[content_start..].find(close_tag)? + content_start;
    Some(&block[content_start..content_end])
}

pub(super) fn extract_xml_tag<'a>(block: &'a str, tag: &str) -> Option<&'a str> {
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

pub(super) fn clean_snippet(raw: &str, max_chars: usize) -> String {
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

pub(in crate::api) fn decode_xml_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'&' {
            if let Some(semi_rel) = bytes[i..].iter().take(11).position(|&byte| byte == b';') {
                if semi_rel <= 10 {
                    let entity = &input[i + 1..i + semi_rel];
                    let decoded = match entity {
                        "amp" => Some('&'),
                        "lt" => Some('<'),
                        "gt" => Some('>'),
                        "quot" => Some('"'),
                        "apos" => Some('\''),
                        "nbsp" | "ensp" | "emsp" | "thinsp" => Some(' '),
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
