use super::*;

pub(super) fn realtime_target(text: &str) -> Option<&str> {
    let text = text.trim().trim_end_matches(['?', '？', '。']).trim_end();
    if text.chars().count() > 140 || clauses(text).count() != 1 || private_search_text(text) {
        return None;
    }
    (has_known_weather_place(text)
        || release_entity(text).is_some()
        || news_entity(text).is_some()
        || market_query(text)
        || matches!(
            text,
            "微博热搜榜" | "今日微博热搜" | "今天微博热搜" | "微博热搜有哪些"
        ))
    .then_some(text)
}

pub(super) fn reference_target(text: &str) -> Option<&str> {
    let text = text.trim().trim_end_matches(['?', '？', '。']);
    let lower = text.to_ascii_lowercase();
    let after = strip_prefix(&lower, &["萌娘百科", "维基百科", "wikipedia"])?;
    if !after.starts_with(|ch: char| ch.is_whitespace() || matches!(ch, ':' | '：')) {
        return None;
    }
    let topic = text[text.len() - after.len()..]
        .trim_start_matches(|ch: char| ch.is_whitespace() || matches!(ch, ':' | '：'));
    let named = if topic.is_ascii() {
        named_technical_subject(topic)
    } else {
        context_subject(topic).is_some()
    };
    (named && !contains_detailed_location(text)).then_some(text)
}

fn is_registry_subject(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    ["github ", "pypi ", "npm ", "crates.io "]
        .iter()
        .any(|prefix| {
            lower.strip_prefix(prefix).is_some_and(|name| {
                !name.is_empty()
                    && name.bytes().all(|b| {
                        b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'/' | b'@')
                    })
                    && (*prefix != "github "
                        || name.split_once('/').is_some_and(|(owner, repo)| {
                            !owner.is_empty() && !repo.is_empty() && !repo.contains('/')
                        }))
            })
        })
}

pub(super) fn named_technical_subject(text: &str) -> bool {
    is_registry_subject(text)
        || (text.split_whitespace().count() <= 3
            && !text.is_empty()
            && text.split_whitespace().all(|word| {
                word.starts_with(|ch: char| ch.is_ascii_uppercase() || ch.is_ascii_digit())
                    && word.bytes().all(|b| {
                        b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+')
                    })
            }))
}

pub(super) fn release_entity(text: &str) -> Option<&str> {
    let text = text
        .trim()
        .trim_end_matches(['?', '？', '。', '.'])
        .trim_end();
    let lower = text.to_ascii_lowercase();
    let zh = strip_suffix(
        text,
        &[
            "是什么版本",
            "是什么",
            "是多少",
            "多少",
            "是哪个",
            "是哪款",
            "是哪一个",
            "有哪些",
            "叫什么",
            "什么时候发布",
        ],
    )
    .unwrap_or(text)
    .trim_end();
    let zh = strip_suffix(
        zh,
        &[
            "最新发布的模型",
            "最新的模型",
            "最新模型",
            "最新大模型",
            "当前模型",
            "最新稳定版本",
            "最新正式版本",
            "最新稳定版",
            "最新正式版",
            "最新版本",
            "当前版本",
            "目前版本",
            "最新 release",
            "最新发布",
            "最新版",
            "最新更新",
            "最近更新",
            "最新补丁",
        ],
    );
    let tail = strip_prefix(
        &lower,
        &["what is the ", "what's the ", "what is ", "what's ", "the "],
    )
    .unwrap_or(&lower);
    let english = strip_prefix(
        tail,
        &[
            "latest stable ",
            "latest ",
            "newest ",
            "current stable ",
            "current ",
        ],
    )
    .and_then(|rest| {
        let start = lower.len() - rest.len();
        let entity = strip_suffix(
            rest,
            &[
                " model",
                " models",
                " version and when was it released",
                " version",
                " release",
                " changelog",
            ],
        )?;
        Some(&text[start..start + entity.len()])
    })
    .or_else(|| {
        let entity = strip_suffix(
            &lower,
            &[
                " latest model",
                " latest models",
                " latest stable version",
                " latest version",
                " current version",
                " latest release",
            ],
        )?;
        Some(&text[..entity.len()])
    });
    zh.map(|name| {
        let name = name.trim_end().trim_end_matches('的').trim();
        strip_prefix(name, &["现在", "目前"]).unwrap_or(name)
    })
        .or(english)
        .map(str::trim)
        .filter(|entity| {
            entity.len() <= 140 && (named_technical_subject(entity)
                || identifies_public_entity(entity, entity)
                || entity.eq_ignore_ascii_case("Rust 游戏")
                || entity.eq_ignore_ascii_case("Rust游戏"))
    })
}

