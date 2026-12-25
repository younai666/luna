//! Login-free pure-HTTPS structured platform readers and real-time quotes
//! distilled from `Agent-Reach` (GitHub REST, V2EX API, Bilibili view/popular,
//! Reddit JSON + block guard, Tencent stock quotes via UTF-8 smartbox + ASCII qt).
use std::time::{Duration, Instant};

use chrono::DateTime;
use serde_json::Value;
use url::{form_urlencoded, Url};

use super::transport::{
    fetch_fixed_get, resolve_fixed_redirect, APP_UA, BROWSER_UA, MAX_SEARCH_BODY_BYTES,
};
use super::{clean_snippet, is_domain, ranking, FailureKind, SearchQuery, WebSearchHit};

const README_MAX_CHARS: usize = 6_000;
const GITHUB_MAX_COMMENTS: usize = 15;
const V2EX_MAX_REPLIES: usize = 15;
const REDDIT_MAX_COMMENTS: usize = 12;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum PlatformTarget {
    GitHubRepo { owner: String, repo: String },
    GitHubIssue { owner: String, repo: String, number: u64 },
    V2exTopic { id: String },
    BilibiliVideo { bvid: String },
    BilibiliShortLink { raw: String },
    RedditPost,
}

pub(super) fn detect_platform_target(url: &Url) -> Option<PlatformTarget> {
    let host = url.host_str()?.to_ascii_lowercase();
    let segs: Vec<&str> = url.path_segments()?.filter(|s| !s.is_empty()).collect();
    if is_domain(&host, "github.com") {
        let valid_seg = |s: &str| {
            !s.is_empty()
                && s.len() <= 100
                && !s.chars().all(|c| c == '.')
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        };
        return match segs.as_slice() {
            [owner, repo] if valid_seg(owner) && valid_seg(repo) => {
                Some(PlatformTarget::GitHubRepo {
                    owner: (*owner).to_owned(),
                    repo: repo.strip_suffix(".git").unwrap_or(repo).to_owned(),
                })
            }
            [owner, repo, "issues" | "pull", num]
                if valid_seg(owner) && valid_seg(repo) && !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit()) =>
            {
                let number = num.parse::<u64>().ok()?;
                Some(PlatformTarget::GitHubIssue {
                    owner: (*owner).to_owned(),
                    repo: repo.strip_suffix(".git").unwrap_or(repo).to_owned(),
                    number,
                })
            }
            _ => None,
        };
    }
    if is_domain(&host, "v2ex.com") {
        if let ["t", id] = segs.as_slice() {
            if !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) {
                return Some(PlatformTarget::V2exTopic {
                    id: (*id).to_owned(),
                });
            }
        }
        return None;
    }
    if is_domain(&host, "b23.tv") {
        return Some(PlatformTarget::BilibiliShortLink {
            raw: url.as_str().to_owned(),
        });
    }
    if is_domain(&host, "bilibili.com") {
        if let Some(bv) = extract_bvid(url.as_str()) {
            return Some(PlatformTarget::BilibiliVideo { bvid: bv });
        }
        return None;
    }
    if is_domain(&host, "reddit.com") && super::sources::is_reddit_thread(url) {
        return Some(PlatformTarget::RedditPost);
    }
    None
}

fn extract_bvid(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    for i in 0..bytes.len().saturating_sub(11) {
        if bytes[i] == b'B'
            && bytes[i + 1] == b'V'
            && bytes[i + 2..i + 12].iter().all(u8::is_ascii_alphanumeric)
        {
            return Some(text[i..i + 12].to_owned());
        }
    }
    None
}

/// Detects Reddit's network-policy / login block pages so neither direct, Jina,
/// nor Exa relays treat a block page as valid article text or bench other sites.
pub(super) fn is_reddit_block_page(url: &Url, text: &str) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    if !(is_domain(host, "reddit.com") || is_domain(host, "redd.it")) {
        return false;
    }
    let head: String = text
        .trim_start()
        .trim_start_matches(['#', ' '])
        .chars()
        .take(240)
        .flat_map(char::to_lowercase)
        .collect();
    head.starts_with("you've been blocked by network security")
        || head.starts_with("you\u{2019}ve been blocked by network security")
        || head.starts_with("whoa there, pardner! your request has been blocked")
}

pub(super) async fn read_platform_target(
    url: &Url,
    target: &PlatformTarget,
    deadline: Instant,
) -> Result<WebSearchHit, FailureKind> {
    match target {
        PlatformTarget::GitHubRepo { owner, repo } => {
            read_github_repo(url, owner, repo, deadline).await
        }
        PlatformTarget::GitHubIssue {
            owner,
            repo,
            number,
        } => read_github_issue(url, owner, repo, *number, deadline).await,
        PlatformTarget::V2exTopic { id } => read_v2ex_topic(url, id, deadline).await,
        PlatformTarget::BilibiliVideo { bvid } => read_bilibili_video(url, bvid, deadline).await,
        PlatformTarget::BilibiliShortLink { raw } => {
            let resolved = resolve_fixed_redirect(raw, "b23.tv", deadline).await?;
            let host = resolved.host_str().unwrap_or_default();
            if !is_domain(host, "bilibili.com") {
                return Err(FailureKind::SoftError);
            }
            let bvid = extract_bvid(resolved.as_str()).ok_or(FailureKind::SoftError)?;
            read_bilibili_video(url, &bvid, deadline).await
        }
        PlatformTarget::RedditPost => read_reddit_thread(url, deadline).await,
    }
}

