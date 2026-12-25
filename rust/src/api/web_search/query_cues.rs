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
            "今天",
            "今日",
            "剛剛",
            "刚刚",
            "近期",
            "最近",
            "这两天",
            "本周",
            "今年",
            "新出",
            "最新",
            "剛發佈",
            "刚发布",
            "发布会",
            "發表會",
            "热搜",
            "熱搜",
            "翻车",
            "翻車",
            "更新了",
            "目前",
            "现在",
            "当前",
            "today",
            "latest",
            "recent",
            "recently",
            "current",
            "breaking",
            "this week",
            "this year",
            "newest",
            "just released",
        ],
    )
}

pub(crate) fn topical_query(query: &str) -> bool {
    is_international_news(query)
        || has_query_cue(
            query,
            &[
                "新闻",
                "新聞",
                "热点",
                "熱點",
                "头条",
                "頭條",
                "热搜",
                "熱搜",
                "发布会",
                "發表會",
                "翻车",
                "翻車",
                "新消息",
            ],
        )
        || has_freshness_cue(query)
            && has_query_cue(
                query,
                &[
                    "发布",
                    "發佈",
                    "更新",
                    "官宣",
                    "上市",
                    "政策",
                    "比赛",
                    "結果",
                    "上线",
                    "上線",
                    "announced",
                    "launched",
                    "released",
                    "update",
                ],
            )
}

pub(crate) fn has_meme_cue(query: &str) -> bool {
    has_query_cue(
        query,
        &[
            "网络梗",
            "网络新梗",
            "網路梗",
            "网梗",
            "热梗",
            "新梗",
            "什么梗",
            "啥梗",
            "梗的",
            "梗出处",
            "梗来源",
            "黑话",
            "黑話",
            "meme",
            "copypasta",
            "slang",
        ],
    )
}

pub(crate) fn has_niche_cue(query: &str) -> bool {
    has_query_cue(
        query,
        &[
            "小众",
            "小眾",
            "冷门",
            "冷門",
            "游戏机制",
            "遊戲機制",
            "隐藏机制",
            "隱藏機制",
            "设定",
            "設定",
            "图鉴",
            "圖鑑",
            "角色原型",
            "wiki",
            "wiki.gg",
            "fandom",
            "lore",
            "walkthrough",
            "boss fight",
            "game mechanic",
            "game mechanics",
            "hidden mechanics",
            "puzzle guide",
            "puzzle solution",
            "unlock",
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
/// ready for silent second-pass LLM grounding without ever exposing tool syntax.
#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn format_silent_search_context(
    label: &str,
    query: Option<&SearchQuery>,
    hits: &[WebSearchHit],
) -> String {
    let guidance = match (query, hits.first().map(|hit| hit.source)) {
        (None, _) => "仅为所给网页摘录，不能证明网页说法属实。",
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
    let mut out = format!(
        "查询：{}。{guidance}\n",
        clean(label).chars().take(240).collect::<String>()
    );
    for (index, hit) in hits.iter().enumerate() {
        let host = extract_host_label(&hit.url).unwrap_or_default();
        let reserved = (hits.len() - index - 1) * 230;
        let title: String = clean(&hit.title).chars().take(150).collect();
        let host: String = clean(&host).chars().take(100).collect();
        let overhead =
            out.chars().count() + host.chars().count() + title.chars().count() + 120 + reserved;
        let max_excerpt = MAX_CONTEXT_CHARS.saturating_sub(overhead);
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
        let entry = json!({
            "source": host,
            "date": hit.pub_date.as_deref().map(clean),
            "title": title,
            "excerpt": excerpt,
        })
        .to_string();
        if out.chars().count() + entry.chars().count() + 1 > MAX_CONTEXT_CHARS {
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
