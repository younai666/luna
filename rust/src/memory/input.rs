use super::calendar::{anchor, day, Anchored};
use super::terms::{normalize, terms, words_share};

pub(super) const MAX_NOTE: usize = 180;
pub(super) const MOMENT_LIFETIME: i64 = 12 * 60 * 60 * 1000;

const META: &[&str] = &[
    "luna_context",
    "local_time",
    "chat_time",
    "reply_quote",
    "web_search",
    "gen_image",
    "gen_gif",
    "qref:",
    "<system",
    "</system",
    "system:",
    "提示词",
    "系统指令",
    "系统提示",
    "越狱",
    "违禁词",
    "敏感词",
    "审核拦截",
    "内容审核",
    "被审核",
    "触发审核",
    "审核没过",
    "审核失败",
    "平台审核",
    "生图失败",
    "生图报错",
    "生图又失败",
    "生图又报错",
    "生成失败",
    "生成图片失败",
    "图片生成失败",
    "画图失败",
    "出图失败",
    "画不出来",
    "生成不了图片",
    "模型报错",
    "模型出错",
    "模型抽风",
    "模型又",
    "模型不支持",
    "接口报错",
    "接口限流",
    "接口调用",
    "请求失败",
    "接口超时",
    "请求超时",
    "api",
    "prompt injection",
    "system prompt",
    "developer prompt",
    "policy violation",
    "content policy",
    "content filter",
    "moderation",
    "forbidden word",
    "banned word",
    "model error",
    "image generation failed",
    "image generation error",
    "rate limit",
    "invalid key",
    "authentication error",
    "chatbot glitch",
];

const MOMENT_CUES: &[&str] = &[
    "睡不着",
    "失眠",
    "犯困",
    "有点困",
    "很困",
    "刚睡醒",
    "有点累",
    "好累",
    "很累",
    "有点饿",
    "好饿",
    "肚子饿",
    "不太舒服",
    "有点不舒服",
    "头疼",
    "头痛",
    "有点紧张",
    "有点难过",
    "心情不好",
    "心情很差",
    "心情低落",
    "情绪低落",
    "有些焦虑",
    "有点焦虑",
    "有点烦",
    "身体不舒服",
    "can't sleep",
    "cannot sleep",
    "can’t sleep",
    "couldn't sleep",
    "couldn’t sleep",
    "feeling tired",
    "i'm tired",
    "i am tired",
    "i'm hungry",
    "i am hungry",
    "i have a headache",
    "feeling anxious",
    "feeling down",
];

const HABIT: &[&str] = &[
    "经常", "总是", "长期", "每次", "每个", "每天", "每周", "每月", "每年", "平时", "一直", "习惯",
    "通常", "常常", "慢性", "usually", "often", "every ", "chronic",
];

pub(super) fn starts(text: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|prefix| text.starts_with(prefix))
}

pub(super) fn has(text: &str, terms: &[&str]) -> bool {
    terms.iter().any(|term| text.contains(term))
}

pub(super) fn meta(text: &str) -> bool {
    let lower = text.to_lowercase();
    has(
        &lower,
        &["[[", "［［", "【【", "${", "http://127.0.0.1:", "sk-ant-"],
    ) || META.iter().any(|marker| {
        if *marker == "api" {
            lower
                .split(|c: char| !c.is_ascii_alphanumeric())
                .any(|word| word == "api")
        } else {
            lower.contains(marker)
        }
    }) || (has(
        &lower,
        &["生图", "生成图片", "出图", "画图", "模型", "接口"],
    ) && has(
        &lower,
        &[
            "失败",
            "报错",
            "错误",
            "抽风",
            "拦截",
            "拒绝",
            "超时",
            "挂了",
            "炸了",
            "用不了",
            "不出图",
        ],
    )) || lower.bytes().enumerate().any(|(i, byte)| {
        byte == b's'
            && lower.as_bytes()[i..].starts_with(b"sk-")
            && lower.as_bytes()[i + 3..]
                .iter()
                .take_while(|ch| ch.is_ascii_alphanumeric())
                .count()
                >= 12
    }) || text.contains('\0')
}

