//! Guest GraphQL channel for login-free X (Twitter) posts, threads, and X Articles (`muse-tan`):
//! - TweetResultByRestId, TweetDetail, ArticleByTweetId `content_state` reconstruction
//! - Guest token rotation and `routeChunkHrefs` `queryId` refresh
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::chat_time::MessageTime;
use serde_json::{json, Value};
use url::Url;

use super::transport::{
    fetch_fixed_get, fetch_fixed_post, BROWSER_UA, MAX_SEARCH_BODY_BYTES,
};
use super::x_channel::{valid_ascii_id, XReadMode};
use super::{decode_xml_entities, FailureKind, WebSearchHit};

// Public X Web app Bearer (documented public constant, not a user credential).
const PUBLIC_WEB_BEARER: &str = "Bearer AAAAAAAAAAAAAAAAAAAAANRILgAAAAAAnNwIzUejRCOuH5E6I8xnZz4puTs%3D1Zv7ttfk8LF81IUq16cHjhLTvJu4FA33AGWWjCpTnA";

const RID_RELAY_FLAGS: &[&str] = &[
    "__relay_internal__pv__xclientsfeaturesappviewerisloggedinrelayprovider",
    "__relay_internal__pv__replydownvoteenabledrelayprovider",
    "__relay_internal__pv__xclientsfeaturestweetcomponentspostctapostctafetchenabledrelayprovider",
    "__relay_internal__pv__xclientsfeaturestweetcomponentsgrokanalyzepostrelayprovider",
    "__relay_internal__pv__xclientsfeaturestranslationgroktranslatedpostenabledrelayprovider",
    "__relay_internal__pv__xclientsfeaturestranslationnoteautotranslationenabledrelayprovider",
    "__relay_internal__pv__brandpartnerlabelenabledrelayprovider",
    "__relay_internal__pv__brandpartnerreviewenabledrelayprovider",
    "__relay_internal__pv__xclientsfeaturestweetcomponentsmediavideochaptersfetchenabledrelayprovider",
    "__relay_internal__pv__composerv2enabledrelayprovider",
    "__relay_internal__pv__xclientsfeaturestweetliveeventpostcontextliveeventpostcontextenabledrelayprovider",
    "__relay_internal__pv__xclientsfeaturestweetsportspostcontextenabledrelayprovider",
];

const QUERY_REFRESH_COOLDOWN: Duration = Duration::from_secs(60);
const MAX_REFRESH_CHUNKS: usize = 12;
const MAX_GQL_PARENTS: usize = 15;
const MAX_GQL_DETAIL_CALLS: usize = 2;

struct XGuestState {
    guest_token: Option<String>,
    query_ids: HashMap<&'static str, String>,
    last_refresh: Option<Instant>,
}

impl Default for XGuestState {
    fn default() -> Self {
        let mut query_ids = HashMap::new();
        query_ids.insert("TweetResultByRestId", "crh53lQpIWmyLnuFHbQZBA".to_owned());
        query_ids.insert("TweetDetail", "iWMJEy_rWIJ0kgAUcIY2Og".to_owned());
        query_ids.insert("ArticleByTweetId", "cdlQRFp3jA0rkHZOQqZM7Q".to_owned());
        Self {
            guest_token: None,
            query_ids,
            last_refresh: None,
        }
    }
}

static GUEST_STATE: OnceLock<Mutex<XGuestState>> = OnceLock::new();

fn guest_state() -> &'static Mutex<XGuestState> {
    GUEST_STATE.get_or_init(|| Mutex::new(XGuestState::default()))
}

