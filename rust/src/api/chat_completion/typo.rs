use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use crate::api::group_chat::is_serious_or_sad;
use crate::memory::question;

use super::group::{GroupPiece, GroupPieceKind};
use super::segmentation::Delivery;

const MIN_INTERVAL: u32 = 30;
const INTERVAL_SPAN: u32 = 16; // 30..=45

// Common everyday Chinese homophone / near-homophone IME slips (never names or places).
const TYPO_TABLE: &[(&str, &str, &str)] = &[
    ("时候", "时后", "候"),
    ("其实", "其时", "实"),
    ("觉得", "觉的", "得"),
    ("应该", "因该", "应"),
    ("好像", "好象", "像"),
    ("这么", "这莫", "么"),
    ("怎么", "怎莫", "么"),
    ("现在", "见在", "现"),
    ("马上", "马山", "上"),
    ("开心", "开新", "心"),
    ("喜欢", "喜还", "欢"),
    ("吃饭", "吃反", "饭"),
    ("下班", "下办", "班"),
    ("今天", "今添", "天"),
    ("明天", "明添", "天"),
    ("晚上", "晚山", "上"),
    ("出去", "出气", "去"),
    ("回家", "会家", "回"),
    ("看看", "看坎", "看"),
    ("休息", "修息", "休"),
    ("感觉", "感决", "觉"),
    ("知道", "知到", "道"),
    ("意思", "意四", "思"),
    ("问题", "问提", "题"),
    ("打算", "打蒜", "算"),
    ("东西", "东四", "西"),
    ("一点", "一典", "点"),
    ("最近", "最进", "近"),
    ("实在", "是在", "实"),
    ("已经", "己经", "已"),
    ("肯定", "肯顶", "定"),
    ("准备", "准背", "备"),
    ("刚才", "刚彩", "才"),
    ("麻烦", "麻反", "烦"),
    ("厉害", "利害", "厉"),
    ("确实", "确是", "实"),
    ("估计", "姑计", "估"),
    ("顺便", "顺边", "便"),
    ("大概", "大该", "概"),
    ("本来", "本莱", "来"),
    ("反正", "反政", "正"),
    ("或者", "或着", "者"),
    ("稍微", "稍为", "微"),
    ("突然", "突燃", "然"),
    ("终于", "终与", "于"),
    ("认真", "认镇", "真"),
    ("一般", "一班", "般"),
    ("清楚", "清处", "楚"),
    ("记得", "记的", "得"),
    ("期待", "起待", "期"),
    ("周末", "周未", "末"),
    ("咖啡", "咖非", "啡"),
    ("奶茶", "奶查", "茶"),
    ("天气", "天起", "气"),
    ("睡觉", "睡教", "觉"),
    ("早点", "早典", "点"),
    ("聊天", "聊添", "天"),
    ("拍照", "拍招", "照"),
    ("电影", "电景", "影"),
    ("外卖", "外买", "卖"),
    ("快递", "快弟", "递"),
    ("手机", "手几", "机"),
    ("电脑", "电闹", "脑"),
    ("朋友", "朋有", "友"),
    ("同事", "同是", "事"),
    ("老板", "老班", "板"),
    ("地铁", "地帖", "铁"),
    ("公交", "公教", "交"),
    ("散步", "散不", "步"),
    ("跑步", "跑不", "步"),
    ("买菜", "买才", "菜"),
    ("做饭", "做反", "饭"),
    ("水果", "水过", "果"),
    ("零食", "零时", "食"),
    ("游戏", "游细", "戏"),
    ("音乐", "音跃", "乐"),
    ("照片", "招片", "照"),
    ("可爱", "可哀", "爱"),
    ("好玩", "好万", "玩"),
    ("不错", "不措", "错"),
    ("没事", "没是", "事"),
    ("可以", "可已", "以"),
    ("需要", "需药", "要"),
    ("虽然", "虽燃", "然"),
    ("因为", "因位", "为"),
    ("所以", "所已", "以"),
    ("如果", "如过", "果"),
    ("还是", "还时", "是"),
    ("然后", "然候", "后"),
    ("居然", "居燃", "然"),
    ("竟然", "竟燃", "然"),
    ("果然", "过燃", "然"),
    ("幸好", "性好", "幸"),
    ("正好", "政好", "正"),
    ("刚好", "刚号", "好"),
    ("有点", "有典", "点"),
    ("非常", "非长", "常"),
    ("特别", "特列", "别"),
    ("容易", "容意", "易"),
    ("简单", "简丹", "单"),
    ("舒服", "舒福", "服"),
    ("热闹", "热恼", "闹"),
    ("奇怪", "奇改", "怪"),
    ("放心", "方心", "放"),
    ("小心", "小新", "心"),
    ("决定", "决顶", "定"),
    ("相信", "相新", "信"),
    ("希望", "希忘", "望"),
    ("担心", "担新", "心"),
    ("办法", "办发", "法"),
    ("机会", "机回", "会"),
    ("时间", "时件", "间"),
    ("地方", "地访", "方"),
    ("原因", "原音", "因"),
    ("结果", "结过", "果"),
    ("情况", "情宽", "况"),
    ("习惯", "习贯", "惯"),
    ("变化", "变话", "化"),
    ("消息", "消西", "息"),
    ("声音", "声因", "音"),
    ("味道", "味到", "道"),
    ("颜色", "严色", "颜"),
    ("衣服", "衣福", "服"),
    ("鞋子", "鞋字", "子"),
    ("眼镜", "眼晴", "镜"),
    ("钥匙", "药匙", "钥"),
    ("钱包", "前包", "钱"),
    ("耳机", "耳几", "机"),
    ("充电", "充典", "电"),
    ("屏幕", "平幕", "屏"),
    ("信号", "新号", "信"),
    ("网络", "网洛", "络"),
    ("空调", "空条", "调"),
    ("窗户", "窗护", "户"),
    ("枕头", "阵头", "枕"),
    ("被子", "备子", "被"),
    ("洗澡", "洗早", "澡"),
    ("刷牙", "刷呀", "牙"),
    ("头发", "头法", "发"),
    ("肚子", "肚字", "子"),
];