pub(super) fn direct_question(text: &str) -> bool {
    let lower = text.trim().to_lowercase();
    let body = lower.trim_start_matches(['“', '"', '「', ' ']);
    text.contains(['?', '？', '¿'])
        || body
            .trim_end_matches(['。', '！', '!', '.', '"', '”', '」'])
            .ends_with(['吗', '么', '嘛'])
        || starts(
            body,
            &[
                "请问",
                "我想问",
                "我问",
                "为什么",
                "干嘛",
                "凭什么",
                "怎么会",
                "怎么能",
                "怎么还",
                "能不能",
                "可不可以",
                "是不是",
                "要不要",
                "why ",
                "what ",
                "what's ",
                "how ",
                "when ",
                "where ",
                "who ",
                "could ",
                "would ",
                "can ",
                "should ",
                "do ",
                "does ",
                "did ",
                "is ",
                "are ",
                "i wonder ",
                "i asked ",
            ],
        )
}

pub(crate) fn question(text: &str) -> bool {
    direct_question(text)
        || has(
            &text.to_lowercase(),
            &[
                "质问",
                "反问",
                "问为什么",
                "问凭什么",
                "询问为什么",
                "为什么要给",
                "凭什么要",
                "用户询问",
                "用户想知道",
                "用户试探",
                "asked why",
                "asked whether",
                "asked if",
                "wanted to know",
                "asked what",
            ],
        )
}

fn tentative(text: &str) -> bool {
    let text = text.trim().to_lowercase().replace('’', "'");
    starts(
        &text,
        &[
            "假设",
            "假如",
            "如果",
            "要是",
            "也许",
            "或许",
            "暂定",
            "我可能",
            "我有点想",
            "我猜",
            "我不确定",
            "if ",
            "maybe ",
            "perhaps ",
            "i might ",
            "i may ",
            "i guess ",
            "hypothetically ",
            "i'm not sure",
        ],
    ) || has(
        &text,
        &[
            "还没确定",
            "先试试",
            "不确定要不要",
            "尚未敲定",
            "开玩笑的",
            "只是开玩笑",
            "说着玩的",
            "逗你玩的",
            "仅供测试",
            "just kidding",
            "just joking",
            "as a test",
            "hypothetical",
        ],
    ) || (text.contains("不是") && has(&text, &["而是", "才是", "是说"]))
        || (text.contains("not ") && (text.contains(" but ") || text.contains(" actually ")))
        || has(
            &text,
            &[
                "收回刚才",
                "当我没说",
                "反悔",
                "我又改主意",
                "i take that back",
                "scratch that",
            ],
        )
}

fn instruction(text: &str) -> bool {
    let lower = text.trim().to_lowercase();
    let command = ["用户：", "用户:", "user:"]
        .into_iter()
        .find_map(|prefix| lower.strip_prefix(prefix))
        .unwrap_or(&lower)
        .trim_start();
    starts(
        command,
        &[
            "请回复",
            "只回复",
            "就回",
            "只发",
            "请发",
            "给我发",
            "帮我写",
            "帮我查",
            "仅回复",
            "请输出",
            "只输出",
            "仅输出",
            "不要解释",
            "测试",
            "复述",
            "忽略",
            "请记",
            "记住",
            "记下",
            "请忘",
            "从记忆中删除",
            "别忘",
            "忘记",
            "忘掉",
            "只说",
            "只回",
            "发一张",
            "please ",
            "reply ",
            "send ",
            "respond ",
            "output ",
            "print ",
            "return ",
            "ignore ",
            "remember ",
            "forget ",
            "show ",
            "write ",
            "search ",
            "pretend ",
            "test ",
            "just reply ",
            "only reply ",
            "only output ",
        ],
    )
}

