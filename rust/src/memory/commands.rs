use super::calendar::{anchor, dates, day};
use super::input::{filler, grounded, has_scene_direction, meta, question, signal, starts, subject_boundary, Signal};
use super::terms::{normalize, terms, topic_key};

pub(crate) struct RememberNote {
    pub(super) topic: String,
    pub(super) fact: String,
    pub(super) expires_on: Option<String>,
}

impl RememberNote {
    pub(crate) fn parse(payload: &str) -> Option<Self> {
        let (topic, fact) = payload.split_once(['|', '｜'])?;
        let topic = topic.trim();
        let fact = fact.trim();
        if !(2..=64).contains(&topic.chars().count())
            || !(3..=180).contains(&fact.chars().count())
            || [topic, fact].iter().any(|text| {
                text.chars().any(char::is_control)
                    || text.contains(['[', ']', '【', '】', '［', '］', '|', '｜', '`', '<', '>'])
                    || meta(text)
                    || question(text)
            })
            || !matches!(signal(fact), Some(Signal::Fact))
        {
            return None;
        }
        let topic = topic_key(topic);
        let fact = fact.split_whitespace().collect::<Vec<_>>().join(" ");
        (topic.chars().count() >= 2 && normalize(&fact).chars().count() >= 3).then_some(Self {
            topic,
            fact,
            expires_on: None,
        })
    }

    pub(crate) fn matches_request(&self, text: &str) -> bool {
        let candidate_terms = terms(&self.fact);
        let evidence = terms(text);
        let mut shared = candidate_terms.intersection(&evidence).filter(|term| {
            !matches!(
                term.as_str(),
                "用户" | "user" | "偏好" | "喜欢" | "记住" | "事实" | "prefer"
            )
        });
        shared
            .next()
            .is_some_and(|term| term.is_ascii() && term.len() >= 3 || shared.next().is_some())
            || {
                let fact = normalize(&self.fact);
                let stated = fact.strip_prefix("用户").unwrap_or(&fact);
                normalize(text).contains(stated)
            }
    }

    pub(super) fn grounded(mut self, request: &str, local_date: &str) -> Option<Self> {
        let fact = anchor(&self.fact, day(local_date))?;
        let source = anchor(request, day(local_date))?;
        let stated = request_body(request);
        if !self.matches_request(request)
            || meta(request)
            || has_scene_direction(stated)
            || question(request)
            || signal(&self.fact) == Some(Signal::Moment)
            || !matches!(signal(stated), Some(Signal::Fact))
            || !dates(&fact.text).is_subset(&dates(&source.text))
            || !grounded(&fact.text, &[&source.text])
            || subject_boundary(stated) != subject_boundary(&self.fact)
        {
            return None;
        }
        self.expires_on = source.expires_on.or(fact.expires_on);
        self.fact = fact.text;
        Some(self)
    }

    pub(super) fn grounded_in_group(mut self, context: &str, local_date: &str) -> Option<Self> {
        let fact = anchor(&self.fact, day(local_date))?;
        let source = anchor(context, day(local_date))?;
        if meta(&self.fact)
            || has_scene_direction(request_body(context))
            || signal(&self.fact) == Some(Signal::Moment)
            || !dates(&fact.text).is_subset(&dates(&source.text))
            || !(self.matches_request(context) || grounded(&fact.text, &[&source.text]))
        {
            return None;
        }
        self.expires_on = source.expires_on.or(fact.expires_on);
        self.fact = fact.text;
        Some(self)
    }

    pub(crate) fn request_terms(&self, text: &str) -> String {
        let mut tokens = terms(&self.fact);
        tokens.extend(terms(&self.topic));
        // The fact may be a bare value or use a different language from the
        // user's attribute name. Keep that name searchable in the same row.
        tokens.extend(terms(
            &text[..text
                .char_indices()
                .nth(240)
                .map_or(text.len(), |(end, _)| end)],
        ));
        tokens.into_iter().collect::<Vec<_>>().join(" ")
    }
}