#[derive(Debug)]
struct ScopeCooldown {
    casual_bubbles: u32,
    next_interval: u32,
}

impl ScopeCooldown {
    fn new(seed: u8) -> Self {
        Self {
            casual_bubbles: 0,
            next_interval: MIN_INTERVAL + u32::from(seed) % INTERVAL_SPAN,
        }
    }
}

#[derive(Default, Debug)]
pub(super) struct TypoCooldowns {
    scopes: HashMap<String, ScopeCooldown>,
}

impl TypoCooldowns {
    fn observe_casual_bubble(&mut self, scope: &str, seed: u8) -> bool {
        let state = self
            .scopes
            .entry(scope.to_owned())
            .or_insert_with(|| ScopeCooldown::new(seed));
        state.casual_bubbles += 1;
        state.casual_bubbles >= state.next_interval
    }

    fn reset(&mut self, scope: &str, seed: u8) {
        self.scopes.insert(scope.to_owned(), ScopeCooldown::new(seed));
    }
}

static COOLDOWNS: LazyLock<Mutex<TypoCooldowns>> = LazyLock::new(Mutex::default);

pub(super) struct TypoOutcome {
    pub replaced: String,
    pub correction_bubble: Option<String>,
}

fn core_end(text: &str) -> usize {
    text.trim_end_matches(|ch: char| "。！？!?.~～…，,、 \t".contains(ch))
        .len()
}

fn is_eligible_bubble(text: &str) -> bool {
    let chars = text.chars().count();
    if !(6..=25).contains(&chars) {
        return false;
    }
    if text.contains([
        ':', '：', '`', '{', '}', '=', '/', '<', '>', '\\', '[', ']', '【', '】', '@', '＠', '*',
    ]) || text.chars().any(|ch| ch.is_ascii_digit())
    {
        return false;
    }
    let lower = text.to_lowercase();
    if lower.contains("http") || lower.contains("www.") {
        return false;
    }
    !is_serious_or_sad(text) && !question(text)
}

