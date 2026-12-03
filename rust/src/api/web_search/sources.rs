use chrono::{DateTime, NaiveDate};
use serde_json::Value;
use url::Url;

use super::{
    clean_snippet, contains_cjk, extract_xml_tag,
    fetch_bounded_text, fetch_text, is_domain, is_public_https, news_terms, FailureKind, Instant,
    SearchEngine, SearchQuery, WebSearchHit, APP_UA, MAX_SEARCH_BODY_BYTES,
};

const MOE_HOST: &str = "zh.moegirl.org.cn";

pub(super) fn wiki_subject(query: &SearchQuery) -> &str {
    let title = query.exact_subject.as_deref().unwrap_or(&query.keywords).trim();
    let title = title.trim_start_matches("萌娘百科").trim_end_matches("萌娘百科");
    let title = ["wikipedia", "维基百科"].into_iter().fold(title, |title, name| {
        if title.get(..name.len()).is_some_and(|prefix| prefix.eq_ignore_ascii_case(name)) {
            &title[name.len()..]
        } else {
            title
        }
    });
    title.trim_matches(|ch: char| ch.is_whitespace() || matches!(ch, ':' | '：'))
}

pub(super) fn moe_requested(query: &SearchQuery) -> bool {
    query.keywords.contains("萌娘百科")
}

pub(super) fn wikipedia_requested(query: &SearchQuery) -> bool {
    query.keywords.starts_with("维基百科") || query.keywords.get(..9).is_some_and(|word| word.eq_ignore_ascii_case("wikipedia"))
}

pub(super) fn reddit_requested(keywords: &str) -> bool {
    keywords.split(|ch: char| !ch.is_ascii_alphanumeric()).any(|word| word.eq_ignore_ascii_case("reddit"))
}

pub(super) fn reddit_terms(keywords: &str) -> String {
    keywords
        .split_whitespace()
        .filter(|word| !word.eq_ignore_ascii_case("reddit"))
        .collect::<Vec<_>>()
        .join(" ")
}

pub(super) fn is_reddit_thread(url: &Url) -> bool {
    if !is_public_https(url) || !url.host_str().is_some_and(|host| is_domain(host, "reddit.com")) {
        return false;
    }
    let Some(mut path) = url.path_segments() else { return false };
    matches!(
        (path.next(), path.next(), path.next(), path.next()),
        (Some("r"), Some(community), Some("comments"), Some(id))
            if !community.is_empty() && !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric())
    )
}

fn path_url(origin: &str, parts: &[&str]) -> Url {
    let mut url = Url::parse(origin).expect("fixed search origin");
    url.path_segments_mut().expect("hierarchical origin").pop_if_empty().extend(parts);
    url
}

pub(super) fn registry_query(keywords: &str) -> Option<(SearchEngine, &str)> {
    use SearchEngine::*;
    let lower = keywords.to_ascii_lowercase();
    if !["version", "latest", "stable", "release", "版本", "发布", "changelog", "更新", "最新版"]
        .iter().any(|marker| lower.contains(marker))
    {
        return None;
    }
    let words: Vec<_> = keywords.split(|ch: char| {
        ch.is_whitespace() || matches!(ch, '(' | ')' | '（' | '）' | ',' | '，' | '"' | '“' | '”' | '、' | '：' | '?')
    }).filter(|word| !word.is_empty()).collect();
    fn project_word(word: &str) -> &str {
        let word = word.trim_matches(['.', ':', '\x60', '\'', '。', '/']);
        let end = word.find(|ch: char| !ch.is_ascii()).unwrap_or(word.len());
        &word[..end]
    }
    if let Some(repo) = words.iter().find_map(|word| {
        let word = word.trim_end_matches(['.', '?', '。', '!']);
        if let Some(rest) = word.strip_prefix("https://github.com/") {
            let (owner, tail) = rest.split_once('/')?;
            let end = owner.len() + 1 + tail.find('/').unwrap_or(tail.len());
            return valid_repo(&rest[..end]).then_some(&rest[..end]);
        }
        lower.contains("github").then(|| project_word(word)).filter(|word| valid_repo(word))
    }) {
        return Some((GitHubReleases, repo));
    }
    for (marker, engine) in [("pypi", PyPi), ("npm", Npm), ("crates.io", CratesIo)] {
        let Some(position) = words.iter().position(|word| {
            word.get(..marker.len()).is_some_and(|prefix| prefix.eq_ignore_ascii_case(marker))
                && word.as_bytes().get(marker.len()).is_none_or(|ch| !ch.is_ascii_alphanumeric())
        }) else { continue };
        for word in words.iter().skip(position + 1).chain(words[..position].iter().rev()) {
            let name = project_word(word);
            if valid_package(name, engine) && ![
                "latest", "current", "version", "versions", "release", "releases", "package",
                "stable", "the", "what", "is", "on", "for", "of", "in", "and", "at", "from",
                "published", "find", "check", "get", "update", "search",
            ].iter().any(|stop| name.eq_ignore_ascii_case(stop)) {
                return Some((engine, name));
            }
        }
    }
    None
}