fn github_status_error(status: u16, headers: &reqwest::header::HeaderMap) -> FailureKind {
    let remaining_zero = headers
        .get("x-ratelimit-remaining")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.trim() == "0");
    let has_retry_after = headers.get("retry-after").is_some();
    if status == 429 || (status == 403 && (remaining_zero || has_retry_after)) {
        FailureKind::HardWall
    } else {
        FailureKind::SoftError
    }
}

pub(super) async fn search_github(
    query: &SearchQuery,
    limit: usize,
    deadline: Instant,
) -> Result<Vec<WebSearchHit>, FailureKind> {
    let q = query
        .keywords
        .split_whitespace()
        .filter(|tok| {
            let low = tok.to_ascii_lowercase();
            !matches!(low.as_str(), "github" | "site:github.com" | "上" | "一个" | "最火的" | "热门的")
        })
        .collect::<Vec<_>>()
        .join(" ");
    let q = q.trim();
    if q.is_empty() {
        return Ok(Vec::new());
    }
    let mut url = Url::parse("https://api.github.com/search/repositories").expect("static gh url");
    url.query_pairs_mut()
        .append_pair("q", q)
        .append_pair("per_page", &limit.clamp(3, 10).to_string());
    let headers = [
        ("User-Agent", APP_UA),
        ("Accept", "application/vnd.github+json"),
    ];
    let (status, resp_headers, body) =
        fetch_fixed_get(url.as_str(), &headers, deadline, MAX_SEARCH_BODY_BYTES, false).await?;
    if status != 200 {
        return Err(github_status_error(status, &resp_headers));
    }
    Ok(parse_github_search(&body, limit))
}

pub(super) fn parse_github_search(body: &str, limit: usize) -> Vec<WebSearchHit> {
    let Ok(doc) = serde_json::from_str::<Value>(body) else {
        return Vec::new();
    };
    doc["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| {
            let full = r["full_name"].as_str()?;
            let html_url = ranking::public_result_url(r["html_url"].as_str()?)?;
            let desc = clean_snippet(r["description"].as_str().unwrap_or_default(), 260);
            let stars = r["stargazers_count"].as_u64().unwrap_or(0);
            let lang = r["language"].as_str().unwrap_or("未知语言");
            let updated = r["pushed_at"]
                .as_str()
                .and_then(|s| s.get(..10))
                .map(str::to_owned);
            let snippet = format!("★{stars} · {lang} · {desc}");
            Some(WebSearchHit {
                title: full.to_owned(),
                snippet,
                url: html_url.into(),
                pub_date: updated,
                source: "github_api",
            })
        })
        .take(limit)
        .collect()
}

async fn read_github_repo(
    url: &Url,
    owner: &str,
    repo: &str,
    deadline: Instant,
) -> Result<WebSearchHit, FailureKind> {
    let meta_url = format!("https://api.github.com/repos/{owner}/{repo}");
    let readme_url = format!("https://api.github.com/repos/{owner}/{repo}/readme");
    let meta_headers = [
        ("User-Agent", APP_UA),
        ("Accept", "application/vnd.github+json"),
    ];
    let readme_headers = [
        ("User-Agent", APP_UA),
        ("Accept", "application/vnd.github.raw"),
    ];
    let (meta_res, readme_res) = tokio::join!(
        fetch_fixed_get(&meta_url, &meta_headers, deadline, MAX_SEARCH_BODY_BYTES, false),
        fetch_fixed_get(&readme_url, &readme_headers, deadline, MAX_SEARCH_BODY_BYTES, false),
    );
    let (status, resp_headers, meta_body) = meta_res?;
    if status != 200 {
        return Err(github_status_error(status, &resp_headers));
    }
    let meta: Value = serde_json::from_str(&meta_body).map_err(|_| FailureKind::SoftError)?;
    let full = meta["full_name"].as_str().unwrap_or(&format!("{owner}/{repo}")).to_owned();
    let stars = meta["stargazers_count"].as_u64().unwrap_or(0);
    let forks = meta["forks_count"].as_u64().unwrap_or(0);
    let lang = meta["language"].as_str().unwrap_or("未标注");
    let license = meta["license"]["spdx_id"].as_str().unwrap_or("未标注");
    let desc = meta["description"].as_str().unwrap_or_default().trim();
    let pushed = meta["pushed_at"].as_str().and_then(|s| s.get(..10)).map(str::to_owned);
    let mut parts = vec![format!(
        "{full} · ★{stars} · Forks {forks} · {lang} · License {license}"
    )];
    if !desc.is_empty() {
        parts.push(desc.to_owned());
    }
    if let Ok((200, _, readme)) = readme_res {
        let trimmed: String = readme.trim().chars().take(README_MAX_CHARS).collect();
        if !trimmed.is_empty() {
            parts.push(format!("--- README ---\n{trimmed}"));
        }
    }
    Ok(WebSearchHit {
        title: full,
        snippet: parts.join("\n\n"),
        url: url.to_string(),
        pub_date: pushed,
        source: "github_api",
    })
}