async fn get_guest_token(force: bool, deadline: Instant) -> Result<String, FailureKind> {
    if !force {
        let cached = guest_state()
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .guest_token
            .clone();
        if let Some(tok) = cached {
            return Ok(tok);
        }
    }
    let headers = [
        ("authorization", PUBLIC_WEB_BEARER),
        ("user-agent", BROWSER_UA),
    ];
    let (status, _, body) = fetch_fixed_post(
        "https://api.twitter.com/1.1/guest/activate.json",
        None,
        &headers,
        deadline,
        MAX_SEARCH_BODY_BYTES,
    )
    .await?;
    if status != 200 {
        return Err(if matches!(status, 403 | 429) {
            FailureKind::HardWall
        } else {
            FailureKind::SoftError
        });
    }
    let doc: Value = serde_json::from_str(&body).map_err(|_| FailureKind::SoftError)?;
    let token = doc["guest_token"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or(FailureKind::SoftError)?
        .to_owned();
    guest_state()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .guest_token = Some(token.clone());
    Ok(token)
}

fn extract_query_ids_from_js(js: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let needle = "params:{id:`";
    let mut rest = js;
    while let Some(pos) = rest.find(needle) {
        let after = &rest[pos + needle.len()..];
        let Some((id, tail)) = after.split_once("`,metadata:{},name:`") else {
            rest = after;
            continue;
        };
        let Some((name, end)) = tail.split_once("`,operationKind:`query`") else {
            rest = tail;
            continue;
        };
        if !id.is_empty() && !name.is_empty() {
            found.push((name.to_owned(), id.to_owned()));
        }
        rest = end;
    }
    found
}

fn extract_chunk_hrefs(html: &str) -> Vec<String> {
    let Some(pos) = html.find("routeChunkHrefs\":") else {
        return Vec::new();
    };
    let slice = &html[pos..html.floor_char_boundary(pos + 16_384)];
    let Some(end) = slice.find(']') else {
        return Vec::new();
    };
    let mut urls = Vec::new();
    let mut rest = &slice[..end];
    let prefix = "https://abs.twimg.com/";
    while let Some(p) = rest.find(prefix) {
        let after = &rest[p..];
        let len = after
            .find(|c: char| matches!(c, '"' | '\\' | ' ' | ',' | ']'))
            .unwrap_or(after.len());
        let candidate = &after[..len];
        if candidate.ends_with(".js") && !urls.contains(&candidate.to_owned()) {
            urls.push(candidate.to_owned());
            if urls.len() >= MAX_REFRESH_CHUNKS {
                break;
            }
        }
        rest = &after[len..];
    }
    urls
}

async fn refresh_query_ids(seed_id: &str, deadline: Instant) {
    let should_run = {
        let mut st = guest_state().lock().unwrap_or_else(|p| p.into_inner());
        let now = Instant::now();
        if st
            .last_refresh
            .is_some_and(|t| now.saturating_duration_since(t) < QUERY_REFRESH_COOLDOWN)
        {
            false
        } else {
            st.last_refresh = Some(now);
            true
        }
    };
    if !should_run {
        return;
    }
    let page_url = format!("https://x.com/x/status/{seed_id}");
    let Ok((200, _, html)) = fetch_fixed_get(
        &page_url,
        &[("user-agent", BROWSER_UA), ("accept", "text/html")],
        deadline,
        MAX_SEARCH_BODY_BYTES,
        false,
    )
    .await
    else {
        return;
    };
    let hrefs = extract_chunk_hrefs(&html);
    let mut updates = HashMap::new();
    for href in hrefs {
        if Instant::now() >= deadline {
            break;
        }
        if let Ok((200, _, js)) = fetch_fixed_get(
            &href,
            &[("user-agent", BROWSER_UA), ("accept", "application/javascript")],
            deadline,
            2 * MAX_SEARCH_BODY_BYTES,
            false,
        )
        .await
        {
            for (name, id) in extract_query_ids_from_js(&js) {
                if matches!(
                    name.as_str(),
                    "TweetResultByRestId" | "TweetDetail" | "ArticleByTweetId"
                ) {
                    updates.insert(name, id);
                }
            }
            if updates.len() >= 3 {
                break;
            }
        }
    }
    if !updates.is_empty() {
        let mut st = guest_state().lock().unwrap_or_else(|p| p.into_inner());
        for (name, id) in updates {
            if let Some(slot) = st.query_ids.get_mut(name.as_str()) {
                *slot = id;
            }
        }
    }
}

async fn gql_call(
    op: &'static str,
    variables: Value,
    seed_id: &str,
    deadline: Instant,
) -> Result<Value, FailureKind> {
    let mut guest = get_guest_token(false, deadline).await?;
    let mut qid = guest_state()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .query_ids
        .get(op)
        .cloned()
        .ok_or(FailureKind::SoftError)?;
    let run_once = |qid: String, guest: String| {
        let vars_json = serde_json::to_string(&variables).unwrap_or_else(|_| "{}".into());
        let mut url =
            Url::parse(&format!("https://x.com/i/api/graphql/{qid}/{op}")).expect("static gql url");
        url.query_pairs_mut()
            .append_pair("variables", &vars_json)
            .append_pair("features", "{}");
        async move {
            fetch_fixed_get(
                url.as_str(),
                &[
                    ("authorization", PUBLIC_WEB_BEARER),
                    ("x-guest-token", &guest),
                    ("user-agent", BROWSER_UA),
                    ("accept", "application/json"),
                ],
                deadline,
                2 * MAX_SEARCH_BODY_BYTES,
                false,
            )
            .await
        }
    };
    let (mut status, _, mut body) = run_once(qid.clone(), guest.clone()).await?;
    let mut doc: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
    let token_bad = status == 403
        || doc["errors"].as_array().is_some_and(|errs| {
            errs.iter()
                .any(|e| matches!(e["code"].as_i64(), Some(239 | 32)))
        });
    if token_bad {
        guest = get_guest_token(true, deadline).await?;
        let next = run_once(qid.clone(), guest.clone()).await?;
        status = next.0;
        body = next.2;
        doc = serde_json::from_str(&body).unwrap_or(Value::Null);
    }
    if matches!(status, 404 | 422) {
        refresh_query_ids(seed_id, deadline).await;
        let next_qid = guest_state()
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .query_ids
            .get(op)
            .cloned()
            .unwrap_or_else(|| qid.clone());
        if next_qid != qid {
            qid = next_qid;
            let next = run_once(qid, guest).await?;
            status = next.0;
            body = next.2;
            doc = serde_json::from_str(&body).unwrap_or(Value::Null);
        }
    }
    if status != 200 || !doc.is_object() {
        return Err(if status == 429 {
            FailureKind::HardWall
        } else {
            FailureKind::SoftError
        });
    }
    Ok(doc)
}

fn rid_variables(rest_id: &str) -> Value {
    let mut map = serde_json::Map::new();
    map.insert("restId".into(), json!(rest_id));
    map.insert("withFocalTweet".into(), json!(false));
    for flag in RID_RELAY_FLAGS {
        map.insert((*flag).into(), json!(false));
    }
    Value::Object(map)
}

fn detail_variables(focal_id: &str) -> Value {
    let mut map = serde_json::Map::new();
    map.insert("focalTweetId".into(), json!(focal_id));
    map.insert("rankingMode".into(), json!("Relevance"));
    map.insert("referrer".into(), json!("tweet"));
    map.insert("withRuxInjections".into(), json!(false));
    map.insert("withFocalTweet".into(), json!(true));
    map.insert(RID_RELAY_FLAGS[0].into(), json!(false));
    map.insert(
        "__relay_internal__pv__xclientsfeaturestweetcomponentssupplementaryframeenabledrelayprovider"
            .into(),
        json!(false),
    );
    for flag in &RID_RELAY_FLAGS[1..] {
        map.insert((*flag).into(), json!(false));
    }
    map.insert(
        "__relay_internal__pv__timelineuserbioautotranslationrelayprovider".into(),
        json!(false),
    );
    Value::Object(map)
}

#[derive(Clone, Debug)]
struct GqlTweet {
    id: String,
    author: String,
    created_at: Option<String>,
    favs: Option<u64>,
    reply_count: Option<u64>,
    text: String,
    parent: Option<String>,
    is_article: bool,
    links: Vec<(String, String)>,
}

enum ParsedGql {
    Tweet(GqlTweet),
    Unavailable(String),
}

fn expand_tco_single_pass(text: &str, links: &[(String, String)]) -> String {
    if links.is_empty() || !text.contains("https://t.co/") {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        if let Some(rel) = text[i..].find("https://t.co/") {
            let start = i + rel;
            out.push_str(&text[i..start]);
            let end_rel = text[start + 13..]
                .find(|c: char| !c.is_ascii_alphanumeric())
                .unwrap_or(text.len() - (start + 13));
            let token = &text[start..start + 13 + end_rel];
            if let Some((_, expanded)) = links.iter().find(|(tco, _)| tco == token) {
                out.push_str(expanded);
            } else {
                out.push_str(token);
            }
            i = start + 13 + end_rel;
        } else {
            out.push_str(&text[i..]);
            break;
        }
    }
    out
}

pub(super) fn parse_gql_article_body(article: &Value) -> Option<String> {
    let blocks = article["content_state"]["blocks"].as_array()?;
    let mut entities: HashMap<String, &Value> = HashMap::new();
    for entry in article["content_state"]["entity_map"]
        .as_array()
        .into_iter()
        .flatten()
    {
        if let Some(k) = entry["key"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| entry["key"].as_i64().map(|n| n.to_string()))
        {
            entities.insert(k, &entry["value"]);
        }
    }
    let mut parts = Vec::new();
    for b in blocks {
        let btype = b["type"].as_str().unwrap_or("unstyled");
        let text = b["text"].as_str().unwrap_or_default();
        if btype == "atomic" {
            for rng in b["entity_ranges"].as_array().into_iter().flatten() {
                let key = rng["key"]
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| rng["key"].as_i64().map(|n| n.to_string()));
                if let Some(md) = key
                    .and_then(|k| entities.get(&k))
                    .and_then(|e| e["data"]["markdown"].as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    parts.push(md.to_owned());
                }
            }
            continue;
        }
        if text.trim().is_empty() {
            continue;
        }
        if btype.starts_with("header") {
            parts.push(format!("## {text}"));
        } else if btype == "unordered-list-item" {
            parts.push(format!("- {text}"));
        } else if btype == "blockquote" {
            parts.push(format!("> {text}"));
        } else {
            parts.push(text.to_owned());
        }
    }
    (!parts.is_empty()).then(|| parts.join("\n\n"))
}

