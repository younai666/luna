use super::*;

pub(super) fn private_search_text(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "住址",
        "家庭地址",
        "我住在",
        "我的地址",
        "我的手机号",
        "我的电话号码",
        "身份证号",
        "我的密码",
        "密码是",
        "登录密码",
        "登陆密码",
        "开机密码",
        "支付密码",
        "银行卡密码",
        "账号密码",
        "帐号密码",
        "wifi密码",
        "锁屏密码",
        "门禁密码",
        "取款密码",
        "改密码",
        "忘密码",
        "门禁编号",
        "聊天记录",
        "聊天紀錄",
        "我跟你说过",
        "我跟你說過",
        "私密",
        "保密",
        "我的秘密",
        "我们之间",
        "我們之間",
        "公司内部",
        "公司內部",
        "尚未公开",
        "未公开",
        "未公開",
        "代号",
        "my address",
        "home address",
        "street address",
        "my password",
        "my phone number",
        "my api key",
        "our chat history",
        "our private chat",
        "private chat",
        "private conversation",
        "private project",
        "access_token=",
        "api_key=",
        "password=",
        "我家",
        "我朋友",
        "我同事",
        "我同学",
        "我家人",
        "我的账号",
        "我的帐号",
        "我公司",
        "那个人的手机号",
        "私下说",
        "只告诉你",
        "只告訴你",
        "不想让别人知道",
        "my friend",
        "my co-worker",
        "my coworker",
        "my classmate",
        "my family",
        "my account",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
        || text
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\r' | '\n' | '\t'))
        || text.contains("[[")
        || text.contains("［［")
        || text.contains("【【")
        || text.split_whitespace().any(|word| {
            word.to_ascii_lowercase().contains("sk-") && word.len() >= 20
                || word.contains('@')
                    && word
                        .split_once('@')
                        .is_some_and(|(local, domain)| !local.is_empty() && domain.contains('.'))
        })
        || text
            .split(|ch: char| !ch.is_ascii_digit() && !matches!(ch, '０'..='９'))
            .any(|digits| {
                let count = digits.chars().count();
                // Block phone/ID/card-length numeric sequences (10+ digits) without
                // overblocking public 7-9 digit IDs, dates or catalog numbers.
                count >= 10
            })
        || has_separated_phone_or_id(text)
}

fn has_separated_phone_or_id(text: &str) -> bool {
    let bytes = text.as_bytes();
    // Catch 11-digit Chinese mobile numbers with spaces/hyphens (e.g. 138-1234-5678 / 138 1234 5678)
    // and 18-char resident IDs ending in X/x (e.g. 11010119900101123X).
    for i in 0..bytes.len() {
        if bytes[i] == b'1'
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
            && i + 13 <= bytes.len()
            && matches!(bytes[i + 1], b'3'..=b'9')
            && bytes[i + 2].is_ascii_digit()
            && matches!(bytes[i + 3], b'-' | b' ')
            && bytes[i + 4..i + 8].iter().all(u8::is_ascii_digit)
            && matches!(bytes[i + 8], b'-' | b' ')
            && bytes[i + 9..i + 13].iter().all(u8::is_ascii_digit)
            && (i + 13 == bytes.len() || !bytes[i + 13].is_ascii_digit())
        {
            return true;
        }
        if bytes[i].is_ascii_digit()
            && (i == 0 || !bytes[i - 1].is_ascii_digit())
            && i + 18 <= bytes.len()
            && bytes[i..i + 17].iter().all(u8::is_ascii_digit)
            && matches!(bytes[i + 17], b'X' | b'x')
            && (i + 18 == bytes.len() || !bytes[i + 18].is_ascii_alphanumeric())
        {
            return true;
        }
    }
    false
}

pub(super) fn context_subject(text: &str) -> Option<String> {
    let first = clauses(text).next()?;
    if !compact_topic(first)
        || contains_detailed_location(text)
        || [
            "宝宝",
            "寶寶",
            "今天",
            "刚刚",
            "我",
            "你",
            "他",
            "她",
            "再来",
            "帮我",
            "看一下",
            "拜托",
            "i ",
            "my ",
            "you ",
        ]
        .iter()
        .any(|prefix| first.to_ascii_lowercase().starts_with(prefix))
        || ["好烦", "好累", "哈哈", "烦死了", "还不错"]
            .iter()
            .any(|suffix| first.ends_with(suffix))
    {
        return None;
    }
    subject(first)
}

