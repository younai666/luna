use super::{
    extract_attr,
    parsers::{class_is, display_date, element_content, opening_tags, publication_date},
    public_result_url,
    ranking::{normalize_title_key, social_content_key},
    unwrap_search_link, FailureKind, SocialPlatform, WebSearchHit,
};
use serde_json::Value;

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
            .map(|s| clean_snippet(s, 140))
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
        let pub_date =
            extract_xml_tag(block, "pubDate").and_then(|value| compact_rss_date(value, source));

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

fn compact_rss_date(raw: &str, source: &str) -> Option<String> {
    let date = chrono::DateTime::parse_from_rfc2822(raw.trim()).ok()?;
    let day = if matches!(source, "bing_news_zh" | "google_news_rss_zh") {
        date.with_timezone(&chrono::FixedOffset::east_opt(8 * 3600)?)
            .date_naive()
    } else {
        date.date_naive()
    };
    Some(day.to_string())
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

pub(super) fn parse_bilibili_json(
    raw: &str,
    limit: usize,
    published_between: Option<(u64, u64)>,
) -> Result<Vec<WebSearchHit>, FailureKind> {
    let body: Value = serde_json::from_str(raw).map_err(|_| FailureKind::SoftError)?;
    match body["code"].as_i64() {
        Some(0) => {}
        Some(-101 | -352 | -412 | -509 | -799) => return Err(FailureKind::HardWall),
        _ => return Err(FailureKind::SoftError),
    }
    Ok(body["data"]["result"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            if item["type"].as_str().is_some_and(|kind| kind != "video") {
                return None;
            }
            let published_at = item["pubdate"].as_u64().filter(|date| *date > 0);
            if published_between.is_some_and(|(begin, end)| {
                published_at.is_none_or(|date| !(begin..=end).contains(&date))
            }) {
                return None;
            }
            let canonical_id = item["bvid"].as_str().filter(|id| {
                id.starts_with("BV")
                    && id.len() == 12
                    && id.bytes().all(|byte| byte.is_ascii_alphanumeric())
            });
            let linked_id = item["arcurl"]
                .as_str()
                .and_then(|raw| public_result_url(&unwrap_search_link(raw)))
                .filter(|url| url.path().starts_with("/video/"))
                .and_then(|url| {
                    let (platform, id) = social_content_key(&url)?;
                    (platform == SocialPlatform::Bilibili).then(|| id.to_owned())
                });
            let id = canonical_id.or(linked_id.as_deref())?;
            let url = format!("https://www.bilibili.com/video/{id}/");
            let title = clean_snippet(item["title"].as_str()?, 140);
            if title.is_empty() {
                return None;
            }
            let description = clean_snippet(item["description"].as_str().unwrap_or_default(), 300);
            let author = clean_snippet(item["author"].as_str().unwrap_or_default(), 60);
            let snippet = match (author.is_empty(), description.is_empty()) {
                (true, _) => description,
                (_, true) => format!("UP主 {author}"),
                _ => format!("UP主 {author} · {description}"),
            };
            let pub_date = published_at
                .and_then(|date| i64::try_from(date).ok())
                .and_then(|date| date.checked_add(8 * 3600))
                .and_then(|date| chrono::DateTime::from_timestamp(date, 0))
                .map(|date| date.date_naive().to_string());
            Some(WebSearchHit {
                title,
                snippet,
                url,
                pub_date,
                source: "bilibili_json",
            })
        })
        .take(limit)
        .collect())
}

