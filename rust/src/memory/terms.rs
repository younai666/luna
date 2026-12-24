use std::collections::BTreeSet;

pub(super) fn normalize(text: &str) -> String {
    text.chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

pub(super) fn topic_key(text: &str) -> String {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_cjk(ch: char) -> bool {
    matches!(ch, '\u{3400}'..='\u{9fff}' | '\u{3040}'..='\u{30ff}' | '\u{20000}'..='\u{323af}' | '\u{ac00}'..='\u{d7af}')
}

/// High-signal single-character concrete CJK nouns preserved so single-char
/// concepts (e.g. 猫, 狗, 茶, 海) stay discoverable without flooding FTS5.
fn is_high_signal_cjk_noun(ch: char) -> bool {
    matches!(
        ch,
        '猫' | '狗' | '茶' | '酒' | '海' | '雪' | '雨' | '画' | '琴' | '书'
            | '花' | '树' | '星' | '月' | '云' | '风' | '山' | '河' | '湖' | '岛'
            | '鸟' | '鱼' | '兔' | '熊' | '鹿' | '龙' | '剑' | '刀' | '车' | '船'
            | '药' | '糖' | '盐' | '醋' | '粥' | '汤' | '饼' | '奶'
            | '竹' | '梅' | '兰' | '菊' | '松'
            | '灯' | '镜' | '钟' | '表' | '伞' | '鞋' | '帽' | '环' | '戒' | '玉'
            | '金' | '银' | '铁' | '火' | '冰' | '雷' | '电' | '光' | '影' | '梦'
            | '诗' | '歌' | '舞' | '棋' | '字' | '墨' | '纸' | '笔' | '砚' | '筝'
            | '笛' | '鼓' | '桥' | '塔' | '寺' | '城' | '村' | '镇' | '湾' | '港'
            | '房' | '窗' | '门' | '床' | '桌' | '椅' | '碗' | '杯' | '壶'
    )
}

const RAW_SYNONYMS: &[(&str, &str)] = &[
    ("cat", "猫"),
    ("dog", "狗"),
    ("coffee", "咖啡"),
    ("tea", "茶"),
    ("ramen", "拉面"),
    ("birthday", "生日"),
    ("movie", "电影"),
    ("book", "书"),
    ("music", "音乐"),
    ("rain", "雨"),
    ("snow", "雪"),
    ("work", "工作"),
    ("job", "工作"),
    ("city", "城市"),
    ("home", "回家"),
];

fn meaningful(term: &str) -> bool {
    term.chars().nth(1).is_some()
        && !matches!(
            term,
            "and"
                | "for"
                | "the"
                | "with"
                | "that"
                | "how"
                | "are"
                | "have"
                | "was"
                | "we"
                | "you"
                | "me"
                | "my"
                | "is"
                | "in"
                | "of"
                | "to"
                | "it"
                | "on"
                | "our"
                | "what"
                | "did"
                | "can"
                | "about"
                | "tell"
                | "remember"
                | "user"
                | "likes"
                | "like"
                | "prefer"
                | "prefers"
                | "favorite"
                | "角色"
                | "用户"
                | "我想"
                | "什么"
                | "你记"
                | "记得"
                | "还记"
                | "我们"
                | "喜欢"
                | "我的"
                | "这次"
                | "那次"
                | "自己"
                | "经常"
                | "通常"
                | "习惯"
                | "这样"
                | "你说"
                | "我说"
                | "事情"
                | "这个"
                | "那个"
                | "回家"
                | "吃饭"
                | "睡觉"
                | "今天"
                | "昨天"
                | "明天"
                | "前天"
                | "后天"
                | "今晚"
                | "昨晚"
                | "明晚"
                | "早上"
                | "晚上"
                | "中午"
                | "下午"
                | "刚才"
                | "现在"
                | "最近"
                | "以前"
                | "以后"
                | "时候"
                | "开心"
                | "高兴"
                | "快乐"
                | "难过"
                | "伤心"
                | "委屈"
                | "生气"
                | "累了"
                | "好累"
                | "很累"
                | "困了"
                | "饿了"
                | "无聊"
                | "舒服"
                | "心情"
                | "情绪"
                | "觉得"
                | "感觉"
                | "真的"
                | "确实"
                | "其实"
                | "好像"
                | "应该"
                | "可能"
                | "大概"
                | "肯定"
                | "一定"
                | "非常"
                | "特别"
                | "比较"
                | "有点"
                | "一点"
                | "一些"
                | "很多"
                | "所有"
                | "怎么"
                | "知道"
                | "以为"
                | "希望"
                | "想要"
                | "可以"
                | "能够"
                | "需要"
                | "准备"
                | "打算"
                | "开始"
                | "结束"
                | "日常"
                | "生活"
        )
}

pub(crate) fn terms(text: &str) -> BTreeSet<String> {
    let mut result = BTreeSet::new();
    add_terms(text, &mut result);
    result
}

fn add_terms(text: &str, result: &mut BTreeSet<String>) {
    // unicode61 alone indexes a contiguous Han sentence as one token.
    let mut word = String::new();
    let mut previous: Option<char> = None;
    let mut pair_buf = [0u8; 8];
    for ch in text.chars().chain(std::iter::once(' ')) {
        let cjk = is_cjk(ch);
        if cjk {
            if let Some(old) = previous {
                let first = old.encode_utf8(&mut pair_buf[..4]).len();
                let second = ch.encode_utf8(&mut pair_buf[first..first + 4]).len();
                let pair = std::str::from_utf8(&pair_buf[..first + second]).unwrap();
                if meaningful(pair) && !result.contains(pair) {
                    result.insert(pair.to_owned());
                }
            }
            previous = Some(ch);
        } else {
            previous = None;
        }
        if !cjk && ch.is_alphanumeric() {
            word.extend(ch.to_lowercase());
        } else if !word.is_empty() {
            if meaningful(&word) {
                result.insert(std::mem::take(&mut word));
            }
            word.clear();
        }
    }
    if let Some(ch) = text.chars().next() {
        if ch.len_utf8() == text.len() && is_cjk(ch) && !"嗯啊哦好是".contains(ch) {
            result.insert(text.to_owned());
        }
    }
}

pub(crate) fn index(texts: &[&str]) -> String {
    let mut tokens = BTreeSet::new();
    for text in texts {
        add_terms(text, &mut tokens);
    }
    tokens.into_iter().collect::<Vec<_>>().join(" ")
}

const MAX_RAW_TOKENS: usize = 512;

fn add_raw_tokens(text: &str, result: &mut BTreeSet<String>) {
    let mut word = String::new();
    let mut previous: Option<char> = None;
    let mut pair_buf = [0u8; 8];
    for ch in text.chars().chain(std::iter::once(' ')) {
        if result.len() >= MAX_RAW_TOKENS {
            break;
        }
        let cjk = is_cjk(ch);
        if cjk {
            if is_high_signal_cjk_noun(ch) {
                let len = ch.encode_utf8(&mut pair_buf[..4]).len();
                let single = std::str::from_utf8(&pair_buf[..len]).unwrap();
                if !result.contains(single) {
                    result.insert(single.to_owned());
                }
            }
            if let Some(old) = previous {
                if result.len() < MAX_RAW_TOKENS {
                    let first = old.encode_utf8(&mut pair_buf[..4]).len();
                    let second = ch.encode_utf8(&mut pair_buf[first..first + 4]).len();
                    let pair = std::str::from_utf8(&pair_buf[..first + second]).unwrap();
                    if !result.contains(pair) {
                        result.insert(pair.to_owned());
                    }
                }
            }
            previous = Some(ch);
        } else {
            previous = None;
        }
        if !cjk && ch.is_alphanumeric() {
            word.extend(ch.to_lowercase());
        } else if !word.is_empty() {
            if word.len() >= 2 || word.bytes().all(|b| b.is_ascii_digit()) {
                result.insert(std::mem::take(&mut word));
            } else {
                word.clear();
            }
        }
    }
    if result.is_empty() {
        let trimmed = text.trim();
        if let Some(ch) = trimmed.chars().next() {
            if ch.len_utf8() == trimmed.len() && is_cjk(ch) && !"嗯啊哦好是".contains(ch) {
                result.insert(trimmed.to_owned());
            }
        }
    }
}

/// Lossless lightweight tokenizer for `chat_raw_fts` (DM raw message index).
/// Keeps CJK bigrams, high-signal single-char CJK nouns, and lowercase words.
pub(crate) fn index_raw_message(text: &str) -> String {
    let cleaned = crate::stickers::without_captions(text);
    let mut tokens = BTreeSet::new();
    add_raw_tokens(&cleaned, &mut tokens);
    tokens.into_iter().collect::<Vec<_>>().join(" ")
}

/// Builds an FTS5 MATCH expression for `chat_raw_fts`, including lightweight
/// static CJK/EN synonym expansion strictly for raw-history search.
pub(crate) fn raw_query_expression(query: &str) -> String {
    let mut tokens = BTreeSet::new();
    add_raw_tokens(query, &mut tokens);
    let extra: Vec<String> = tokens
        .iter()
        .filter_map(|token| {
            RAW_SYNONYMS.iter().find_map(|(en, zh)| {
                if token == en {
                    Some((*zh).to_owned())
                } else if token == zh {
                    Some((*en).to_owned())
                } else {
                    None
                }
            })
        })
        .collect();
    tokens.extend(extra);
    tokens
        .into_iter()
        .take(48)
        .map(|term| format!("\"{term}\""))
        .collect::<Vec<_>>()
        .join(" OR ")
}

pub(super) fn words_share(first: &str, second: &str) -> bool {
    terms(first)
        .intersection(&terms(second))
        .any(|term| !term.bytes().all(|ch| ch.is_ascii_digit()))
}

#[derive(Debug)]
pub(super) struct Keywords(Vec<(String, BTreeSet<String>)>);

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Match {
    pub relevance: f64,
    pub precise: bool,
}

impl Keywords {
    pub fn new(texts: impl IntoIterator<Item = String>) -> Self {
        Self(
            texts
                .into_iter()
                .map(|text| {
                    let clean = text.trim().trim_end_matches(['？', '?', '。', '吗', '呢']);
                    (normalize(clean), terms(clean))
                })
                .collect(),
        )
    }

    pub fn expression(&self) -> String {
        self.query_terms()
            .into_iter()
            .map(|term| format!("\"{term}\""))
            .collect::<Vec<_>>()
            .join(" OR ")
    }

    // Expand only raw-history retrieval. A related spelling must not count
    // as proof of a fact, an exact entity match or a reason to revive a note.
    pub fn history_expression(&self) -> String {
        let mut expression = self.expression();
        for word in self.query_terms().into_iter().filter_map(history_variant).take(12) {
            expression.push_str(&format!(" OR \"{word}\""));
        }
        expression
    }

    pub fn grade_history(&self, text: &str, explicit: bool) -> Match {
        let mut tokens = terms(text);
        let variants: Vec<_> = tokens.iter().filter_map(|term| history_variant(term)).collect();
        tokens.extend(variants);
        self.grade_indexed(&normalize(text), tokens.iter().map(String::as_str), explicit)
    }

    pub fn query_terms(&self) -> Vec<&str> {
        let mut seen = BTreeSet::new();
        let mut tokens = Vec::new();
        for ((_, words), limit) in self.0.iter().zip([24, 12, 8, 6]) {
            tokens.extend(
                words
                    .iter()
                    .filter(|term| seen.insert(*term))
                    .take(limit)
                    .map(String::as_str),
            );
        }
        tokens
    }

    pub fn grade(&self, text: &str, explicit: bool) -> Match {
        self.grade_indexed(
            &normalize(text),
            terms(text).iter().map(String::as_str),
            explicit,
        )
    }

    pub fn grade_indexed<'a>(
        &self,
        normalized: &str,
        tokens: impl Iterator<Item = &'a str>,
        explicit: bool,
    ) -> Match {
        let mut target: Vec<&str> = tokens.collect();
        target.sort_unstable();
        target.dedup();
        let mut best = Match::default();
        for ((phrase, words), weight) in self.0.iter().zip([1.0, 0.62, 0.40, 0.28]) {
            let mut shared = words
                .iter()
                .filter(|word| target.binary_search(&word.as_str()).is_ok());
            let Some(first) = shared.next() else { continue };
            let count = 1 + shared.count();
            if count == 1
                && words.len() != 1
                && !(!explicit && first.len() >= 4 || first.is_ascii() && first.len() >= 4)
            {
                continue;
            }
            let coverage = count as f64 / words.len() as f64;
            let exact_phrase = phrase.chars().nth(2).is_some() && normalized.contains(phrase);
            let relevance = weight * (count as f64).sqrt() * (0.65 + 0.8 * coverage);
            best.relevance = best.relevance.max(relevance);
            best.precise |= weight >= 0.62
                && (exact_phrase || count >= 3 && (coverage >= 0.5 || count * 2 >= target.len()));
        }
        best
    }
}

fn history_variant(word: &str) -> Option<String> {
    if word.len() < 5 || !word.bytes().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    match word.strip_suffix('s') {
        Some(stem) => (!stem.ends_with('s') && meaningful(stem)).then(|| stem.to_owned()),
        None => Some(format!("{word}s")),
    }
}