pub(super) fn news_entity(text: &str) -> Option<&str> {
    let text = text.trim().trim_end_matches(['?', '？', '。']);
    let zh =
        strip_prefix(text, &["近期", "最近", "本周", "今天", "今日", "最新"]).and_then(|text| {
            let text = text.trim();
            let text = strip_prefix(text, &["外网", "海外", "国际", "全球"]).unwrap_or(text);
            strip_suffix(text.trim(), &["热点新闻", "新闻", "头条", "资讯"])
        });
    let lower = text.to_ascii_lowercase();
    let english = strip_prefix(
        &lower,
        &[
            "latest news about ",
            "recent news about ",
            "latest news on ",
        ],
    )
    .map(|rest| &text[lower.len() - rest.len()..])
    .or_else(|| {
        let prefix = strip_suffix(&lower, &[" latest news", " recent news"])?;
        Some(&text[..prefix.len()])
    });
    zh.or(english)
        .map(str::trim)
        .filter(|entity| named_technical_subject(entity))
}

fn market_query(text: &str) -> bool {
    let text = strip_prefix(text, &["今天", "今日", "最新", "现在"])
        .unwrap_or(text)
        .trim();
    if let Some(pair) = strip_suffix(text, &["汇率是多少", "汇率多少", "汇率", " exchange rate"])
    {
        return ["兑", " to ", "/"]
            .iter()
            .find_map(|separator| pair.split_once(separator))
            .and_then(|(from, to)| Some((currency_code(from.trim())?, currency_code(to.trim())?)))
            .is_some_and(|(from, to)| from != to);
    }
    let Some(ticker) = strip_suffix(text, &["股价是多少", "股价多少", "股价", " stock price"])
    else {
        return false;
    };
    let ticker = ticker.trim().trim_start_matches('$');
    let (market, ticker) = ticker.split_once(':').unwrap_or(("", ticker));
    matches!(market, "" | "NASDAQ" | "NYSE")
        && (2..=5).contains(&ticker.len())
        && ticker.bytes().all(|ch| ch.is_ascii_uppercase())
}

pub(super) fn mentions(text: &str, term: &str) -> bool {
    let source = text.to_ascii_lowercase();
    let term = term.to_ascii_lowercase();
    let identifier = |ch: char| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-');
    source.match_indices(&term).any(|(offset, span)| {
        (!span.starts_with(identifier) || !source[..offset].ends_with(identifier))
            && (!span.ends_with(identifier)
                || !source[offset + span.len()..].starts_with(identifier))
    })
}

pub(super) fn names_place(text: &str, place: &str) -> bool {
    let text = text.trim();
    if text.eq_ignore_ascii_case(place)
        || public_weather_place(text).is_some_and(|name| name.eq_ignore_ascii_case(place))
        || (asks_for_weather(text) && mentions(text, place) && place.is_ascii())
    {
        return true;
    }
    let lower = text.to_ascii_lowercase();
    let place = place.to_ascii_lowercase();
    lower.match_indices(&place).any(|(offset, _)| {
        let before = lower[..offset].trim_end();
        let after = lower[(offset + place.len())..].trim_start();
        let from_request = weather_question(text)
            && ["今天", "明天", "后天", "周末", "附近", "那边", "这边"]
                .iter()
                .any(|cue| after.starts_with(cue));
        from_request
            || [
                "在",
                "到",
                "去",
                "来自",
                "城市是",
                "位置是",
                "in",
                "to",
                "from",
            ]
            .iter()
            .any(|prefix| before.ends_with(prefix))
                && (after.is_empty()
                    || after.starts_with(['。', '，', '！', '.', ',', '!', '市'])
                    || ["旅行", "旅游", "出差", "工作", "生活", "留学", "玩"]
                        .iter()
                        .any(|word| after.starts_with(word)))
    })
}