pub(super) fn compact_topic(text: &str) -> bool {
    let text = text.trim();
    (2..=24).contains(&text.chars().count())
        && text.split_whitespace().count() <= 3
        && !text
            .chars()
            .any(|c| matches!(c, '，' | '。' | '？' | ',' | '?' | '\n'))
}

pub(super) fn subject(raw: &str) -> Option<String> {
    let mut candidate = clauses(raw).next()?;
    if private_search_text(raw) {
        return None;
    }
    for (open, close) in [('「', '」'), ('“', '”'), ('"', '"'), ('《', '》')] {
        if let Some(quoted) = candidate
            .split_once(open)
            .and_then(|(_, tail)| tail.split_once(close))
        {
            candidate = quoted.0;
            break;
        }
    }
    let mut text = candidate.trim().to_owned();
    for (_, names) in PLATFORM_NAMES {
        for name in *names {
            text = strip_ascii_phrase_ci(&text, name);
        }
    }
    let mut tail = text.trim_matches(|c: char| c.is_whitespace() || matches!(c, ':' | '：'));
    while let Some(rest) = [
        "一下",
        "关于",
        "你知道",
        "你听过",
        "有没有听过",
        "网上说的",
        "找找",
        "查查",
        "for ",
    ]
    .iter()
    .find_map(|prefix| tail.strip_prefix(prefix))
    {
        tail = rest.trim();
    }
    for suffix in MEME_SUFFIXES
        .iter()
        .chain(["是什么", "是啥", "的意思", "一下", "看看", "吧", "呗"].iter())
    {
        if let Some(rest) = tail.strip_suffix(suffix).or_else(|| {
            tail.strip_suffix(['吗', '呀'])
                .and_then(|text| text.strip_suffix(suffix))
        }) {
            tail = rest.trim();
        }
    }
    if !asks_for_weather(raw) {
        tail = tail.trim_end_matches('吗').trim_end();
        if !tail.ends_with("什么") {
            tail = tail.trim_end_matches('么').trim_end();
        }
    }
    let cleaned = sanitize_search_query(trim_edge_punctuation_preserve_semver(tail));
    let placeholder = [
        "这",
        "这个",
        "那个",
        "这句",
        "那句话",
        "那句話",
        "这是什么",
        "这个是什么",
        "那个是什么",
        "是什么",
        "是啥",
        "梗",
        "这是什么梗",
        "這是什麼梗",
        "这句是什么梗",
        "去",
        "一下",
        "看",
        "看一下",
        "仔细点",
        "仔细一点",
        "详细点",
        "清楚点",
        "刚才那个",
        "刚刚那个",
        "再",
        "它",
        "it",
        "this",
        "that",
        "this meme",
        "that meme",
        "again",
        "and verify",
        "for",
    ]
    .iter()
    .any(|value| cleaned.eq_ignore_ascii_case(value));
    (!placeholder && cleaned.chars().count() >= 2).then_some(cleaned)
}