fn slug(text: &str) -> bool {
    !text.is_empty() && text.len() <= 100 && !matches!(text, "." | "..")
        && text.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_')
        && text.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

fn valid_repo(text: &str) -> bool {
    text.split_once('/').is_some_and(|(owner, repo)| slug(owner) && slug(repo))
}

fn valid_package(text: &str, engine: SearchEngine) -> bool {
    if let Some(scoped) = text.strip_prefix('@') {
        return engine == SearchEngine::Npm && valid_repo(scoped);
    }
    slug(text) && text.bytes().any(|ch| ch.is_ascii_alphabetic())
}

const CURRENCIES: &[(&str, &str)] = &[
    ("USD", "美元"),
    ("JPY", "日元"),
    ("CNY", "人民币"),
    ("EUR", "欧元"),
    ("GBP", "英镑"),
    ("HKD", "港元"),
    ("TWD", "台币"),
    ("KRW", "韩元"),
    ("AUD", "澳元"),
    ("CAD", "加元"),
    ("CHF", "瑞郎"),
    ("SGD", "新加坡元"),
    ("INR", "印度卢比"),
    ("NZD", "纽元"),
    ("THB", "泰铢"),
    ("MYR", "马币"),
    ("IDR", "印尼盾"),
    ("PHP", "菲律宾比索"),
    ("VND", "越南盾"),
    ("BRL", "巴西雷亚尔"),
];

pub(crate) fn currency_code(text: &str) -> Option<&'static str> {
    CURRENCIES
        .iter()
        .find_map(|&(code, name)| (text.eq_ignore_ascii_case(code) || text == name).then_some(code))
}

