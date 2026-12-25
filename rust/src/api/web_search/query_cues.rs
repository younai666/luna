use std::collections::HashSet;

use serde_json::json;

use super::{
    contains_subject, current_date_ymd, current_search_date, extract_subject_tokens, SearchQuery,
    SearchSignals, WebSearchHit, MAX_CONTEXT_CHARS,
};

pub(crate) fn is_international_news(query: &str) -> bool {
    let folded = search_spelling(query);
    let query = folded.as_str();
    let lower = query.to_ascii_lowercase();
    let words: HashSet<_> = lower.split(|c: char| !c.is_ascii_alphanumeric()).collect();
    if ["news", "headlines", "breaking"]
        .iter()
        .any(|word| words.contains(word))
    {
        return true;
    }
    let has_news = ["新闻", "资讯", "头条", "热点", "报道"]
        .iter()
        .any(|word| query.contains(word));
    has_news
        && (["外网", "海外", "国际", "全球", "世界", "人工智能"]
            .iter()
            .any(|word| query.contains(word))
            || words
                .iter()
                .any(|word| word.len() >= 2 && word.bytes().all(|ch| ch.is_ascii_alphabetic())))
}

pub(super) fn explicitly_global_news(query: &str) -> bool {
    is_international_news(query)
        && (has_query_cue(query, &["外网", "海外", "国际", "全球", "世界"])
            || query.to_ascii_lowercase().contains("international news"))
}

pub(crate) fn has_freshness_cue(query: &str) -> bool {
    has_query_cue(
        query,
        &[
            "今天", "今日", "刚刚", "剛剛", "近期", "最近", "最新", "发布", "热搜", "当前", "现在",
            "today", "latest", "recent", "current", "breaking", "newest",
        ],
    )
}

pub(crate) fn topical_query(query: &str) -> bool {
    is_international_news(query)
        || has_query_cue(query, &["新闻", "热点", "头条", "热搜", "发布会"])
        || has_freshness_cue(query)
            && has_query_cue(
                query,
                &["发布", "更新", "官宣", "上市", "政策", "比赛", "上线", "released", "update", "announcement", "announced"],
            )
}

pub(crate) fn has_meme_cue(query: &str) -> bool {
    has_query_cue(
        query,
        &["网络梗", "热梗", "新梗", "什么梗", "啥梗", "梗", "黑话", "meme", "slang"],
    )
}

pub(crate) fn has_niche_cue(query: &str) -> bool {
    has_query_cue(
        query,
        &[
            "小众", "冷门", "游戏机制", "隐藏机制", "图鉴", "wiki", "fandom",
            "lore", "walkthrough", "mechanic", "mechanics",
        ],
    )
}

fn has_query_cue(query: &str, cues: &[&str]) -> bool {
    cues.iter().any(|cue| contains_subject(query, cue))
}

pub(super) fn wants_paper(query: &str) -> bool {
    let lower = query.to_ascii_lowercase();
    query.contains("论文")
        || query.contains("预印本")
        || lower
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|word| matches!(word, "arxiv" | "paper" | "papers" | "preprint"))
}

pub(super) fn news_terms(query: &str) -> String {
    let cleaned = [
        "国际",
        "外网",
        "海外",
        "全球",
        "人工智能",
        "今日",
        "今天",
        "近期",
        "最近",
        "最新",
        "新闻",
        "资讯",
        "热点",
        "头条",
        "新聞",
        "熱點",
        "頭條",
        "剛剛",
        "刚刚",
        "今年",
        "这两天",
        "本周",
    ]
    .iter()
    .fold(search_spelling(query), |text, phrase| {
        text.replace(
            phrase,
            if *phrase == "人工智能" {
                " AI "
            } else {
                " "
            },
        )
    });
    // Preserve authored Chinese phrases as a whole. CJK bigrams are relevance anchors.
    let terms = if contains_cjk(&cleaned) {
        let without_fillers = ["网上", "有消息"]
            .iter()
            .fold(cleaned, |text, filler| text.replace(filler, " "));
        without_fillers
            .split_whitespace()
            .filter(|word| !is_current_year(word))
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        extract_subject_tokens(&cleaned)
            .into_iter()
            .filter(|word| !is_current_year(word))
            .collect::<Vec<_>>()
            .join(" ")
    };
    if terms.is_empty() {
        if contains_cjk(query) {
            "新闻 头条".into()
        } else {
            "world".into()
        }
    } else {
        terms
    }
}

pub(super) fn is_current_year(word: &str) -> bool {
    word.len() == 4
        && word.bytes().all(|b| b.is_ascii_digit())
        && current_date_ymd().starts_with(word)
}

fn extract_host_label(raw_url: &str) -> Option<String> {
    let parsed = url::Url::parse(raw_url.trim()).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    let clean = host.strip_prefix("www.").unwrap_or(&host);
    if clean.is_empty() {
        None
    } else {
        Some(clean.to_string())
    }
}

/// Formats search results into a concise, token-budgeted hidden reference block
/// ready for silent second-pass LLM grounding without ever exposing raw URLs.
#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn format_silent_search_context(
    label: &str,
    query: Option<&SearchQuery>,
    hits: &[WebSearchHit],
) -> String {
    format_tool_search_context(label, query, hits, &[], MAX_CONTEXT_CHARS)
}