async fn read_github_issue(
    url: &Url,
    owner: &str,
    repo: &str,
    number: u64,
    deadline: Instant,
) -> Result<WebSearchHit, FailureKind> {
    let issue_url = format!("https://api.github.com/repos/{owner}/{repo}/issues/{number}");
    let comments_url = format!(
        "https://api.github.com/repos/{owner}/{repo}/issues/{number}/comments?per_page={GITHUB_MAX_COMMENTS}"
    );
    let headers = [
        ("User-Agent", APP_UA),
        ("Accept", "application/vnd.github+json"),
    ];
    let (issue_res, comments_res) = tokio::join!(
        fetch_fixed_get(&issue_url, &headers, deadline, MAX_SEARCH_BODY_BYTES, false),
        fetch_fixed_get(&comments_url, &headers, deadline, MAX_SEARCH_BODY_BYTES, false),
    );
    let (status, resp_headers, issue_body) = issue_res?;
    if status != 200 {
        return Err(github_status_error(status, &resp_headers));
    }
    let issue: Value = serde_json::from_str(&issue_body).map_err(|_| FailureKind::SoftError)?;
    let kind = if issue.get("pull_request").is_some() {
        "PR"
    } else {
        "Issue"
    };
    let state = issue["state"].as_str().unwrap_or("unknown");
    let author = issue["user"]["login"].as_str().unwrap_or("?");
    let title = issue["title"].as_str().unwrap_or("(无标题)");
    let total_comments = issue["comments"].as_u64().unwrap_or(0);
    let date = issue["created_at"].as_str().and_then(|s| s.get(..10)).map(str::to_owned);
    let mut parts = vec![format!(
        "[{owner}/{repo} {kind} #{number}] {state} · @{author}\n{}",
        issue["body"].as_str().unwrap_or_default().trim()
    )];
    if let Ok((200, _, cb)) = comments_res {
        if let Ok(list) = serde_json::from_str::<Vec<Value>>(&cb) {
            if !list.is_empty() {
                parts.push("--- 评论摘录 ---".to_owned());
                for c in list.iter().take(GITHUB_MAX_COMMENTS) {
                    let who = c["user"]["login"].as_str().unwrap_or("?");
                    let text = c["body"].as_str().unwrap_or_default().trim();
                    if !text.is_empty() {
                        parts.push(format!("@{who}: {}", clean_snippet(text, 480)));
                    }
                }
                if total_comments > list.len() as u64 {
                    parts.push(format!(
                        "[完整度说明：共 {total_comments} 条评论，当前仅展示前 {} 条]",
                        list.len()
                    ));
                }
            }
        }
    }
    Ok(WebSearchHit {
        title: format!("{owner}/{repo} #{number} {title}"),
        snippet: parts.join("\n\n"),
        url: url.to_string(),
        pub_date: date,
        source: "github_api",
    })
}

pub(super) async fn fetch_v2ex_hot(
    limit: usize,
    deadline: Instant,
) -> Result<Vec<WebSearchHit>, FailureKind> {
    let headers = [("User-Agent", APP_UA), ("Accept", "application/json")];
    let (status, _, body) = fetch_fixed_get(
        "https://www.v2ex.com/api/topics/hot.json",
        &headers,
        deadline,
        MAX_SEARCH_BODY_BYTES,
        false,
    )
    .await?;
    if status != 200 {
        return Err(if matches!(status, 403 | 429) {
            FailureKind::HardWall
        } else {
            FailureKind::SoftError
        });
    }
    Ok(parse_v2ex_topics(&body, limit))
}

pub(super) async fn search_v2ex_node_or_hot(
    query: &SearchQuery,
    limit: usize,
    deadline: Instant,
) -> Result<Vec<WebSearchHit>, FailureKind> {
    let raw = query.keywords.trim();
    let lower = raw.to_ascii_lowercase();
    let node = lower
        .split_whitespace()
        .find_map(|tok| tok.strip_prefix("node:").or_else(|| tok.strip_prefix("节点:")))
        .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'));
    if let Some(node_name) = node {
        let headers = [("User-Agent", APP_UA), ("Accept", "application/json")];
        let mut url =
            Url::parse("https://www.v2ex.com/api/topics/show.json").expect("static v2ex url");
        url.query_pairs_mut().append_pair("node_name", node_name);
        let (status, _, body) =
            fetch_fixed_get(url.as_str(), &headers, deadline, MAX_SEARCH_BODY_BYTES, false).await?;
        if status != 200 {
            return Err(FailureKind::SoftError);
        }
        return Ok(parse_v2ex_topics(&body, limit));
    }
    // V2EX has no public keyword search API; filter hot topics first (fast 1-RTT).
    let hot = fetch_v2ex_hot(30, deadline).await?;
    let tokens = ranking::extract_subject_tokens(raw);
    if tokens.is_empty() {
        return Ok(hot.into_iter().take(limit).collect());
    }
    let matched: Vec<_> = hot
        .into_iter()
        .filter(|h| {
            tokens
                .iter()
                .any(|t| ranking::contains_subject(&h.title, t) || ranking::contains_subject(&h.snippet, t))
        })
        .take(limit)
        .collect();
    Ok(matched)
}