pub(super) fn currency_pair(text: &str) -> Option<(&'static str, &'static str)> {
    if !text.contains("汇率") && !text.to_ascii_lowercase().contains("exchange rate") {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    let mut found = Vec::new();
    for &(code, name) in CURRENCIES {
        let matched = lower.match_indices(code.to_ascii_lowercase().as_str()).find_map(|(index, word)| {
            let tail = index + word.len();
            ((index == 0 || !lower.as_bytes()[index - 1].is_ascii_alphanumeric())
                && (tail == lower.len() || !lower.as_bytes()[tail].is_ascii_alphanumeric())).then_some(index)
        }).or_else(|| text.find(name));
        if let Some(position) = matched {
            found.push((position, code));
        }
    }
    found.sort_unstable();
    match found.as_slice() {
        [(_, from), (_, to)] => Some((*from, *to)),
        _ => None,
    }
}

pub(super) async fn search(
    engine: SearchEngine,
    query: &SearchQuery,
    deadline: Instant,
    limit: usize,
) -> Result<Vec<WebSearchHit>, FailureKind> {
    use SearchEngine::*;
    let keywords = &query.keywords;
    match engine {
        MoeWiki => {
            let title = wiki_subject(query);
            if title.chars().count() > 36 || title.is_empty() {
                return Ok(Vec::new());
            }
            let url = |parameters: &[(&str, &str)]| {
                let mut url = path_url("https://zh.moegirl.org.cn", &["api.php"]);
                url.query_pairs_mut().extend_pairs(parameters);
                url
            };
            let extract = url(&[
                ("action", "query"), ("titles", title), ("redirects", "1"),
                ("prop", "extracts"), ("exintro", "1"), ("explaintext", "1"),
                ("exchars", "460"), ("format", "json"),
            ]);
            let body = fetch_bounded_text(extract.as_str(), APP_UA, deadline).await?;
            let data: Value = serde_json::from_str(&body).unwrap_or_default();
            let hits: Vec<_> = data["query"]["pages"].as_object().into_iter()
                .flat_map(|pages| pages.values())
                .filter_map(|page| {
                    if page["ns"].as_u64()? != 0 { return None; }
                    let text = page["extract"].as_str()?;
                    if text.trim().is_empty() { return None; }
                    let title = page["title"].as_str()?;
                    let page_url = path_url("https://zh.moegirl.org.cn", &[&title.replace(' ', "_")]);
                    hit(title, text, page_url.into(), None, "moe_wiki")
                }).collect();
            if !hits.is_empty() { return Ok(hits); }
            let suggest = url(&[
                ("action", "opensearch"), ("search", title), ("limit", "4"), ("namespace", "0"),
                ("format", "json"),
            ]);
            let body = fetch_bounded_text(suggest.as_str(), APP_UA, deadline).await?;
            parse_moe_opensearch(&body)
        }
        WikipediaSummary => {
            let title = wiki_subject(query);
            if title.chars().count() > 64 || title.is_empty() {
                return Ok(Vec::new());
            }
            let host = if contains_cjk(title) { "zh.wikipedia.org" } else { "en.wikipedia.org" };
            let url = path_url(&format!("https://{host}"), &["api", "rest_v1", "page", "summary", &title.replace(' ', "_")]);
            let body = fetch_bounded_text(url.as_str(), APP_UA, deadline).await?;
            Ok(parse_wiki_summary(&body, host).into_iter().collect())
        }
        GitHubReleases | PyPi | Npm | CratesIo => {
            let Some((_, name)) = registry_query(keywords).filter(|(source, _)| *source == engine) else {
                return Ok(Vec::new());
            };
            let mut url = match engine {
                GitHubReleases => {
                    let (owner, repo) = name.split_once('/').expect("validated repository");
                    path_url("https://github.com", &[owner, repo, "releases.atom"])
                }
                PyPi => path_url("https://pypi.org", &["pypi", name, "json"]),
                Npm => path_url("https://registry.npmjs.org", &[name, "latest"]),
                CratesIo => path_url("https://crates.io", &["api", "v1", "crates", name]),
                _ => unreachable!(),
            };
            if engine == CratesIo {
                url.query_pairs_mut().append_pair("include", "versions");
            }
            let body = fetch_text(url.as_str(), APP_UA, deadline, 3 * MAX_SEARCH_BODY_BYTES, false).await?;
            if engine == GitHubReleases {
                Ok(parse_releases(&body, name, limit))
            } else {
                Ok(parse_registry(&body, engine, name).into_iter().collect())
            }
        }
        Frankfurter => {
            let Some((from, to)) = currency_pair(keywords) else { return Ok(Vec::new()) };
            let mut url = path_url("https://api.frankfurter.dev", &["v1", "latest"]);
            url.query_pairs_mut().extend_pairs([("base", from), ("symbols", to)]);
            let body = fetch_bounded_text(url.as_str(), APP_UA, deadline).await?;
            Ok(parse_fx(&body, url, from, to).into_iter().collect())
        }
        Gdelt => {
            let mut url = path_url("https://api.gdeltproject.org", &["api", "v2", "doc", "doc"]);
            url.query_pairs_mut().extend_pairs([
                ("query", news_terms(keywords).as_str()), ("mode", "artlist"), ("maxrecords", "15"),
                ("format", "json"), ("timespan", "14d"), ("sort", "hybridrel"),
            ]);
            let body = fetch_bounded_text(url.as_str(), APP_UA, deadline).await?;
            Ok(parse_gdelt(&body, limit))
        }
        Reddit => {
            let mut url = path_url("https://www.reddit.com", &["search.json"]);
            url.query_pairs_mut().extend_pairs([
                ("q", reddit_terms(keywords).as_str()), ("limit", "10"), ("sort", "relevance"),
                ("t", "month"), ("raw_json", "1"),
            ]);
            let body = fetch_bounded_text(url.as_str(), APP_UA, deadline).await?;
            Ok(parse_reddit(&body, limit))
        }
        _ => unreachable!("ordinary search engine"),
    }
}

fn parse_moe_opensearch(body: &str) -> Result<Vec<WebSearchHit>, FailureKind> {
    let data: Value = serde_json::from_str(body).unwrap_or_default();
    if data["error"]["code"].as_str() == Some("action-notallowed") {
        return Err(FailureKind::HardWall);
    }
    let lists = |index| data.get(index).and_then(Value::as_array);
    let (Some(titles), Some(snippets), Some(links)) = (lists(1), lists(2), lists(3)) else {
        return Ok(Vec::new());
    };
    Ok(titles.iter().zip(snippets).zip(links).filter_map(|((title, snippet), link)| {
        let url = Url::parse(link.as_str()?).ok()?;
        if !is_public_https(&url) || url.host_str() != Some(MOE_HOST) {
            return None;
        }
        hit(title.as_str()?, snippet.as_str().unwrap_or_default(), url.into(), None, "moe_wiki")
    }).collect())
}

fn parse_wiki_summary(body: &str, host: &str) -> Option<WebSearchHit> {
    let data: Value = serde_json::from_str(body).ok()?;
    if data["type"].as_str()? != "standard" {
        return None;
    }
    let url = Url::parse(data["content_urls"]["desktop"]["page"].as_str()?).ok()?;
    if !is_public_https(&url) || url.host_str() != Some(host) {
        return None;
    }
    hit(data["title"].as_str()?, data["extract"].as_str()?, url.into(), None, "wikipedia_summary")
}

fn parse_releases(body: &str, repo: &str, limit: usize) -> Vec<WebSearchHit> {
    let path = format!("/{repo}/releases/tag/");
    body.split("<entry>").skip(1).filter_map(|entry| {
        let entry = entry.split_once("</entry>")?.0;
        let alternate = entry.split("<link ").skip(1).filter_map(|tag| {
            let tag = tag.split_once('>')?.0;
            super::extract_attr(tag, "href")
        }).find_map(|href| {
            let url = Url::parse(&href).ok()?;
            (is_public_https(&url) && url.host_str() == Some("github.com") && url.path().starts_with(&path)).then_some(url)
        })?;
        let tag = alternate.path_segments()?.next_back()?;
        let title = format!("{repo} {tag} · {}", clean_snippet(extract_xml_tag(entry, "title")?, 72));
        let summary = clean_snippet(extract_xml_tag(entry, "content").unwrap_or_default(), 300);
        let summary = if summary.is_empty() { format!("GitHub Releases tag {tag}") } else { summary };
        let date = extract_xml_tag(entry, "updated").and_then(rfc3339_day);
        hit(&title, &summary, alternate.into(), date, "github_releases")
    }).take(limit).collect()
}

fn parse_registry(body: &str, engine: SearchEngine, name: &str) -> Option<WebSearchHit> {
    use SearchEngine::*;
    let data: Value = serde_json::from_str(body).ok()?;
    let (package, version, description, url, date, source) = match engine {
        PyPi => {
            let info = &data["info"];
            let version = info["version"].as_str()?;
            let files = data["urls"].as_array()?;
            let date = files.iter().filter(|file| file["yanked"].as_bool() == Some(false))
                .filter_map(|file| file["upload_time_iso_8601"].as_str().and_then(rfc3339_day)).min()?;
            (info["name"].as_str()?, version, info["summary"].as_str().unwrap_or_default(),
                path_url("https://pypi.org", &["project", name, version]), Some(date), "pypi")
        }
        Npm => {
            let version = data["version"].as_str()?;
            (data["name"].as_str()?, version, data["description"].as_str().unwrap_or_default(),
                path_url("https://www.npmjs.com", &["package", name, "v", version]), None, "npm")
        }
        CratesIo => {
            let package = &data["crate"];
            let stable = package["max_stable_version"].as_str().or_else(|| package["newest_version"].as_str())?;
            let confirmed = data["versions"].as_array()?.iter().find(|row| {
                row["num"].as_str() == Some(stable) && row["yanked"].as_bool() == Some(false)
            })?;
            (package["name"].as_str()?, stable, package["description"].as_str().unwrap_or_default(),
                path_url("https://crates.io", &["crates", name, stable]),
                confirmed["created_at"].as_str().and_then(rfc3339_day), "crates_io")
        }
        _ => return None,
    };
    let canonical = |value: &str| value.to_ascii_lowercase().replace(['_', '.'], "-");
    if canonical(name) != canonical(package)
        || version.is_empty() || version.len() > 100
        || !version.bytes().all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'.' | b'-' | b'+' | b'!' | b'_'))
    {
        return None;
    }
    hit(&format!("{package} {version}"), &format!("{source} · {package} {version}. {description}"),
        url.into(), date, source)
}