/// Same privacy-safe JSONL context as `format_silent_search_context`, plus optional
/// opaque per-turn `ref` handles (`"web:1"`) for follow-up `read_url(ref_id=...)`.
#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn format_tool_search_context(
    label: &str,
    query: Option<&SearchQuery>,
    hits: &[WebSearchHit],
    refs: &[Option<String>],
    max_chars: usize,
) -> String {
    let guidance = match (query, hits.first().map(|hit| hit.source)) {
        (None, Some("x_fxembed" | "x_graphql")) => {
            "来自公开 X 帖子摘录，留意完整度说明（回复可能未枚举完），不能假称已读未展示的回复。"
        }
        (None, Some("github_api" | "v2ex_api" | "bilibili_view" | "reddit")) => {
            "来自公开社区接口的结构化摘录，保留完整度说明，不编造未展示的评论或字幕。"
        }
        (None, Some("newsnow_hot" | "x_trends" | "bilibili_popular")) => {
            "来自当前公开榜单快照；含 ref 的条目如需了解详情可用 read_url(ref_id) 精读。"
        }
        (None, _) => "仅为所给网页摘录，不能证明网页说法属实。",
        (_, Some("tencent_quote")) => {
            "来自公开市场参考行情，按所示时间、币种和涨跌回答，不作投资建议。"
        }
        (_, Some("official_release" | "github_releases" | "pypi" | "npm" | "crates_io")) => {
            "首条来自发布方或注册表，只按明示的产品、渠道和日期回答。其余结果须单独判断。"
        }
        (_, Some("official_news")) => {
            "来自开发商公告，按日期区分补丁、活动和预告，不能把最新公告直接当作最新补丁。"
        }
        (_, Some("open_meteo" | "wttr_in")) => {
            "只按摘录所示地点和时段回答。若用户所问日期或部分时段未覆盖，说明缺少该时段的预报。"
        }
        (_, Some("frankfurter")) => "按数据所示币种和时间回答，保留参考汇率的限定。",
        (_, Some("arxiv" | "hf_papers" | "europe_pmc")) => {
            "首条为论文索引摘要。区分作者报告、预印本和已验证结论，不能假称已读全文。"
        }
        (Some(q), _) if q.release.is_some() => {
            "未取得官方版本清单。其他报道仅为候选，不能据此断言最新版。"
        }
        (Some(q), _) if SearchSignals::new(q, current_search_date()).quality_gate(hits) => {
            "有多个来源，按摘录核对具体说法，保留分歧。预告或计划不能证明事件已发生。"
        }
        _ => "仅有候选线索。预告或计划不能证明事件已发生。未证实的细节、时效和出处要说明无法核实。",
    };
    let clean = |value: &str| value.replace('[', "［").replace(']', "］");
    let has_refs = refs.iter().any(Option::is_some);
    let ref_hint = if has_refs {
        "需看某条完整正文/长串/评论时可调 read_url(ref_id)。"
    } else {
        ""
    };
    let mut out = format!(
        "查询：{}。{guidance}{ref_hint}\n",
        clean(label).chars().take(240).collect::<String>()
    );
    let cap = max_chars.max(800);
    for (index, hit) in hits.iter().enumerate() {
        let host = extract_host_label(&hit.url).unwrap_or_default();
        let ref_id = refs.get(index).and_then(Option::as_deref);
        let reserved = (hits.len() - index - 1) * 230;
        let title: String = clean(&hit.title).chars().take(150).collect();
        let host: String = clean(&host).chars().take(100).collect();
        let ref_overhead = ref_id.map_or(0, |r| r.len() + 10);
        let overhead = out.chars().count()
            + host.chars().count()
            + title.chars().count()
            + 120
            + ref_overhead
            + reserved;
        let max_excerpt = cap.saturating_sub(overhead);
        let mut excerpt = String::new();
        let mut escaped_chars = 0;
        for ch in clean(&hit.snippet).chars() {
            escaped_chars += match ch {
                '"' | '\\' | '\r' | '\n' | '\t' => 2,
                '\u{0}'..='\u{1f}' => 6,
                _ => 1,
            };
            if escaped_chars > max_excerpt {
                break;
            }
            excerpt.push(ch);
        }
        let mut obj = serde_json::Map::new();
        if let Some(id) = ref_id {
            obj.insert("ref".into(), json!(clean(id)));
        }
        obj.insert("source".into(), json!(host));
        obj.insert("date".into(), json!(hit.pub_date.as_deref().map(clean)));
        obj.insert("title".into(), json!(title));
        obj.insert("excerpt".into(), json!(excerpt));
        let entry = serde_json::Value::Object(obj).to_string();
        if out.chars().count() + entry.chars().count() + 1 > cap {
            break;
        }
        out.push_str(&entry);
        out.push('\n');
    }
    out.trim_end().to_owned()
}

pub(crate) fn sanitize_search_query(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .trim_matches(|c: char| matches!(c, '"' | '\'' | '“' | '”' | '「' | '」' | '[' | ']'))
        .chars()
        .filter(|c| !c.is_control())
        .take(140)
        .collect();
    cleaned.split_whitespace().collect::<Vec<&str>>().join(" ")
}

pub(super) fn contains_cjk(text: &str) -> bool {
    text.chars().any(|c| {
        ('\u{4E00}'..='\u{9FFF}').contains(&c)
            || ('\u{3400}'..='\u{4DBF}').contains(&c)
            || ('\u{3040}'..='\u{30FF}').contains(&c)
    })
}

pub(super) fn has_kana(text: &str) -> bool {
    text.chars().any(|ch| matches!(ch, '\u{3041}'..='\u{30fa}'))
}

// Compare Chinese spelling variants locally. Never transliterate a Japanese query
// or replace the source text quoted back to the model.
pub(super) fn search_spelling(text: &str) -> String {
    if contains_cjk(text) && !has_kana(text) {
        hanconv::t2s(text)
    } else {
        text.to_owned()
    }
}