pub(super) fn parse_v2ex_topics(body: &str, limit: usize) -> Vec<WebSearchHit> {
    let Ok(list) = serde_json::from_str::<Vec<Value>>(body) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|t| {
            let title = clean_snippet(t["title"].as_str()?, 140);
            let id = t["id"].as_u64()?;
            let url = t["url"]
                .as_str()
                .and_then(|u| ranking::public_result_url(u).map(String::from))
                .unwrap_or_else(|| format!("https://www.v2ex.com/t/{id}"));
            let node = t["node"]["title"].as_str().unwrap_or_default();
            let replies = t["replies"].as_u64().unwrap_or(0);
            let content = clean_snippet(t["content"].as_str().unwrap_or_default(), 220);
            let date = t["created"]
                .as_i64()
                .and_then(|ts| DateTime::from_timestamp(ts, 0))
                .map(|dt| dt.date_naive().to_string());
            let prefix = if node.is_empty() {
                format!("{replies} 回复")
            } else {
                format!("{node} · {replies} 回复")
            };
            let snippet = if content.is_empty() {
                prefix
            } else {
                format!("{prefix} · {content}")
            };
            Some(WebSearchHit {
                title,
                snippet,
                url,
                pub_date: date,
                source: "v2ex_api",
            })
        })
        .take(limit)
        .collect()
}

async fn read_v2ex_topic(
    url: &Url,
    id: &str,
    deadline: Instant,
) -> Result<WebSearchHit, FailureKind> {
    let headers = [("User-Agent", APP_UA), ("Accept", "application/json")];
    let topic_url = format!("https://www.v2ex.com/api/topics/show.json?id={id}");
    let replies_url = format!("https://www.v2ex.com/api/replies/show.json?topic_id={id}&page=1");
    let (topic_res, replies_res) = tokio::join!(
        fetch_fixed_get(&topic_url, &headers, deadline, MAX_SEARCH_BODY_BYTES, false),
        fetch_fixed_get(&replies_url, &headers, deadline, MAX_SEARCH_BODY_BYTES, false),
    );
    let (status, _, body) = topic_res?;
    if status != 200 {
        return Err(FailureKind::SoftError);
    }
    let data: Value = serde_json::from_str(&body).map_err(|_| FailureKind::SoftError)?;
    let topic = data.as_array().and_then(|a| a.first()).unwrap_or(&data);
    let title = topic["title"].as_str().ok_or(FailureKind::SilentEmpty)?;
    let author = topic["member"]["username"].as_str().unwrap_or("?");
    let total_replies = topic["replies"].as_u64().unwrap_or(0);
    let date = topic["created"]
        .as_i64()
        .and_then(|ts| DateTime::from_timestamp(ts, 0))
        .map(|dt| dt.date_naive().to_string());
    let mut parts = vec![format!(
        "@{author}: {}",
        topic["content"].as_str().unwrap_or_default().trim()
    )];
    if let Ok((200, _, rb)) = replies_res {
        if let Ok(list) = serde_json::from_str::<Vec<Value>>(&rb) {
            if !list.is_empty() {
                parts.push("--- 回复摘录 ---".to_owned());
                for r in list.iter().take(V2EX_MAX_REPLIES) {
                    let who = r["member"]["username"].as_str().unwrap_or("?");
                    let text = clean_snippet(r["content"].as_str().unwrap_or_default(), 320);
                    if !text.is_empty() {
                        parts.push(format!("@{who}: {text}"));
                    }
                }
                if total_replies > list.len().min(V2EX_MAX_REPLIES) as u64 {
                    parts.push(format!(
                        "[完整度说明：共 {total_replies} 条回复，当前仅展示前 {} 条]",
                        list.len().min(V2EX_MAX_REPLIES)
                    ));
                }
            }
        }
    }
    Ok(WebSearchHit {
        title: clean_snippet(title, 140),
        snippet: parts.join("\n\n"),
        url: url.to_string(),
        pub_date: date,
        source: "v2ex_api",
    })
}

pub(super) async fn read_bilibili_video(
    url: &Url,
    bvid: &str,
    deadline: Instant,
) -> Result<WebSearchHit, FailureKind> {
    let endpoint = format!("https://api.bilibili.com/x/web-interface/view?bvid={bvid}");
    let headers = [
        ("User-Agent", BROWSER_UA),
        ("Referer", "https://www.bilibili.com/"),
        ("Accept", "application/json"),
    ];
    let (status, _, body) =
        fetch_fixed_get(&endpoint, &headers, deadline, MAX_SEARCH_BODY_BYTES, false).await?;
    if matches!(status, 403 | 412 | 429) {
        return Err(FailureKind::HardWall);
    }
    if status != 200 {
        return Err(FailureKind::SoftError);
    }
    parse_bilibili_view(url, &body).ok_or(FailureKind::SilentEmpty)
}