fn parse_gql_result(raw: &Value, id_hint: Option<&str>) -> ParsedGql {
    let mut obj = raw;
    for _ in 0..6 {
        let tn = obj["__typename"].as_str().unwrap_or_default();
        if matches!(tn, "TweetWithVisibilityResults" | "TweetPreviewDisplay") {
            if let Some(next) = obj.get("tweet").filter(|v| v.is_object()) {
                obj = next;
                continue;
            }
        }
        break;
    }
    match obj["__typename"].as_str().unwrap_or_default() {
        "TweetUnavailable" => {
            let reason = match obj["unavailable_reason"].as_str().unwrap_or_default() {
                "Protected" => "受保护账号，无法公开读取",
                "Suspended" => "账号已封禁",
                "NsfwLoggedOut" => "敏感内容，需登录查看",
                "NsfwViewerHasNoStatedAge" | "NsfwViewerIsUnderage" => "受年龄限制",
                "ExclusiveTweet" | "PremiumTweet" => "仅限订阅者可见",
                "Blocked" => "访问受限",
                other if !other.is_empty() => other,
                _ => "不可用（可能已删除或不存在）",
            };
            return ParsedGql::Unavailable(reason.to_owned());
        }
        "TweetTombstone" => {
            let text = obj["tombstone"]["text"]["text"]
                .as_str()
                .unwrap_or_default();
            let reason = if text.to_ascii_lowercase().contains("age-restricted") {
                "受年龄限制".to_owned()
            } else if !text.is_empty() {
                decode_xml_entities(text)
            } else {
                "不可用（可能已删除或不存在）".to_owned()
            };
            return ParsedGql::Unavailable(reason);
        }
        _ => {}
    }
    let id = obj["rest_id"]
        .as_str()
        .or(id_hint)
        .and_then(valid_ascii_id)
        .map(str::to_owned);
    let Some(id) = id else {
        return ParsedGql::Unavailable("不可用（缺少有效 ID）".to_owned());
    };
    let user = &obj["core"]["user_results"]["result"];
    let author = user["core"]["screen_name"]
        .as_str()
        .or_else(|| user["legacy"]["screen_name"].as_str())
        .unwrap_or("?")
        .to_owned();
    let note = &obj["note_tweet"]["note_tweet_results"]["result"];
    let raw_text = note["text"]
        .as_str()
        .or_else(|| obj["details"]["full_text"].as_str())
        .or_else(|| obj["legacy"]["full_text"].as_str())
        .unwrap_or_default();
    let mut links = Vec::new();
    for arr in [
        obj["url_entities"].as_array(),
        note["entity_set"]["urls"].as_array(),
        obj["legacy"]["entities"]["urls"].as_array(),
    ] {
        for item in arr.into_iter().flatten() {
            if let (Some(tco), Some(exp)) = (item["url"].as_str(), item["expanded_url"].as_str()) {
                if tco.starts_with("https://t.co/") && !exp.is_empty() {
                    links.push((tco.to_owned(), exp.to_owned()));
                }
            }
        }
    }
    let text = expand_tco_single_pass(&decode_xml_entities(raw_text), &links);
    let created_at = obj["details"]["created_at_ms"]
        .as_i64()
        .and_then(MessageTime::from_timestamp_millis)
        .map(|dt| dt.date_naive().to_string());
    let parent = obj["reply_to_results"]["rest_id"]
        .as_str()
        .or_else(|| obj["legacy"]["in_reply_to_status_id_str"].as_str())
        .and_then(valid_ascii_id)
        .map(str::to_owned);
    let is_article = obj["article"]["article_results"]["result"].is_object();
    if author == "?" && text.trim().is_empty() && !is_article {
        return ParsedGql::Unavailable("不可用（可能已删除或不存在）".to_owned());
    }
    ParsedGql::Tweet(GqlTweet {
        id,
        author,
        created_at,
        favs: obj["counts"]["favorite_count"].as_u64(),
        reply_count: obj["counts"]["reply_count"].as_u64(),
        text,
        parent,
        is_article,
        links,
    })
}