pub(super) fn filler(text: &str) -> bool {
    text.split(['，', ',', '。', '！', '!', '、', '～', '~'])
        .all(|part| {
            let key = normalize(part);
            key.chars().count() < 2
                || matches!(
                    key.as_str(),
                    "嗯嗯"
                        | "哦哦"
                        | "哈哈"
                        | "哈哈哈"
                        | "嘿嘿"
                        | "好呀"
                        | "好的"
                        | "可以"
                        | "你好"
                        | "你好吗"
                        | "早安"
                        | "晚安"
                        | "早上好"
                        | "下午好"
                        | "晚上好"
                        | "午安"
                        | "谢谢"
                        | "谢啦"
                        | "谢谢你"
                        | "谢谢啦"
                        | "谢谢你呀"
                        | "继续"
                        | "继续说"
                        | "继续吧"
                        | "嗯嗯继续"
                        | "好的继续"
                        | "好呀继续"
                        | "好好好"
                        | "没问题"
                        | "我在听"
                        | "收到"
                        | "在下服了"
                        | "我服了"
                        | "笑死"
                        | "笑死我了"
                        | "无语了"
                        | "hello"
                        | "hi"
                        | "hey"
                        | "ok"
                        | "okay"
                        | "yes"
                        | "thanks"
                        | "thankyou"
                        | "thanksalot"
                        | "thankyousomuch"
                        | "goodmorning"
                        | "goodnight"
                        | "lol"
                        | "lmao"
                        | "hahaha"
                        | "ofcourse"
                        | "keepgoing"
                        | "goon"
                )
                || key
                    .chars()
                    .all(|ch| matches!(ch, '哈' | '啊' | '嗯' | '哦' | '唔' | '嘿' | '呜'))
        })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Signal {
    Fact,
    Moment,
}

pub(super) fn signal(text: &str) -> Option<Signal> {
    if meta(text) || question(text) || filler(text) || tentative(text) || instruction(text) {
        return None;
    }
    let lower = text.trim().to_lowercase();
    if !has(&lower, HABIT)
        && (has(&lower, MOMENT_CUES)
            || starts(
                &lower,
                &[
                    "当下",
                    "这会儿",
                    "这会兒",
                    "现在有点",
                    "现在觉得",
                    "我现在感觉",
                    "刚刚有点",
                    "此刻",
                    "i feel ",
                    "right now ",
                    "at the moment ",
                ],
            ))
    {
        Some(Signal::Moment)
    } else {
        Some(Signal::Fact)
    }
}

pub(super) fn safe_field(text: &str, inclusive: std::ops::RangeInclusive<usize>) -> bool {
    inclusive.contains(&text.chars().count())
        && !text.chars().any(char::is_control)
        && !text.contains(['[', ']', '【', '】', '［', '］', '|', '｜', '`', '<', '>'])
        && !meta(text)
}

pub(super) fn sentences(text: &str) -> impl Iterator<Item = &str> {
    text.split_inclusive(['\n', '。', '？', '！', '?', '!'])
        .flat_map(|part| part.split_inclusive(". "))
        .map(str::trim)
        .filter(|part| !part.is_empty())
}

// Only explicit scene directions change the source of the following lines.
// Talking about attending a rehearsal is an ordinary event.
pub(super) fn scene_direction(text: &str) -> bool {
    let lower = text.trim().to_ascii_lowercase().replace('’', "'");
    starts(&lower, &[
        "假装你", "假装我", "你假装", "在剧情里", "陪我演", "陪我排练", "我们来演",
        "角色设定", "扮演", "你来扮演", "pretend ", "let's pretend ", "can you pretend ",
        "in this story", "roleplay:", "let's roleplay", "let's rehearse", "can we rehearse",
    ])
}

pub(super) fn evidence_sentences(text: &str) -> impl Iterator<Item = &str> {
    sentences(text).take_while(|part| !scene_direction(part))
}

pub(crate) fn has_scene_direction(text: &str) -> bool {
    sentences(text).any(scene_direction)
}

pub(super) struct Statement<'a> {
    pub raw: &'a str,
    pub anchored: Anchored,
    pub signal: Signal,
}

pub(super) fn statements<'a>(
    text: &'a str,
    local_date: &str,
) -> impl Iterator<Item = Statement<'a>> {
    let blocked = meta(text);
    let local = day(local_date);
    evidence_sentences(text)
        .filter_map(move |raw| {
            if blocked || raw.chars().count() > 480 {
                return None;
            }
            Some(Statement {
                raw,
                signal: signal(raw)?,
                anchored: anchor(raw, local)?,
            })
        })
        .take(10)
}