pub(super) fn parse_bilibili_view(url: &Url, body: &str) -> Option<WebSearchHit> {
    let doc: Value = serde_json::from_str(body).ok()?;
    if doc["code"].as_i64() != Some(0) {
        return None;
    }
    let d = &doc["data"];
    let title = clean_snippet(d["title"].as_str()?, 140);
    let author = d["owner"]["name"].as_str().unwrap_or("?");
    let tname = d["tname"].as_str().unwrap_or_default();
    let duration = d["duration"].as_u64().unwrap_or(0);
    let stat = &d["stat"];
    let view = stat["view"].as_u64().unwrap_or(0);
    let like = stat["like"].as_u64().unwrap_or(0);
    let coin = stat["coin"].as_u64().unwrap_or(0);
    let reply = stat["reply"].as_u64().unwrap_or(0);
    let desc = d["desc"].as_str().unwrap_or_default().trim();
    let pub_date = d["pubdate"]
        .as_i64()
        .and_then(|ts| ts.checked_add(8 * 3600))
        .and_then(|ts| DateTime::from_timestamp(ts, 0))
        .map(|dt| dt.date_naive().to_string());
    let mut text = format!(
        "UP主 {author} · 分区 {tname} · 时长 {}:{:02} · 播放 {view} · 点赞 {like} · 投币 {coin} · 评论 {reply}",
        duration / 60,
        duration % 60
    );
    if !desc.is_empty() {
        text.push_str(&format!("\n\n简介：{desc}"));
    }
    text.push_str("\n[完整度说明：仅含视频元信息与简介，未读取字幕与评论区]");
    Some(WebSearchHit {
        title,
        snippet: text,
        url: url.to_string(),
        pub_date,
        source: "bilibili_view",
    })
}

pub(super) async fn fetch_bilibili_popular(
    limit: usize,
    deadline: Instant,
) -> Result<Vec<WebSearchHit>, FailureKind> {
    let endpoint = format!(
        "https://api.bilibili.com/x/web-interface/popular?ps={}&pn=1",
        limit.clamp(5, 25)
    );
    let headers = [
        ("User-Agent", BROWSER_UA),
        ("Referer", "https://www.bilibili.com/"),
        ("Accept", "application/json"),
    ];
    let (status, _, body) =
        fetch_fixed_get(&endpoint, &headers, deadline, MAX_SEARCH_BODY_BYTES, false).await?;
    if matches!(status, 403 | 412 | 429) {
        return Err(FailureKind::HardWall);
    }
    if status != 200 {
        return Err(FailureKind::SoftError);
    }
    let doc: Value = serde_json::from_str(&body).map_err(|_| FailureKind::SoftError)?;
    if doc["code"].as_i64() != Some(0) {
        return Err(FailureKind::HardWall);
    }
    Ok(doc["data"]["list"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| {
            let bvid = v["bvid"].as_str()?;
            let title = clean_snippet(v["title"].as_str()?, 140);
            let owner = v["owner"]["name"].as_str().unwrap_or("?");
            let view = v["stat"]["view"].as_u64().unwrap_or(0);
            let desc = clean_snippet(v["desc"].as_str().unwrap_or_default(), 160);
            let pub_date = v["pubdate"]
                .as_i64()
                .and_then(|ts| ts.checked_add(8 * 3600))
                .and_then(|ts| DateTime::from_timestamp(ts, 0))
                .map(|dt| dt.date_naive().to_string());
            let snippet = if desc.is_empty() {
                format!("UP主 {owner} · 播放 {view}")
            } else {
                format!("UP主 {owner} · 播放 {view} · {desc}")
            };
            Some(WebSearchHit {
                title,
                snippet,
                url: format!("https://www.bilibili.com/video/{bvid}/"),
                pub_date,
                source: "bilibili_popular",
            })
        })
        .take(limit)
        .collect())
}

async fn read_reddit_thread(url: &Url, deadline: Instant) -> Result<WebSearchHit, FailureKind> {
    let clean_path = url.path().trim_end_matches('/');
    let endpoint = format!("https://www.reddit.com{clean_path}.json?raw_json=1&limit=15");
    let headers = [("User-Agent", APP_UA), ("Accept", "application/json")];
    let (status, _, body) =
        fetch_fixed_get(&endpoint, &headers, deadline, MAX_SEARCH_BODY_BYTES, false).await?;
    if matches!(status, 403 | 429) || is_reddit_block_page(url, &body) {
        return Err(FailureKind::HardWall);
    }
    if status != 200 {
        return Err(FailureKind::SoftError);
    }
    parse_reddit_thread_json(url, &body).ok_or(FailureKind::SilentEmpty)
}