fn parse_fx(body: &str, url: Url, from: &str, to: &str) -> Option<WebSearchHit> {
    let data: Value = serde_json::from_str(body).ok()?;
    let day = data["date"].as_str()?;
    let date = NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()?.to_string();
    let rate = data["rates"][to].as_f64()?;
    if data["base"].as_str()? != from || data["amount"].as_f64()? != 1.0 || !rate.is_finite() || rate <= 0.0 {
        return None;
    }
    hit(&format!("{from}/{to} 汇率 · exchange rate"),
        &format!("Frankfurter daily reference rate, {day}: 1 {from} = {rate} {to}."),
        url.into(), Some(date), "frankfurter")
}

fn parse_gdelt(body: &str, limit: usize) -> Vec<WebSearchHit> {
    let data: Value = serde_json::from_str(body).unwrap_or_default();
    data["articles"].as_array().into_iter().flatten().filter_map(|item| {
        let seen = item["seendate"].as_str().and_then(|date| {
            NaiveDate::parse_from_str(date.get(..8)?, "%Y%m%d").ok().map(|day| day.to_string())
        });
        let snippet = seen.map_or_else(String::new, |day| format!("GDELT indexed this article on {day}."));
        hit(item["title"].as_str()?, &snippet, item["url"].as_str()?.into(), None, "gdelt")
    }).take(limit).collect()
}