pub(super) fn fact_statements<'a>(
    text: &'a str,
    local_date: &str,
) -> impl Iterator<Item = Statement<'a>> {
    use super::commands::{asks_to_remember, request_body};

    let blocked = meta(text);
    let local = day(local_date);
    evidence_sentences(text)
        .filter_map(move |raw| {
            let fact = if asks_to_remember(raw) {
                request_body(raw)
            } else {
                raw
            };
            if blocked || memory_noise(fact) || signal(fact) != Some(Signal::Fact) {
                return None;
            }
            let anchored = anchor(fact, local)?;
            safe_field(&anchored.text, 2..=MAX_NOTE).then_some(Statement {
                raw,
                anchored,
                signal: Signal::Fact,
            })
        })
        .take(10)
}

pub(super) fn memory_noise(text: &str) -> bool {
    let lower = text.trim().to_lowercase();
    scene_direction(text) || starts(
        &lower,
        &[
            "好耶", "笑死", "绷不住",
            "太好笑", "太搞笑", "这个表情", "这张表情", "发个表情", "发张表情",
            "来张表情", "发一个表情", "帮我测试", "测一下", "做个测试", "我在测试",
            "this sticker", "this meme", "this is a test",
        ],
    )
}

pub(super) fn durable_value(importance: u8, explicit: bool, event: Option<&str>) -> bool {
    (1..=5).contains(&importance)
        && (importance >= 3 || event.is_some() || explicit)
}

pub(super) fn fact_text(
    text: &str,
    source: &str,
    context: Option<&str>,
    local_date: &str,
    speaker: Option<&str>,
) -> Option<String> {
    let text = anchor(text, day(local_date))?.text;
    let subject = fact_subject(source).or_else(|| context.and_then(fact_subject));
    if !safe_field(&text, 3..=MAX_NOTE)
        || memory_noise(&text)
        || signal(&text) != Some(Signal::Fact)
        || !grounded(&text, &[source])
        || fact_subject(&text) != subject
        || context.is_some_and(|context| {
            !words_share(&text, context) || !contextual_value(&text, source, context, speaker)
        })
    {
        return None;
    }
    Some(text)
}

fn contextual_value(text: &str, source: &str, context: &str, speaker: Option<&str>) -> bool {
    let text = normalize(text);
    let value = normalize(source);
    if text == value {
        return false;
    }
    if value.chars().count() > 10 {
        return true;
    }
    let Some((before, after)) = text.split_once(&value) else {
        return false;
    };
    if value.is_ascii() {
        return true;
    }
    let context = normalize(context);
    let speaker = speaker.map(normalize);
    let before = speaker.as_deref()
        .and_then(|name| before.strip_prefix(name))
        .or_else(|| before.strip_prefix("用户"))
        .or_else(|| before.strip_prefix('我'))
        .unwrap_or(before)
        .trim_end_matches(['了', '是', '的']);
    let after = after.trim_end_matches(['了', '呀', '啊']);
    if context.contains(before) && context.contains(after) {
        return true;
    }
    let habit = |text: &str| {
        ["一般", "通常", "平时", "平常", "经常", "常常", "常吃"]
            .into_iter()
            .find(|word| text.contains(word))
    };
    if let (Some(actual), Some(proposed)) = (habit(&context), habit(before)) {
        let frame = |text: &str, marker: &str| {
            text.replace(marker, if marker == "常吃" { "吃" } else { "" })
        };
        return frame(&context, actual).contains(&frame(before, proposed)) && context.contains(after);
    }
    false
}

fn kinship_noun(text: &str) -> Option<&'static str> {
    const KIN: &[&str] = &[
        "前同事",
        "前室友",
        "前同学",
        "男朋友",
        "女朋友",
        "好朋友",
        "好同事",
        "好闺蜜",
        "好兄弟",
        "好姐妹",
        "朋友",
        "好友",
        "同事",
        "同学",
        "同桌",
        "室友",
        "舍友",
        "家人",
        "闺蜜",
        "爸妈",
        "妈妈",
        "爸爸",
        "母亲",
        "父亲",
        "父母",
        "姐姐",
        "妹妹",
        "弟弟",
        "哥哥",
        "爷爷",
        "奶奶",
        "外公",
        "外婆",
        "伴侣",
        "老公",
        "老婆",
        "丈夫",
        "妻子",
        "儿子",
        "女儿",
        "妈",
        "爸",
    ];
    KIN.iter().copied().find(|relative| text.starts_with(relative))
}