pub(crate) fn asks_to_remember(text: &str) -> bool {
    let lower = text.trim().to_ascii_lowercase().replace('’', "'");
    if meta(text)
        || lower.contains(['\r', '\n', '?', '？', '[', '［', '【', '`', '|', '｜'])
        || [
            "别记住",
            "不要记住",
            "别记下",
            "不要记下",
            "别保存",
            "不要保存",
            "不用记住",
            "don't remember",
            "do not remember",
            "don't save",
            "do not save",
            "don't store",
        ]
        .iter()
        .any(|phrase| lower.contains(phrase))
    {
        return false;
    }
    let request = ["请你", "请", "帮我", "替我", "麻烦你", "please "]
        .iter()
        .find_map(|prefix| lower.strip_prefix(prefix))
        .unwrap_or(&lower)
        .trim_start();
    if let Some(rest) = [
        "记下来",
        "记下",
        "记住",
        "记一下",
        "记：",
        "记:",
        "更新记忆",
        "保存到记忆",
        "remember:",
        "remember ",
        "make a note of ",
        "save to memory:",
        "update what you remember",
    ]
    .iter()
    .find_map(|prefix| request.strip_prefix(prefix))
    {
        let fact = rest.trim_matches(|ch: char| ch.is_whitespace() || "：:，,。.!！".contains(ch));
        return fact.chars().count() >= 2
            && !starts(
                fact,
                &[
                    "了",
                    "啦",
                    "的",
                    "没有",
                    "就好",
                    "该怎么",
                    "好难",
                    "这两个字",
                    "if ",
                    "to ",
                ],
            )
            && !["me", "this", "that", "这", "这个", "那件事"].contains(&fact)
            && !["真难", "很难", "好难", "不容易"]
                .iter()
                .any(|tail| fact.ends_with(tail))
            && !meta(fact)
            && !question(fact)
            && !filler(fact);
    }
    if let Some(fact) = request.strip_prefix('把').and_then(|rest| {
        ["记下来", "记下", "记住"].iter().find_map(|suffix| {
            rest.trim_end_matches(['。', '！', '!'])
                .strip_suffix(suffix)
        })
    }) {
        return fact.trim().chars().count() >= 2;
    }
    // A bare clarification is ordinary dialogue. Retain the existing explicit
    // correction form when it supplies a first-person fact to replace.
    ["更正一下", "纠正一下", "correction:"]
        .iter()
        .find_map(|prefix| request.strip_prefix(prefix))
        .map(|rest| rest.trim_matches(|ch: char| ch.is_whitespace() || "：:，,。.!！".contains(ch)))
        .is_some_and(|fact| {
            starts(fact, &["我", "i ", "my "])
                && signal(fact) == Some(Signal::Fact)
                && !starts(
                    fact,
                    &[
                        "我觉得",
                        "我认为",
                        "我看错",
                        "我说错",
                        "我说的是",
                        "i think ",
                        "i meant ",
                    ],
                )
        })
}

pub(crate) struct ForgetTarget<'a>(&'a str);

impl<'a> ForgetTarget<'a> {
    pub(crate) fn from_request(text: &'a str) -> Option<Self> {
        let text = text.trim();
        let lower = text.to_ascii_lowercase();
        if text.contains([
            '\r', '\n', '?', '？', '[', ']', '【', '】', '［', '］', '`', '"', '“', '”', '「',
            '」', ';', '；',
        ]) || [
            "不要忘",
            "别忘",
            "不许忘",
            "可以不忘",
            "假设",
            "只是例子",
            "don't forget",
            "do not forget",
            "never forget",
            "forget to ",
        ]
        .iter()
        .any(|word| lower.contains(word))
        {
            return None;
        }
        let prefix = [
            "请从记忆中删除",
            "从记忆中删除",
            "请忘记",
            "请忘掉",
            "请忘了",
            "please forget ",
            "forget ",
        ]
        .iter()
        .find(|prefix| lower.starts_with(**prefix));
        if let Some(prefix) = prefix {
            return Self::selector(&text[prefix.len()..]);
        }
        let text = text.trim_end_matches(['。', '.', '！', '!']);
        let subject = text
            .strip_prefix("请把")
            .or_else(|| text.strip_prefix("把"))?;
        Self::selector(
            subject
                .strip_suffix("从记忆中删除")
                .or_else(|| subject.strip_suffix("忘掉"))?,
        )
    }