fn parse_gql_detail_entries(doc: &Value) -> Vec<GqlTweet> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |raw: &Value| {
        if let ParsedGql::Tweet(tw) = parse_gql_result(raw, None) {
            if seen.insert(tw.id.clone()) {
                out.push(tw);
            }
        }
    };
    let tcv = &doc["data"]["threaded_conversation_with_injections_v2"];
    for ins in tcv["instructions"].as_array().into_iter().flatten() {
        for entry in ins["entries"].as_array().into_iter().flatten() {
            let content = &entry["content"];
            match content["__typename"].as_str().unwrap_or_default() {
                "TimelineTimelineItem" => {
                    push(&content["itemContent"]["tweet_results"]["result"]);
                }
                "TimelineTimelineModule" => {
                    for item in content["items"].as_array().into_iter().flatten() {
                        push(&item["item"]["itemContent"]["tweet_results"]["result"]);
                    }
                }
                _ => {}
            }
        }
    }
    out
}

pub(super) async fn read_guest_graphql(
    url: &Url,
    start_id: &str,
    mode: XReadMode,
    deadline: Instant,
) -> Result<WebSearchHit, FailureKind> {
    let rid = gql_call("TweetResultByRestId", rid_variables(start_id), start_id, deadline).await?;
    let container = &rid["data"]["tweet_result_by_rest_id"];
    let first = match parse_gql_result(&container["result"], Some(start_id)) {
        ParsedGql::Tweet(tw) => tw,
        ParsedGql::Unavailable(reason) => {
            return Ok(WebSearchHit {
                title: "X 帖子无法公开读取".to_owned(),
                snippet: format!("该 X 帖子无法通过免登录公开通道读取（原因：{reason}）。请如实说明，不要猜测帖子内容。"),
                url: url.to_string(),
                pub_date: None,
                source: "x_graphql",
            });
        }
    };
    let mut chain = vec![first];
    let mut notes = Vec::new();
    let mut replies = Vec::new();

    if matches!(mode, XReadMode::Auto | XReadMode::Thread) {
        let mut cur_parent = chain[0].parent.clone();
        let mut seen = HashSet::from([chain[0].id.clone()]);
        while let Some(pid) = cur_parent.take() {
            if chain.len() >= MAX_GQL_PARENTS
                || Instant::now() >= deadline
                || !seen.insert(pid.clone())
            {
                break;
            }
            match gql_call("TweetResultByRestId", rid_variables(&pid), start_id, deadline).await {
                Ok(doc) => match parse_gql_result(&doc["data"]["tweet_result_by_rest_id"]["result"], Some(&pid)) {
                    ParsedGql::Tweet(parent_tw) => {
                        cur_parent = parent_tw.parent.clone();
                        chain.push(parent_tw);
                    }
                    ParsedGql::Unavailable(reason) => {
                        notes.push(format!("父帖 {pid} 不可用（{reason}）"));
                    }
                },
                Err(_) => break,
            }
        }
        chain.sort_by_key(|tw| (tw.id.len(), tw.id.clone()));
    }

    let root_author = chain[0].author.clone();
    let mut detail_calls = 0;
    if matches!(mode, XReadMode::Auto | XReadMode::Thread | XReadMode::Comments) {
        let mut focus_ids = vec![start_id.to_owned()];
        if let Some(last_id) = chain.last().map(|t| t.id.clone()) {
            if last_id != start_id {
                focus_ids.push(last_id);
            }
        }
        let mut seen: HashSet<String> = chain.iter().map(|t| t.id.clone()).collect();
        for fid in focus_ids {
            if detail_calls >= MAX_GQL_DETAIL_CALLS || Instant::now() >= deadline {
                break;
            }
            detail_calls += 1;
            if let Ok(detail) = gql_call("TweetDetail", detail_variables(&fid), start_id, deadline).await {
                for tw in parse_gql_detail_entries(&detail) {
                    if !seen.insert(tw.id.clone()) {
                        continue;
                    }
                    if tw.author == root_author {
                        chain.push(tw);
                    } else {
                        replies.push(tw);
                    }
                }
            }
        }
        chain.sort_by_key(|tw| (tw.id.len(), tw.id.clone()));
    }

    // Complete X Article body via ArticleByTweetId when present.
    for tw in chain.iter_mut().take(2) {
        if !tw.is_article || Instant::now() >= deadline {
            continue;
        }
        if let Ok(art_doc) = gql_call("ArticleByTweetId", json!({"restId": tw.id}), start_id, deadline).await {
            let mut art_obj = &art_doc["data"]["tweet_result_by_rest_id"]["result"];
            for _ in 0..6 {
                if matches!(
                    art_obj["__typename"].as_str(),
                    Some("TweetWithVisibilityResults" | "TweetPreviewDisplay")
                ) {
                    if let Some(next) = art_obj.get("tweet").filter(|v| v.is_object()) {
                        art_obj = next;
                        continue;
                    }
                }
                break;
            }
            let art = &art_obj["article"]["article_results"]["result"];
            if let Some(body) = parse_gql_article_body(art)
                .or_else(|| art["plain_text"].as_str().map(str::to_owned))
            {
                let title = art["title"].as_str().unwrap_or_default();
                let full = if !title.is_empty() && !body.contains(title) {
                    format!("# {title}\n\n{body}")
                } else {
                    body
                };
                tw.text = expand_tco_single_pass(&full, &tw.links);
            } else {
                notes.push("X Article 正文未能完整获取".to_owned());
            }
        }
    }

    let mut parts = Vec::new();
    for (i, tw) in chain.iter().enumerate() {
        let mut head = format!("{}. @{}", i + 1, tw.author);
        if let Some(d) = &tw.created_at {
            head.push_str(&format!(" ({d})"));
        }
        if let Some(f) = tw.favs {
            head.push_str(&format!(" · ♥{f}"));
        }
        parts.push(format!("{head}\n{}", tw.text.trim()));
    }
    if !replies.is_empty() {
        parts.push("--- 他人回复摘录 ---".to_owned());
        let shown = replies.len().min(8);
        for r in replies.iter().take(shown) {
            parts.push(format!("@{}: {}", r.author, r.text.trim()));
        }
        if let Some(expected) = chain.iter().filter_map(|t| t.reply_count).max() {
            if expected > replies.len() as u64 {
                notes.push(format!("回复枚举不完整：原帖标注 {expected} 条回复，当前仅获取到 {} 条", replies.len()));
            }
        }
    }
    if !notes.is_empty() {
        parts.push(format!("[完整度说明：{}]", notes.join("；")));
    }
    Ok(WebSearchHit {
        title: format!("@{root_author} 的 X 帖子（{} 条）", chain.len()),
        snippet: parts.join("\n\n"),
        url: url.to_string(),
        pub_date: chain[0].created_at.clone(),
        source: "x_graphql",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rebuilds_article_code_blocks() {
        let article = json!({
            "content_state": {
                "blocks": [
                    {"type": "header-two", "text": "Intro"},
                    {"type": "unstyled", "text": "Example:"},
                    {"type": "atomic", "entity_ranges": [{"key": 0}]}
                ],
                "entity_map": [
                    {"key": "0", "value": {"data": {"markdown": "```rust\nfn main() {}\n```"}}}
                ]
            }
        });
        let body = parse_gql_article_body(&article).unwrap();
        assert!(body.contains("## Intro"));
        assert!(body.contains("```rust\nfn main() {}\n```"));
    }

    #[test]
    fn classifies_unavailable_gql_posts_and_expands_tco_single_pass() {
        let prot = json!({"__typename": "TweetUnavailable", "unavailable_reason": "Protected"});
        let ParsedGql::Unavailable(reason) = parse_gql_result(&prot, Some("123456")) else {
            panic!("expected unavailable");
        };
        assert!(reason.contains("受保护"));

        let tomb = json!({"__typename": "TweetTombstone", "tombstone": {"text": {"text": "This post is age-restricted."}}});
        let ParsedGql::Unavailable(age_reason) = parse_gql_result(&tomb, Some("123456")) else {
            panic!("expected unavailable");
        };
        assert!(age_reason.contains("年龄限制"));

        let links = vec![
            ("https://t.co/abc".into(), "https://example.org/?next=https://t.co/def".into()),
            ("https://t.co/def".into(), "https://bad.example/loop".into()),
        ];
        assert_eq!(
            expand_tco_single_pass("See https://t.co/abc now", &links),
            "See https://example.org/?next=https://t.co/def now"
        );
    }

    #[test]
    fn extracts_query_ids() {
        let js = r#"e.exports={params:{id:`NewId_123`,metadata:{},name:`TweetDetail`,operationKind:`query`}}"#;
        assert_eq!(
            extract_query_ids_from_js(js),
            vec![("TweetDetail".to_owned(), "NewId_123".to_owned())]
        );
    }
}