/// Brave's organic result markup is keyed by data-type="web".
pub(super) fn parse_brave_html(html: &str, limit: usize) -> Vec<WebSearchHit> {
    opening_tags(html, "div")
        .filter_map(|(start, tag)| {
            (extract_attr(tag, "data-type").as_deref() == Some("web"))
                .then(|| element_content(html, start, tag, "div"))
                .flatten()
        })
        .filter_map(|card| {
            let (title, url) = opening_tags(card, "a").find_map(|(start, tag)| {
                let content = element_content(card, start, tag, "a")?;
                let title = element_with_class(content, "div", "title")
                    .or_else(|| element_with_class(content, "div", "search-snippet-title"))?;
                let href = extract_attr(tag, "href")?;
                let url = public_result_url(&unwrap_search_link(&href))?;
                Some((clean_snippet(title, 140), url))
            })?;
            if title.is_empty() {
                return None;
            }
            let snippet = element_with_class(card, "div", "snippet-description")
                .or_else(|| element_with_class(card, "div", "content"))
                .map(|text| clean_snippet(text, 300))
                .unwrap_or_default();
            Some(WebSearchHit {
                title,
                pub_date: publication_date(card, &snippet),
                snippet,
                url: url.into(),
                source: "brave_html",
            })
        })
        .take(limit)
        .collect()
}

pub(super) fn parse_sogou_html(html: &str, limit: usize) -> Vec<WebSearchHit> {
    opening_tags(html, "div")
        .filter_map(|(start, tag)| {
            let rich = class_is(tag, "vrwrap");
            if !rich && !class_is(tag, "rb") {
                return None;
            }
            let card = element_content(html, start, tag, "div")?;
            if rich && opening_tags(card, "div").any(|(_, tag)| class_is(tag, "special-wrap")) {
                return None;
            }
            let heading = element_with_class(card, "h3", if rich { "vr-title" } else { "pt" })?;
            let (link_start, link_tag) = opening_tags(heading, "a").next()?;
            let title = clean_snippet(element_content(heading, link_start, link_tag, "a")?, 140);
            if title.is_empty() {
                return None;
            }
            let href = extract_attr(link_tag, "href")?;
            let url = if href.starts_with("/link?url=") {
                let direct = extract_attr(link_tag, "data-url")
                    .or_else(|| extract_attr(tag, "data-url"))
                    .or_else(|| {
                        opening_tags(card, "a")
                            .chain(opening_tags(card, "div"))
                            .find_map(|(_, inner)| extract_attr(inner, "data-url"))
                    });
                if let Some(raw) = direct {
                    public_result_url(&unwrap_search_link(&raw))
                } else {
                    public_result_url(&format!("https://www.sogou.com{href}"))
                }
            } else {
                public_result_url(&unwrap_search_link(&href))
            }?;
            let snippet = if rich {
                element_with_class(card, "div", "attribute-centent")
                    .or_else(|| element_with_class(card, "div", "space-txt"))
            } else {
                element_with_class(card, "div", "ft")
            }
            .map(|text| clean_snippet(text, 300))
            .unwrap_or_default();
            let pub_date = element_with_class(card, "span", "cite-date")
                .or_else(|| extract_tag_inner_between(card, "<cite", "</cite>"))
                .and_then(|text| {
                    let text = clean_snippet(text, 100);
                    display_date(text.trim_start_matches('-').trim())
                        .or_else(|| text.split_whitespace().find_map(display_date))
                });
            Some(WebSearchHit {
                title,
                snippet,
                url: url.into(),
                pub_date,
                source: "sogou_html",
            })
        })
        .take(limit)
        .collect()
}