pub(super) fn parse_reddit_thread_json(url: &Url, body: &str) -> Option<WebSearchHit> {
    let listings: Vec<Value> = serde_json::from_str(body).ok()?;
    let post = &listings.first()?["data"]["children"].as_array()?.first()?["data"];
    if post["over_18"].as_bool() == Some(true) {
        return None;
    }
    let title = clean_snippet(post["title"].as_str()?, 140);
    let author = post["author"].as_str().unwrap_or("?");
    let score = post["score"].as_i64().unwrap_or(0);
    let num_comments = post["num_comments"].as_u64().unwrap_or(0);
    let selftext = post["selftext"].as_str().unwrap_or_default().trim();
    let pub_date = post["created_utc"]
        .as_f64()
        .and_then(|s| DateTime::from_timestamp(s as i64, 0))
        .map(|dt| dt.date_naive().to_string());
    let mut parts = vec![format!("u/{author} · ▲{score} · {num_comments} 评论")];
    if !selftext.is_empty() {
        parts.push(selftext.to_owned());
    }
    if let Some(comments) = listings.get(1).and_then(|l| l["data"]["children"].as_array()) {
        let mut shown = 0usize;
        for c in comments {
            if shown >= REDDIT_MAX_COMMENTS {
                break;
            }
            if c["kind"].as_str() != Some("t1") {
                continue;
            }
            let d = &c["data"];
            let c_body = clean_snippet(d["body"].as_str().unwrap_or_default(), 320);
            if c_body.is_empty() || matches!(c_body.as_str(), "[deleted]" | "[removed]") {
                continue;
            }
            let who = d["author"].as_str().unwrap_or("?");
            let pts = d["score"].as_i64().unwrap_or(0);
            if shown == 0 {
                parts.push("--- 高赞评论摘录 ---".to_owned());
            }
            parts.push(format!("u/{who} (▲{pts}): {c_body}"));
            shown += 1;
        }
        if num_comments > shown as u64 {
            parts.push(format!(
                "[完整度说明：共 {num_comments} 条评论，当前仅展示前 {shown} 条]"
            ));
        }
    }
    Some(WebSearchHit {
        title,
        snippet: parts.join("\n\n"),
        url: url.to_string(),
        pub_date,
        source: "reddit",
    })
}

/// Detects explicit stock tickers (`600519`, `SH600519`, `HK00700`) or minimal
/// quote keywords (`股价`/`stock price`/`quote`) without a large Chinese phrase list.
pub(super) fn stock_query_term(keywords: &str) -> Option<String> {
    let trimmed = keywords.trim();
    let compact = trimmed.trim_start_matches('$').to_ascii_uppercase();
    let explicit_numeric_ticker = (compact.len() == 6 && compact.bytes().all(|b| b.is_ascii_digit()))
        || (compact.len() == 8
            && matches!(&compact[..2], "SH" | "SZ" | "BJ")
            && compact[2..].bytes().all(|b| b.is_ascii_digit()))
        || (compact.starts_with("HK")
            && (3..=7).contains(&compact.len())
            && compact[2..].bytes().all(|b| b.is_ascii_digit()));
    if explicit_numeric_ticker {
        return Some(trimmed.trim_start_matches('$').to_owned());
    }
    let lower = trimmed.to_ascii_lowercase();
    let has_cue = ["股价", "股票", "行情", "stock price", "share price", "quote"]
        .iter()
        .any(|cue| lower.contains(cue));
    if !has_cue {
        return None;
    }
    let mut cleaned = trimmed.to_owned();
    for cue in ["stock price", "share price", "quote", "股价", "股票", "行情"] {
        cleaned = cleaned.replace(cue, " ");
    }
    let term = cleaned
        .split_whitespace()
        .next()
        .map(|s| s.trim_start_matches('$'))
        .unwrap_or_default()
        .to_owned();
    (!term.is_empty() && term.chars().count() <= 32).then_some(term)
}

pub(super) fn direct_tencent_code(term: &str) -> Option<String> {
    let raw = term.trim().trim_start_matches('$').to_ascii_uppercase();
    let raw = raw
        .strip_prefix("NASDAQ:")
        .or_else(|| raw.strip_prefix("NYSE:"))
        .unwrap_or(&raw);
    if raw.len() == 8
        && matches!(&raw[..2], "SH" | "SZ" | "BJ")
        && raw[2..].bytes().all(|b| b.is_ascii_digit())
    {
        return Some(raw.to_ascii_lowercase());
    }
    if raw.len() == 6 && raw.bytes().all(|b| b.is_ascii_digit()) {
        let prefix = if raw.starts_with("920") {
            "bj"
        } else if raw.starts_with(['5', '6', '9']) {
            "sh"
        } else if raw.starts_with(['4', '8']) {
            "bj"
        } else {
            "sz"
        };
        return Some(format!("{prefix}{raw}"));
    }
    if let Some(hk) = raw.strip_prefix("HK") {
        if (1..=5).contains(&hk.len()) && hk.bytes().all(|b| b.is_ascii_digit()) {
            return Some(format!("hk{hk:0>5}"));
        }
    }
    if (1..=5).contains(&raw.len()) && raw.bytes().all(|b| b.is_ascii_digit()) {
        return Some(format!("hk{raw:0>5}"));
    }
    if (1..=10).contains(&raw.len())
        && raw.bytes().next()?.is_ascii_uppercase()
        && raw
            .bytes()
            .all(|b| b.is_ascii_uppercase() || matches!(b, b'.' | b'-'))
    {
        return Some(format!("us{raw}"));
    }
    None
}