pub(super) fn strip_ascii_phrase_ci(input: &str, phrase_lower: &str) -> String {
    if phrase_lower.is_empty() {
        return input.to_owned();
    }
    let mut out = String::with_capacity(input.len());
    let lower = input.to_ascii_lowercase();
    let lower_bytes = lower.as_bytes();
    let phrase_bytes = phrase_lower.as_bytes();
    let p_len = phrase_bytes.len();
    let mut i = 0usize;
    while i < input.len() {
        if i + p_len <= lower_bytes.len() && &lower_bytes[i..i + p_len] == phrase_bytes {
            let before_ok = i == 0 || !lower_bytes[i - 1].is_ascii_alphanumeric();
            let after_ok =
                i + p_len == lower_bytes.len() || !lower_bytes[i + p_len].is_ascii_alphanumeric();
            if before_ok && after_ok {
                out.push(' ');
                i += p_len;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn contains_four_digit_year(text: &str) -> bool {
    text.split(|c: char| !c.is_ascii_digit()).any(|tok| {
        tok.len() == 4
            && tok
                .parse::<u16>()
                .map(|y| (2000..=2099).contains(&y))
                .unwrap_or(false)
    })
}

fn trim_edge_punctuation_preserve_semver(tok: &str) -> &str {
    tok.trim_matches(|c: char| {
        matches!(
            c,
            '.' | ','
                | '?'
                | '!'
                | ';'
                | ':'
                | '"'
                | '\''
                | '('
                | ')'
                | '['
                | ']'
                | '，'
                | '。'
                | '？'
                | '！'
                | '；'
                | '：'
                | '“'
                | '”'
                | '（'
                | '）'
        )
    })
}

pub(super) fn clean_fallback_search_query(raw: &str) -> String {
    let mut stripped = raw.to_string();
    for zh_phrase in [
        "交叉验证核实",
        "交叉验证",
        "核实一下",
        "核实",
        "查证一下",
        "查证",
        "核对一下",
        "核对",
        "你知道吗",
        "你知道嗎",
        "知道吗",
        "有没有消息",
        "了没",
        "怎么样了",
        "怎么回事",
        "有什么进展",
        "是什么版本",
        "是什么",
        "帮我搜索",
        "帮我查一下",
        "帮我查",
        "搜索一下",
        "搜一下",
        "查一下",
        "请问",
        "话说",
        "听说",
        "联网",
        "？",
        "?",
        "。",
        "，",
        ",",
        "！",
        "!",
    ] {
        let replacement = if zh_phrase == "是什么版本" {
            " 最新版本"
        } else {
            " "
        };
        stripped = stripped.replace(zh_phrase, replacement);
    }
    for en_phrase in [
        "cross-check and verify",
        "cross check and verify",
        "cross-check",
        "cross check",
        "double-check",
        "double check",
        "fact-check",
        "fact check",
        "search again",
        "web search",
        "look it up",
        "google it",
        "are you sure about",
        "are you sure",
        "when was it released",
        "what is the",
        "what's the",
        "what is",
        "right now",
        "please",
        "can you",
        "could you",
        "verify",
    ] {
        stripped = strip_ascii_phrase_ci(&stripped, en_phrase);
    }

    // Strip edge/stray punctuation per token without harming semver (e.g. 1.100.1) or domains (kernel.org).
    let mut tokens: Vec<String> = stripped
        .split_whitespace()
        .map(trim_edge_punctuation_preserve_semver)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect();

    // Trim trailing dangling conjunctions/prepositions left behind after phrase stripping (e.g. "... version and").
    const DANGLING_TAILS: &[&str] = &[
        "and", "or", "for", "of", "in", "on", "to", "the", "a", "an", "with",
    ];
    while tokens
        .last()
        .map(|t| DANGLING_TAILS.contains(&t.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
    {
        tokens.pop();
    }

    // Compact verbose English multi-clause questions (> 6 words) by removing low-signal interrogative filler
    // so long-lived software queries don't get hijacked by old CVE/forum threads.
    if tokens.len() > 6 {
        const VERBOSE_FILLER: &[&str] = &[
            "and", "what", "which", "who", "when", "where", "how", "did", "does", "do", "was",
            "were", "is", "are", "it", "its", "their", "they", "for", "of", "the", "a", "an",
            "that", "this", "recently",
        ];
        let compacted: Vec<String> = tokens
            .iter()
            .filter(|t| !VERBOSE_FILLER.contains(&t.to_ascii_lowercase().as_str()))
            .cloned()
            .collect();
        if compacted.len() >= 3 {
            tokens = compacted;
        }
    }

    let mut q = sanitize_search_query(&tokens.join(" "));
    if q.is_empty() {
        return q;
    }

    // Anchor timeless "latest/current" non-weather queries to the current calendar year
    // when no year or explicit semver is present, preventing decades-old archives from outranking 2026 releases.
    let q_low = q.to_ascii_lowercase();
    let asks_fresh_non_weather = has_freshness_cue(&q)
        && !(q.contains("天气")
            || q.contains("气温")
            || q_low.contains("weather")
            || q_low.contains("forecast"));
    if asks_fresh_non_weather && !contains_four_digit_year(&q) && !contains_semver_like_token(&q) {
        let today = current_date_ymd();
        if let Some(year) = today.get(0..4) {
            q = format!("{q} {year}");
        }
    }

    q
}

fn contains_semver_like_token(text: &str) -> bool {
    text.split(|c: char| !c.is_ascii_alphanumeric() && c != '.')
        .any(|tok| {
            let trimmed = tok.trim_start_matches(['v', 'V']);
            let mut parts = trimmed.split('.');
            let (Some(a), Some(b)) = (parts.next(), parts.next()) else {
                return false;
            };
            !a.is_empty()
                && !b.is_empty()
                && a.chars().all(|c| c.is_ascii_digit())
                && b.chars().all(|c| c.is_ascii_digit())
        })
}