fn element_with_class<'a>(html: &'a str, element: &'static str, class: &str) -> Option<&'a str> {
    opening_tags(html, element).find_map(|(start, tag)| {
        class_is(tag, class)
            .then(|| element_content(html, start, tag, element))
            .flatten()
    })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chinese_news_feeds_use_the_edition_calendar_at_midnight() {
        let rss = "<item><title>最新消息</title><link>https://example.org/news</link><pubDate>Mon, 07 Dec 2026 18:00:00 GMT</pubDate></item>";
        for source in ["bing_news_zh", "google_news_rss_zh"] {
            assert_eq!(
                parse_rss_items(rss, source, 1)[0].pub_date.as_deref(),
                Some("2026-12-08")
            );
        }
        assert_eq!(
            parse_rss_items(rss, "bing_news", 1)[0].pub_date.as_deref(),
            Some("2026-12-07")
        );
    }

    #[test]
    fn brave_selects_organic_cards_and_the_heading_destination() {
        let html = r#"
        <div data-type="ads"><a href="https://example.org/ad"><div class="title">Ad</div></a></div>
        <div class='snippet' data-type='web'>
          <a href='https://example.org/aux'>Aux</a><a href='https://example.org/doc?a=1&amp;b=2'>
            <div class='sitename-container'>example.org</div><div class='title search-snippet-title'>Rust release</div>
          </a>
          <div class='content'>Release notes with a <strong>stable</strong> build.</div>
        </div>
        <div data-type="web"><a href="http://127.0.0.1/"><div class="title">Private</div></a></div>"#;
        let hits = parse_brave_html(html, 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title, "Rust release");
        assert_eq!(hits[0].snippet, "Release notes with a stable build.");
        assert_eq!(hits[0].url, "https://example.org/doc?a=1&b=2");
        assert!(parse_brave_html(html, 0).is_empty());
    }

    #[test]
    fn sogou_parses_standard_and_rich_results_without_special_widgets() {
        let html = r#"
        <div class="rb"><h3 class="pt"><a href="/link?url=opaque" data-url="https://example.org/report">报道</a></h3>
          <div class="ft">第一条摘要</div><cite>来源 - 2026-12-7</cite>
        </div>
        <div class="vrwrap"><div class="special-wrap"><h3 class="vr-title"><a href="https://example.org/widget">聚合卡</a></h3></div></div>
        <div class="vrwrap"><h3 class="vr-title"><a href="//example.org/next">第二条</a></h3>
          <div class="attribute-centent">第二条摘要</div><span class='cite-date'>2026-12-08</span>
        </div>"#;
        let hits = parse_sogou_html(html, 10);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].url, "https://example.org/report");
        assert_eq!(hits[0].pub_date.as_deref(), Some("2026-12-07"));
        assert_eq!(hits[1].snippet, "第二条摘要");
        assert_eq!(hits[1].pub_date.as_deref(), Some("2026-12-08"));
    }

    #[test]
    fn bilibili_json_normalizes_public_video_citations_and_reports_walls() {
        let t = chrono::DateTime::parse_from_rfc3339("2026-12-07T19:00:00Z")
            .unwrap()
            .timestamp() as u64;
        let body = serde_json::json!({"code":0,"data":{"result":[
            {"type":"video","title":"自制<em>花灯</em>", "bvid":"BV1234567890", "arcurl":"http://www.bilibili.com/video/av1234567890/?spm_id_from=333", "pubdate": t, "description":"制作全过程", "author":"示例用户"},
            {"type":"video","title":"仿冒链接", "arcurl":"https://bilibili.com.example.org/video/BV1234567890/"},
            {"type":"video","title":"列表", "arcurl":"https://search.bilibili.com/all?keyword=花灯"},
            {"type":"video","title":"仅有BVID", "bvid":"BV14MWC6FEr9"}
        ]}});
        let body = body.to_string();
        let hits = parse_bilibili_json(&body, 10, None).unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].url, "https://www.bilibili.com/video/BV1234567890/");
        assert_eq!(hits[0].pub_date.as_deref(), Some("2026-12-08"));
        assert!(hits[0].snippet.contains("制作全过程"));
        assert_eq!(hits[1].url, "https://www.bilibili.com/video/BV14MWC6FEr9/");
        let in_range = parse_bilibili_json(&body, 10, Some((t, t + 3600))).unwrap();
        assert_eq!(in_range.len(), 1);
        assert_eq!(in_range[0].url, hits[0].url);
        assert!(parse_bilibili_json(&body, 10, Some((t + 1, t + 3600)))
            .unwrap()
            .is_empty());
        assert_eq!(
            parse_bilibili_json(r#"{"code":-412}"#, 10, None),
            Err(FailureKind::HardWall)
        );
        assert_eq!(
            parse_bilibili_json("unreadable", 10, None),
            Err(FailureKind::SoftError)
        );
    }
}