pub(super) fn parse_tencent_smartbox(body: &str) -> Option<(String, String)> {
    let (_, rest) = body.split_once("=\"")?;
    let (raw_quoted, _) = rest.split_once('"')?;
    if raw_quoted.is_empty() || raw_quoted == "N" {
        return None;
    }
    let decoded: String = serde_json::from_str(&format!("\"{raw_quoted}\"")).ok()?;
    let first = decoded.split('^').next()?;
    let parts: Vec<&str> = first.split('~').collect();
    if parts.len() < 3 {
        return None;
    }
    let market = parts[0].to_ascii_lowercase();
    let code = parts[1].trim();
    let name = parts[2].trim();
    let symbol = match market.as_str() {
        "sh" | "sz" | "bj" | "hk" => format!("{market}{code}"),
        "us" => format!("us{}", code.split('.').next().unwrap_or(code).to_ascii_uppercase()),
        _ => return None,
    };
    Some((symbol, name.to_owned()))
}

pub(super) fn parse_tencent_quote(
    body: &str,
    code: &str,
    utf8_name: Option<&str>,
) -> Option<WebSearchHit> {
    let (_, rest) = body.split_once("=\"")?;
    let (inner, _) = rest.split_once('"')?;
    let f: Vec<&str> = inner.split('~').collect();
    if f.len() < 35 {
        return None;
    }
    let current = f[3].trim();
    if current.is_empty() || current == "0.00" && f[4].trim() == "0.00" {
        return None;
    }
    let display_symbol = f[2].trim().to_ascii_uppercase();
    let market_tag = &code[..2].to_ascii_uppercase();
    let name = utf8_name
        .filter(|n| !n.is_empty())
        .unwrap_or(&display_symbol);
    let last_close = f[4].trim();
    let open = f[5].trim();
    let chg = f[31].trim();
    let pct = f[32].trim();
    let high = f[33].trim();
    let low = f[34].trim();
    let raw_time = f[30].trim();
    let pub_date = (raw_time.len() >= 8 && raw_time.as_bytes()[..8].iter().all(u8::is_ascii_digit))
        .then(|| format!("{}-{}-{}", &raw_time[..4], &raw_time[4..6], &raw_time[6..8]))
        .or_else(|| {
            (raw_time.len() >= 10 && raw_time.as_bytes()[4] == b'-')
                .then(|| raw_time[..10].to_owned())
        });
    let snippet = format!(
        "腾讯参考行情（{market_tag}:{display_symbol}，时间 {raw_time}）：现价 {current}，涨跌 {chg}（{pct}%），昨收 {last_close}，今开 {open}，最高 {high}，最低 {low}。"
    );
    let xq_symbol = match market_tag.as_str() {
        "SH" | "SZ" | "BJ" => format!("{market_tag}{display_symbol}"),
        _ => display_symbol.clone(),
    };
    Some(WebSearchHit {
        title: format!("{name} ({xq_symbol}) 实时参考股价"),
        snippet,
        url: format!("https://xueqiu.com/S/{xq_symbol}"),
        pub_date,
        source: "tencent_quote",
    })
}