fn find_interior_match(text: &str, blocked_names: &[&str]) -> Option<(usize, &'static str, &'static str, &'static str)> {
    let end = core_end(text);
    if end == 0 {
        return None;
    }
    let name_spans: Vec<(usize, usize)> = blocked_names
        .iter()
        .map(|name| name.trim())
        .filter(|name| name.chars().count() >= 2)
        .flat_map(|name| text.match_indices(name).map(move |(at, _)| (at, at + name.len())))
        .collect();
    for &(word, typo, fix) in TYPO_TABLE {
        for (at, _) in text.match_indices(word) {
            let word_end = at + word.len();
            if at == 0 || word_end >= end {
                continue;
            }
            let overlaps_name = name_spans
                .iter()
                .any(|&(ns, ne)| at < ne && word_end > ns);
            if !overlaps_name {
                return Some((at, word, typo, fix));
            }
        }
    }
    None
}

fn apply_typo_to_bubble(
    cooldowns: &mut TypoCooldowns,
    scope: &str,
    user_text: &str,
    bubble: &str,
    blocked_names: &[&str],
    roll: u8,
) -> Option<TypoOutcome> {
    if is_serious_or_sad(user_text) || question(user_text) || !is_eligible_bubble(bubble) {
        return None;
    }
    if !cooldowns.observe_casual_bubble(scope, roll) {
        return None;
    }
    let (at, word, typo, fix) = find_interior_match(bubble, blocked_names)?;
    cooldowns.reset(scope, roll.wrapping_mul(31).wrapping_add(7));
    let mut replaced = String::with_capacity(bubble.len() + typo.len());
    replaced.push_str(&bubble[..at]);
    replaced.push_str(typo);
    replaced.push_str(&bubble[at + word.len()..]);
    let correction_bubble = (roll & 1 == 1).then(|| format!("*{fix}"));
    Some(TypoOutcome {
        replaced,
        correction_bubble,
    })
}

pub(super) fn maybe_apply_dm(
    card_id: &str,
    user_text: &str,
    blocked_names: &[&str],
    delivery: &mut Delivery,
    roll: u8,
) {
    if is_serious_or_sad(user_text)
        || question(user_text)
        || delivery.segments.iter().any(|seg| is_serious_or_sad(seg))
    {
        return;
    }
    let scope = format!("dm:{card_id}");
    let mut guard = COOLDOWNS.lock().expect("typo cooldowns");
    for index in 0..delivery.segments.len() {
        let Some(outcome) = apply_typo_to_bubble(
            &mut guard,
            &scope,
            user_text,
            &delivery.segments[index],
            blocked_names,
            roll,
        ) else {
            continue;
        };
        delivery.segments[index] = outcome.replaced;
        if let Some(correction) = outcome.correction_bubble {
            let insert_at = (index + 1) as u32;
            for quote in &mut delivery.segment_quotes {
                if let Some(seg_idx) = &mut quote.segment_index {
                    if *seg_idx >= insert_at {
                        *seg_idx += 1;
                    }
                }
            }
            if let Some(recall) = &mut delivery.recall_directive {
                if recall.preceding_segments >= insert_at {
                    recall.preceding_segments += 1;
                }
            }
            delivery.segments.insert(index + 1, correction);
        }
        delivery.reply_text = delivery
            .segments
            .iter()
            .chain(&delivery.post_image_segments)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n");
        break;
    }
}