fn parse_reddit(body: &str, limit: usize) -> Vec<WebSearchHit> {
    let data: Value = serde_json::from_str(body).unwrap_or_default();
    data["data"]["children"].as_array().into_iter().flatten().filter_map(|item| {
        let item = &item["data"];
        if item["over_18"].as_bool() != Some(false) {
            return None;
        }
        let link = item["permalink"].as_str()?;
        if !link.starts_with("/r/") {
            return None;
        }
        let date = item["created_utc"].as_f64().and_then(|seconds| DateTime::from_timestamp(seconds as i64, 0))
            .map(|time| time.date_naive().to_string());
        hit(item["title"].as_str()?, item["selftext"].as_str().unwrap_or_default(),
            format!("https://www.reddit.com{link}"), date, "reddit")
    }).take(limit).collect()
}

fn rfc3339_day(value: &str) -> Option<String> {
    DateTime::parse_from_rfc3339(value).ok().map(|time| time.date_naive().to_string())
}

fn hit(title: &str, snippet: &str, url: String, pub_date: Option<String>, source: &'static str) -> Option<WebSearchHit> {
    let title = clean_snippet(title, 140);
    (!title.is_empty()).then(|| WebSearchHit { title, snippet: clean_snippet(snippet, 460), url, pub_date, source })
}