pub(super) async fn search_stock_quote(
    query: &SearchQuery,
    deadline: Instant,
) -> Result<Vec<WebSearchHit>, FailureKind> {
    let Some(term) = stock_query_term(&query.keywords) else {
        return Ok(Vec::new());
    };
    let headers = [("User-Agent", APP_UA)];
    let (code, utf8_name) = match direct_tencent_code(&term) {
        Some(c) => {
            // Best-effort smartbox lookup for UTF-8 display name when budget allows.
            let name = if deadline.saturating_duration_since(Instant::now()) >= Duration::from_millis(1_100) {
                let encoded: String = form_urlencoded::byte_serialize(term.as_bytes()).collect();
                let sb_url = format!("https://smartbox.gtimg.cn/s3/?v=2&q={encoded}&t=all");
                fetch_fixed_get(&sb_url, &headers, deadline, 32 * 1024, false)
                    .await
                    .ok()
                    .and_then(|(s, _, b)| (s == 200).then_some(b))
                    .and_then(|b| parse_tencent_smartbox(&b))
                    .map(|(_, n)| n)
            } else {
                None
            };
            (c, name)
        }
        None => {
            let encoded: String = form_urlencoded::byte_serialize(term.as_bytes()).collect();
            let sb_url = format!("https://smartbox.gtimg.cn/s3/?v=2&q={encoded}&t=all");
            let (status, _, body) =
                fetch_fixed_get(&sb_url, &headers, deadline, 32 * 1024, false).await?;
            if status != 200 {
                return Err(FailureKind::SoftError);
            }
            let Some((sym, name)) = parse_tencent_smartbox(&body) else {
                return Ok(Vec::new());
            };
            (sym, Some(name))
        }
    };
    let qt_url = format!("https://qt.gtimg.cn/q={code}");
    let (status, _, body) = fetch_fixed_get(&qt_url, &headers, deadline, 32 * 1024, false).await?;
    if status != 200 {
        return Err(FailureKind::SoftError);
    }
    Ok(parse_tencent_quote(&body, &code, utf8_name.as_deref())
        .into_iter()
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_platform_targets_and_rejects_dot_segments() {
        assert_eq!(
            detect_platform_target(&Url::parse("https://github.com/rust-lang/rust").unwrap()),
            Some(PlatformTarget::GitHubRepo {
                owner: "rust-lang".into(),
                repo: "rust".into(),
            })
        );
        assert_eq!(
            detect_platform_target(&Url::parse("https://github.com/rust-lang/rust/pull/123").unwrap()),
            Some(PlatformTarget::GitHubIssue {
                owner: "rust-lang".into(),
                repo: "rust".into(),
                number: 123,
            })
        );
        assert!(detect_platform_target(&Url::parse("https://github.com/../secret").unwrap()).is_none());
        assert_eq!(
            detect_platform_target(&Url::parse("https://www.v2ex.com/t/1000").unwrap()),
            Some(PlatformTarget::V2exTopic { id: "1000".into() })
        );
        assert_eq!(
            detect_platform_target(&Url::parse("https://www.bilibili.com/video/BV1xx411c7mD/").unwrap()),
            Some(PlatformTarget::BilibiliVideo { bvid: "BV1xx411c7mD".into() })
        );
    }

    #[test]
    fn parses_github_v2ex_bilibili_reddit_and_tencent_quotes() {
        let gh = r#"{"items":[{"full_name":"rust-lang/rust","html_url":"https://github.com/rust-lang/rust","stargazers_count":100000,"language":"Rust","description":"Empowering everyone","pushed_at":"2026-12-20T00:00:00Z"}]}"#;
        let gh_hits = parse_github_search(gh, 5);
        assert_eq!(gh_hits[0].title, "rust-lang/rust");
        assert!(gh_hits[0].snippet.contains("★100000"));

        let v2 = r#"[{"id":1000,"title":"Hello V2EX","url":"https://www.v2ex.com/t/1000","replies":12,"node":{"title":"Python"},"content":"Nice thread","created":1766000000}]"#;
        let v2_hits = parse_v2ex_topics(v2, 5);
        assert_eq!(v2_hits[0].url, "https://www.v2ex.com/t/1000");
        assert!(v2_hits[0].snippet.contains("12 回复"));

        let bview = r#"{"code":0,"data":{"title":"Test Video","tname":"科技","duration":125,"pubdate":1766000000,"desc":"Full intro","owner":{"name":"UP"},"stat":{"view":1000,"like":88,"coin":20,"reply":5}}}"#;
        let bv = parse_bilibili_view(&Url::parse("https://www.bilibili.com/video/BV1xx411c7mD/").unwrap(), bview).unwrap();
        assert!(bv.snippet.contains("2:05"));
        assert!(bv.snippet.contains("Full intro"));

        let rd = r#"[{"data":{"children":[{"data":{"title":"Rust async","author":"alice","score":42,"num_comments":20,"selftext":"Post body","over_18":false,"created_utc":1766000000}}]}},{"data":{"children":[{"kind":"t1","data":{"author":"bob","score":15,"body":"Great writeup"}}]}}]"#;
        let rd_hit = parse_reddit_thread_json(&Url::parse("https://www.reddit.com/r/rust/comments/abc/test/").unwrap(), rd).unwrap();
        assert!(rd_hit.snippet.contains("Great writeup"));
        assert!(rd_hit.snippet.contains("仅展示前 1 条"));

        assert_eq!(stock_query_term("贵州茅台 股价 2026").as_deref(), Some("贵州茅台"));
        assert_eq!(stock_query_term("600519").as_deref(), Some("600519"));
        assert_eq!(stock_query_term("Rust programming"), None);
        assert_eq!(direct_tencent_code("600519"), Some("sh600519".into()));
        assert_eq!(direct_tencent_code("00700"), Some("hk00700".into()));
        assert_eq!(direct_tencent_code("$AAPL"), Some("usAAPL".into()));
        let sb = r#"v_hint="sh~600519~\u8d35\u5dde\u8305\u53f0~gzmt~GP-A^sz~000001~pinan~pa~GP-A";"#;
        assert_eq!(
            parse_tencent_smartbox(sb),
            Some(("sh600519".into(), "贵州茅台".into()))
        );
        let mut fields = vec!["0"; 40];
        fields[1] = "BAD_GBK";
        fields[2] = "600519";
        fields[3] = "1520.00";
        fields[4] = "1500.00";
        fields[5] = "1505.00";
        fields[30] = "20261225150000";
        fields[31] = "20.00";
        fields[32] = "1.33";
        fields[33] = "1525.00";
        fields[34] = "1499.00";
        let qt = format!("v_sh600519=\"{}\";", fields.join("~"));
        let quote = parse_tencent_quote(&qt, "sh600519", Some("贵州茅台")).unwrap();
        assert_eq!(quote.title, "贵州茅台 (SH600519) 实时参考股价");
        assert!(quote.snippet.contains("1520.00"));
        assert!(quote.snippet.contains("1.33%"));
        assert_eq!(quote.pub_date.as_deref(), Some("2026-12-25"));
    }
}