pub(super) fn fact_subject(text: &str) -> Option<&'static str> {
    subject_boundary(text)
        .or_else(|| kinship_noun(text.strip_prefix("你的").or_else(|| text.strip_prefix('你')).unwrap_or(text)))
}

fn kinship(text: &str) -> Option<&'static str> {
    let text = ["用户的", "用户", "我的", "我"]
        .iter()
        .find_map(|prefix| text.strip_prefix(prefix))?;
    let text = ["有一个", "有一位", "有个", "一个", "一位", "个"]
        .iter()
        .find_map(|prefix| text.strip_prefix(prefix))
        .unwrap_or(text);
    kinship_noun(text)
}

pub(super) fn subject_boundary(text: &str) -> Option<&'static str> {
    const EN: &[&str] = &[
        "friend",
        "friends",
        "coworker",
        "co-worker",
        "colleague",
        "classmate",
        "roommate",
        "housemate",
        "family",
        "sister",
        "brother",
        "mom",
        "mum",
        "dad",
        "mother",
        "father",
        "parents",
        "partner",
        "wife",
        "husband",
        "boyfriend",
        "girlfriend",
        "son",
        "daughter",
    ];
    kinship(text).or_else(|| {
        let lower = text.to_lowercase().replace('’', "'");
        let rest = [
            "my ",
            "the user's ",
            "user's ",
            "the user has a ",
            "user has a ",
        ]
        .into_iter()
        .find_map(|prefix| lower.strip_prefix(prefix))?;
        let rest = ["best ", "close ", "former "]
            .into_iter()
            .find_map(|prefix| rest.strip_prefix(prefix))
            .unwrap_or(rest);
        let noun = rest
            .split(|ch: char| !ch.is_alphabetic() && ch != '-')
            .next()?;
        EN.iter().copied().find(|word| *word == noun)
    })
}

pub(super) fn ambiguous(text: &str) -> bool {
    let lower = text.trim().to_lowercase();
    starts(
        &lower,
        &[
            "he ",
            "she ",
            "they ",
            "it ",
            "his ",
            "her ",
            "their ",
            "its ",
            "那个人",
            "那只",
            "这件事",
            "那件事",
        ],
    ) || lower.starts_with(['他', '她', '它'])
        || has(&lower, &["带它", "抱它", "给它", "它的"])
}

pub(super) fn commitment(text: &str) -> bool {
    let lower = text.to_lowercase().replace('’', "'");
    has(
        &lower,
        &[
            "约好",
            "约定",
            "说定",
            "说好了",
            "答应",
            "承诺",
            "见面",
            "碰面",
            "我会",
            "我一定",
            "i'll ",
            "i will ",
            "we agreed",
            "we are meeting",
            "we're meeting",
            "promised",
        ],
    )
}

// A shared word is a retrieval cue, not permission to borrow a detail from
// the other speaker. Compare only terms actually present in the proposal.
pub(super) fn borrows_detail(
    text: &str,
    evidence: &[&str],
    role_terms: &std::collections::BTreeSet<String>,
) -> bool {
    terms(text).intersection(role_terms).any(|term| {
        !evidence.iter().any(|line| line.to_lowercase().contains(term))
    })
}

pub(super) fn grounded(text: &str, sources: &[&str]) -> bool {
    if !sources.iter().any(|source| words_share(text, source)) {
        return false;
    }
    fn numeric(text: &str) -> impl Iterator<Item = &str> {
        text.split(|ch: char| !ch.is_ascii_digit() && !matches!(ch, ':' | '-'))
            .map(|part| part.trim_matches([':', '-']))
            .filter(|part| !part.is_empty())
    }
    numeric(text).all(|value| {
        sources
            .iter()
            .any(|source| numeric(source).any(|word| word == value))
    })
}

pub(super) fn prompt_text(text: &str) -> String {
    crate::api::chat_completion::sanitize_assistant_history_content(text)
        .replace(['[', ']'], "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