pub(in crate::api) fn maybe_apply_group(
    group_id: &str,
    user_text: &str,
    blocked_names: &[&str],
    pieces: &mut Vec<GroupPiece>,
    roll: u8,
) {
    if is_serious_or_sad(user_text)
        || question(user_text)
        || pieces
            .iter()
            .any(|piece| piece.is_text() && is_serious_or_sad(&piece.content))
    {
        return;
    }
    let scope = format!("group:{group_id}");
    let mut guard = COOLDOWNS.lock().expect("typo cooldowns");
    for index in 0..pieces.len() {
        if !pieces[index].is_text() || pieces[index].recalled {
            continue;
        }
        let Some(outcome) = apply_typo_to_bubble(
            &mut guard,
            &scope,
            user_text,
            &pieces[index].content,
            blocked_names,
            roll,
        ) else {
            continue;
        };
        pieces[index].content = outcome.replaced;
        if let Some(correction) = outcome.correction_bubble {
            pieces.insert(
                index + 1,
                GroupPiece {
                    content: correction,
                    reply_to: None,
                    kind: GroupPieceKind::Text,
                    recalled: false,
                },
            );
        }
        break;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_serious_questions_numbers_code_names_and_sentence_edges() {
        let mut tracker = TypoCooldowns::default();
        for _ in 0..50 {
            assert!(apply_typo_to_bubble(
                &mut tracker,
                "s",
                "我今天真的好难过",
                "现在我觉得应该休息一下",
                &[],
                0,
            )
            .is_none());
            assert!(apply_typo_to_bubble(
                &mut tracker,
                "s",
                "为什么这样？",
                "现在我觉得应该休息一下",
                &[],
                0,
            )
            .is_none());
            assert!(apply_typo_to_bubble(
                &mut tracker,
                "s",
                "随便聊聊",
                "3点半的时候记得去买奶茶",
                &[],
                0,
            )
            .is_none());
            assert!(apply_typo_to_bubble(
                &mut tracker,
                "s",
                "随便聊聊",
                "看看这个 `code` 现在怎么样",
                &[],
                0,
            )
            .is_none());
            assert!(apply_typo_to_bubble(
                &mut tracker,
                "s",
                "随便聊聊",
                "太短啦",
                &[],
                0,
            )
            .is_none());
            assert!(apply_typo_to_bubble(
                &mut tracker,
                "s",
                "随便聊聊",
                "这是一个超过二十五个字的长句子用来确认不会触发客户端拼音手滑逻辑",
                &[],
                0,
            )
            .is_none());
        }
        // Exhaust cooldown with an eligible line; sentence start/end words and blocked names must still be skipped.
        for _ in 0..46 {
            tracker.observe_casual_bubble("edge", 0);
        }
        assert!(apply_typo_to_bubble(
            &mut tracker,
            "edge",
            "随便聊聊",
            "时候不早先散啦",
            &[],
            0,
        )
        .is_none());
        assert!(apply_typo_to_bubble(
            &mut tracker,
            "edge",
            "随便聊聊",
            "先忙完正事这时候。",
            &[],
            0,
        )
        .is_none());
        assert!(apply_typo_to_bubble(
            &mut tracker,
            "edge",
            "随便聊聊",
            "昨天周开心来家里坐了会",
            &["周开心"],
            0,
        )
        .is_none());
    }

    #[test]
    fn enforces_30_to_45_bubble_cooldown_and_50_percent_correction_split() {
        let mut tracker = TypoCooldowns::default();
        // seed = 0 => next_interval = 30. First 29 casual bubbles must not fire.
        for i in 0..29 {
            let out = apply_typo_to_bubble(
                &mut tracker,
                "dm:c1",
                "周末天气真好",
                "我现在觉得喝杯咖啡很舒服",
                &[],
                0,
            );
            assert!(out.is_none(), "bubble {i} fired too early");
        }
        // 30th bubble fires; roll=0 => no correction bubble (50% uncorrected).
        let first = apply_typo_to_bubble(
            &mut tracker,
            "dm:c1",
            "周末天气真好",
            "我现在觉得喝杯咖啡很舒服",
            &[],
            0,
        )
        .expect("30th casual bubble should fire");
        assert!(first.replaced.contains("觉的") || first.replaced.contains("感决") || first.replaced.contains("咖非") || first.replaced.contains("舒福") || first.replaced.contains("这莫") || first.replaced.contains("时候") || first.replaced != "我现在觉得喝杯咖啡很舒服");
        assert!(first.correction_bubble.is_none());

        // After reset, must wait at least 30 more casual bubbles.
        for _ in 0..29 {
            assert!(apply_typo_to_bubble(
                &mut tracker,
                "dm:c1",
                "周末天气真好",
                "我现在觉得喝杯咖啡很舒服",
                &[],
                1,
            )
            .is_none());
        }
        // Keep feeding until next_interval (<= 45) fires with odd roll => emits *correction bubble.
        let mut second = None;
        for _ in 0..17 {
            if let Some(hit) = apply_typo_to_bubble(
                &mut tracker,
                "dm:c1",
                "周末天气真好",
                "我现在觉得喝杯咖啡很舒服",
                &[],
                1,
            ) {
                second = Some(hit);
                break;
            }
        }
        let second = second.expect("should fire within 30..=45 casual bubbles");
        let fix = second.correction_bubble.expect("odd roll emits correction bubble");
        assert!(fix.starts_with('*'));
        assert!(fix.chars().count() <= 3);
    }
}