    pub(crate) fn selector(text: &'a str) -> Option<Self> {
        if text.contains(['\r', '\n']) {
            return None;
        }
        let text = text.trim_matches(|c: char| {
            c.is_whitespace() || matches!(c, ':' | '：' | '.' | '。' | '!' | '！')
        });
        let text = ["这条记忆", "这件事", "这个事实"]
            .iter()
            .find_map(|suffix| text.strip_suffix(suffix))
            .unwrap_or(text)
            .trim();
        let normalized = normalize(text);
        if normalized.chars().count() < if text.is_ascii() { 4 } else { 2 }
            || text.chars().count() > 180
            || meta(text)
            || question(text)
            || text.chars().any(char::is_control)
            || text.contains([
                '|', '｜', '<', '>', '[', ']', '【', '】', '［', '］', '`', ',', '，', ';', '；',
            ])
            || matches!(
                normalized.as_str(),
                "全部"
                    | "所有"
                    | "一切"
                    | "全部记忆"
                    | "所有记忆"
                    | "这个"
                    | "everything"
                    | "allmemories"
                    | "this"
            )
        {
            return None;
        }
        Some(Self(text))
    }

    pub(crate) fn text(&self) -> &'a str {
        self.0
    }

    pub(crate) fn authorizes(&self, selector: &str) -> bool {
        ForgetTarget::selector(selector)
            .is_some_and(|selector| normalize(self.0) == normalize(selector.0))
    }

    pub(super) fn matches(&self, candidate: &str) -> bool {
        let lower = self.0.to_ascii_lowercase();
        let subject = ["that i ", "that my ", "my ", "i ", "我的", "我"]
            .iter()
            .find(|prefix| lower.starts_with(**prefix))
            .map_or(self.0, |prefix| &self.0[prefix.len()..]);
        let compact = normalize(subject);
        if compact.chars().count() < if subject.is_ascii() { 4 } else { 2 } {
            return false;
        }
        if !subject.is_ascii() {
            return normalize(candidate).contains(&compact);
        }
        let words = |text: &str| {
            text.to_ascii_lowercase()
                .split(|c: char| !c.is_ascii_alphanumeric())
                .filter(|word| !word.is_empty())
                .collect::<Vec<_>>()
                .join(" ")
        };
        let needle = format!(" {} ", words(subject));
        format!(" {} ", words(candidate)).contains(&needle)
    }
}

pub(super) fn request_body(text: &str) -> &str {
    let text = text.trim();
    let text = ["请你", "请", "帮我", "麻烦你", "替我"]
        .into_iter()
        .find_map(|prefix| text.strip_prefix(prefix))
        .unwrap_or(text)
        .trim_start();
    let text = [
        "记下来",
        "记下",
        "记住",
        "记一下",
        "更正一下",
        "纠正一下",
        "把",
    ]
    .into_iter()
    .find_map(|prefix| text.strip_prefix(prefix))
    .unwrap_or(text)
    .trim_start_matches([' ', '，', ',', '：', ':']);
    let lower = text.to_ascii_lowercase();
    for prefix in [
        "please remember that ",
        "please remember ",
        "remember that ",
        "remember ",
        "remember:",
        "correction:",
    ] {
        if lower.starts_with(prefix) {
            return text[prefix.len()..].trim_start();
        }
    }
    text
}