pub(super) fn weather_question(text: &str) -> bool {
    if public_weather_place(text).is_some()
        || search_command(text).target().is_some_and(asks_for_weather)
    {
        return true;
    }
    let lower = text
        .trim()
        .trim_end_matches(['?', '？', '。', '呀', '啊', '吧'])
        .to_ascii_lowercase();
    [
        "天气怎么样",
        "天气如何",
        "会不会下雨",
        "会下雨吗",
        "下雨吗",
        "淋不淋雨",
        "会不会淋湿",
        "要带伞吗",
        "要不要带伞",
        "需要带伞吗",
        "气温多少",
        "天气冷不冷",
    ]
    .iter()
    .any(|suffix| lower.ends_with(suffix))
        || matches!(
            lower.as_str(),
            "天气" | "今天天气" | "明天天气" | "这里的天气" | "这边天气"
        )
        || strip_prefix(
            &lower,
            &[
                "what's the weather",
                "what is the weather",
                "how's the weather",
                "how is the weather",
                "will it rain",
                "can you check the weather",
                "could you check the forecast",
                "should i bring an umbrella",
                "do i need an umbrella",
            ],
        )
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
}

pub(super) fn identifies_public_entity(source: &str, entity: &str) -> bool {
    let familiar = [
        "Rust",
        "Python",
        "Flutter",
        "Dart",
        "GitHub",
        "OpenAI",
        "GPT",
        "ChatGPT",
        "Claude",
        "Gemini",
        "DeepSeek",
        "Qwen",
        "Anthropic",
        "Linux",
        "Windows",
        "Android",
        "Google",
        "Apple",
        "Microsoft",
        "Nintendo",
        "NASA",
    ];
    mentions(source, entity)
        && (familiar
            .iter()
            .any(|item| entity.eq_ignore_ascii_case(item))
            || (is_registry_subject(entity)
                && ["开源", "公开", "open source", "public package"]
                    .iter()
                    .any(|cue| source.to_ascii_lowercase().contains(cue))))
}

pub(super) fn is_weather_followup(text: &str, turns: &[ChatTurnInput], place: &str) -> bool {
    let text = text.trim().trim_end_matches(['?', '？']);
    matches!(
        text,
        "明天呢" | "那明天呢" | "后天呢" | "今晚呢" | "what about tomorrow" | "and tomorrow"
    ) && turns
        .iter()
        .rev()
        .filter(|turn| turn.role == "user")
        .nth(1)
        .and_then(|turn| public_weather_place(&turn.content))
        .is_some_and(|name| name.eq_ignore_ascii_case(place))
}

pub(super) fn asks_for_public_fact(text: &str) -> bool {
    if search_command(text).target().is_some()
        || realtime_target(text).is_some()
        || refers_to_meme(text)
        || clauses(text).any(|clause| meme_subject(clause).is_some())
    {
        return true;
    }
    let text = text.trim();
    let question = text.ends_with(['?', '？']) || text.ends_with(['吗', '呢']);
    let lower = text.to_ascii_lowercase();
    (question
        && [
            "多少",
            "哪一",
            "什么时候",
            "怎么样",
            "是什么",
            "什么意思",
            "哪里",
            "什么版本",
            "出处",
        ]
        .iter()
        .any(|cue| text.contains(cue)))
        || strip_prefix(
            &lower,
            &[
                "what ", "what's ", "which ", "who ", "when ", "where ", "how ",
            ],
        )
        .is_some_and(|_| question)
}
