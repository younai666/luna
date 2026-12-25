use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{params, Connection, OptionalExtension};

use crate::api::provider_config::CharacterCardDto;
use crate::api::stickers::StickerMediaDto;
use crate::memory::{now_ms, terms, DbResult, Store};
use crate::proactive_engine::secure_random_u64;

use super::{decode_sticker, COLUMNS};

const MINUTE: i64 = 60_000;
const DAY: i64 = 24 * 60 * MINUTE;

const EMOTION_NEIGHBORS: &[&[&str]] = &[
    &[
        "开心", "高兴", "快乐", "兴奋", "偷笑", "笑死", "哈哈", "大笑", "傻笑", "得意",
    ],
    &["难过", "伤心", "委屈", "哭哭", "流泪", "失落", "沮丧"],
    &["喜欢", "爱心", "心动", "亲亲", "贴贴", "宠溺"],
    &["抱抱", "安慰", "安抚", "拍拍", "摸摸头"],
    &["无语", "吐槽", "嫌弃", "尴尬", "黑线", "白眼", "汗颜"],
    &["疑惑", "困惑", "不解", "迷茫", "问号", "懵了", "发懵"],
    &["惊讶", "震惊", "吃惊", "目瞪口呆"],
    &["生气", "气愤", "愤怒", "气鼓鼓", "气炸", "暴躁", "发火"],
    &["害羞", "脸红", "腼腆", "羞涩", "不好意思"],
    &["疲惫", "困倦", "想睡", "困困", "没精神", "累了"],
    &["赞同", "支持", "鼓掌", "棒棒", "点赞", "厉害", "好耶"],
];

const VIBES: &[(&str, &[&str])] = &[
    (
        "软萌猫狗",
        &[
            "软萌", "猫狗", "猫咪", "小猫", "萌宠", "小狗", "可爱", "cute", "kitten", "puppy",
        ],
    ),
    (
        "抽象熊猫头",
        &["熊猫", "抽象", "无厘头", "沙雕", "absurd", "panda"],
    ),
    ("二次元", &["二次元", "动漫", "漫画", "anime", "manga"]),
    (
        "冷淡极简",
        &["极简", "冷淡", "克制", "冷幽默", "minimal", "deadpan"],
    ),
    (
        "阴阳怪气",
        &["阴阳", "毒舌", "嘴硬", "反讽", "sarcas", "snark"],
    ),
    ("土味", &["土味", "俗气", "乡土", "cheesy", "corny"]),
    (
        "真人影视梗",
        &["真人", "影视", "电影", "剧照", "live-action", "movie"],
    ),
];

pub(super) fn category(value: &str) -> &'static str {
    let value = value.to_lowercase();
    if let Some((name, _)) = VIBES.iter().find(|(name, _)| value.contains(name)) {
        return name;
    }
    VIBES
        .iter()
        .find(|(_, cues)| cues.iter().any(|cue| value.contains(cue)))
        .map_or("其他", |(name, _)| name)
}

#[derive(Debug)]
pub(super) struct Taste {
    pub preferred: BTreeSet<String>,
    pub avoid: BTreeSet<String>,
    pub tendency: f64,
}

fn mentions(text: &str, cues: &[&str]) -> bool {
    cues.iter().any(|cue| text.contains(cue))
}

pub(crate) fn playful_context(text: &str) -> bool {
    let lower = text.to_lowercase();
    !mentions(
        &lower,
        &[
            "别存",
            "别收藏",
            "别偷",
            "不要存",
            "别再发表情",
            "别发表情",
            "不要发表情",
            "不用发表情",
            "no sticker",
            "don't send sticker",
            "don't use sticker",
            "严肃点",
            "请认真",
            "求救",
            "去世",
            "don't save",
            "be serious",
            "passed away",
        ],
    )
}

fn persona_text(card: &CharacterCardDto) -> String {
    format!(
        "{}\n{}\n{}",
        card.description, card.character_setting, card.chat_style
    )
    .to_lowercase()
}

fn has_unnegated_cue(text: &str, cues: &[&str]) -> bool {
    for clause in text.split(['。', '！', '？', '；', '，', '.', ';', ',', '\n']) {
        for cue in cues {
            let mut search = clause;
            while let Some(pos) = search.find(cue) {
                let prefix = search[..pos].trim_end();
                let negated = [
                    "不", "并不", "不是", "并非", "算不上", "一点也不", "毫不", "没那么", "never ",
                    "not ", "isn't ", "aren't ", "no longer ",
                ]
                .iter()
                .any(|neg| prefix.ends_with(neg));
                if !negated {
                    return true;
                }
                search = &search[pos + cue.len()..];
            }
        }
    }
    false
}

fn temperament(persona: &str) -> (bool, f64) {
    let cold = has_unnegated_cue(
        persona,
        &[
            "高冷",
            "寡言",
            "不苟言笑",
            "冷淡",
            "serious",
            "aloof",
            "stoic",
        ],
    );
    let playful = has_unnegated_cue(
        persona,
        &["活泼", "俏皮", "爱开玩笑", "搞怪", "斗图", "playful"],
    );
    let tendency = if cold {
        0.48
    } else if playful {
        0.88
    } else {
        0.68
    };
    (cold, tendency)
}

pub(crate) fn usage_tendency(card: &CharacterCardDto) -> f64 {
    temperament(&persona_text(card)).1
}

fn derive_taste(card: &CharacterCardDto) -> Taste {
    let persona = persona_text(card);
    let (cold, tendency) = temperament(&persona);
    let soft = mentions(&persona, &["温柔", "软萌", "可爱", "gentle", "sweet"]);
    let mut preferred = BTreeSet::new();
    let mut avoid = BTreeSet::new();
    for clause in persona.split(['。', '！', '？', '；', '，', '.', ';', ',', '\n']) {
        let explicit_avoid = mentions(
            clause,
            &[
                "不喜欢",
                "讨厌",
                "反感",
                "不用",
                "从不",
                "不发",
                "avoid",
                "dislike",
                "hate",
            ],
        );
        for (vibe, cues) in VIBES {
            if mentions(clause, cues) {
                if explicit_avoid {
                    avoid.insert((*vibe).to_owned());
                } else {
                    preferred.insert((*vibe).to_owned());
                }
            }
        }
    }
    if cold {
        preferred.insert("冷淡极简".to_owned());
    }
    if soft && !cold {
        preferred.insert("软萌猫狗".to_owned());
    }
    preferred.retain(|vibe| !avoid.contains(vibe));
    Taste {
        preferred,
        avoid,
        tendency,
    }
}

pub(super) fn taste(store: &Store, card: &CharacterCardDto) -> DbResult<Taste> {
    let existing = store.read_with(|conn| {
        Ok(conn.query_row(
            "SELECT preferred_vibes,avoid_vibes,usage_tendency FROM role_sticker_taste WHERE card_id=?1",
            [&card.id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get(2)?)),
        ).optional()?)
    })?;
    if let Some((preferred, avoid, tendency)) = existing {
        return Ok(Taste {
            preferred: serde_json::from_str(&preferred)?,
            avoid: serde_json::from_str(&avoid)?,
            tendency,
        });
    }
    let taste = derive_taste(card);
    store.write_with(|tx| {
        tx.execute(
            "INSERT OR IGNORE INTO role_sticker_taste(card_id,preferred_vibes,avoid_vibes,
                 usage_tendency,updated_at_ms) VALUES(?1,?2,?3,?4,?5)",
            params![
                card.id,
                serde_json::to_string(&taste.preferred)?,
                serde_json::to_string(&taste.avoid)?,
                taste.tendency,
                now_ms()
            ],
        )?;
        Ok(())
    })?;
    Ok(taste)
}

pub(crate) struct StickerQuery {
    pub keyword: String,
    pub allow_slot: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct StickerMood {
    pub tone: crate::living_timeline::MoodTone,
    pub energy: crate::living_timeline::Energy,
}

#[derive(Default)]
pub(crate) struct StickerMenu {
    pub labels: Vec<String>,
    ids: Vec<String>,
    style: BTreeMap<String, f64>,
    mood: Option<StickerMood>,
}

enum Search<'a> {
    Suggest(&'a str),
    Keyword(&'a str),
    Exact(&'a str),
}

struct Candidate {
    score: f64,
    emotion: String,
    vibe: String,
    usage: Option<String>,
    media: StickerMediaDto,
}

impl StickerMenu {
    // Numbers belong to this request, never to the mutable gallery order.
    pub(crate) fn suggest(
        conn: &Connection,
        card: &CharacterCardDto,
        context: &str,
        excluded: &[String],
        style: BTreeMap<String, f64>,
    ) -> DbResult<Self> {
        Self::suggest_with_mood(conn, card, context, excluded, style, None)
    }

    pub(crate) fn suggest_with_mood(
        conn: &Connection,
        card: &CharacterCardDto,
        context: &str,
        excluded: &[String],
        style: BTreeMap<String, f64>,
        mood: Option<StickerMood>,
    ) -> DbResult<Self> {
        let mut menu = Self {
            style,
            mood,
            ..Self::default()
        };
        let mut seen = BTreeSet::new();
        let choices = rank(
            conn,
            &card.id,
            &derive_taste(card),
            Search::Suggest(context),
            excluded,
            now_ms(),
            &menu.style,
            menu.mood,
        )?;
        for item in choices {
            if !seen.insert((item.emotion.clone(), item.vibe.clone())) {
                continue;
            }
            let Some(id) = item.media.sticker_id else {
                continue;
            };
            let description: String = item
                .media
                .description
                .as_deref()
                .unwrap_or_default()
                .chars()
                .take(24)
                .collect();
            menu.ids.push(id);
            let mut label = format!("{}:{}·{}", menu.ids.len(), item.emotion, item.vibe);
            if let Some(usage) = item.usage {
                label.push('·');
                label.push_str(&usage);
            }
            menu.labels.push(format!("{label}·{description}"));
            if menu.ids.len() == 4 {
                break;
            }
        }
        Ok(menu)
    }

    pub(crate) fn retrieve(
        &self,
        store: &Store,
        card: &CharacterCardDto,
        query: &StickerQuery,
        excluded: &[String],
    ) -> DbResult<Option<StickerMediaDto>> {
        let keyword = query.keyword.trim();
        let request = if keyword.bytes().all(|b| b.is_ascii_digit()) {
            let Some(id) = keyword
                .parse::<usize>()
                .ok()
                .filter(|_| query.allow_slot)
                .and_then(|slot| slot.checked_sub(1))
                .and_then(|index| self.ids.get(index))
            else {
                return Ok(None);
            };
            Search::Exact(id)
        } else {
            Search::Keyword(keyword)
        };
        let taste = taste(store, card)?;
        let matches = store.read_with(|conn| {
            rank(
                conn,
                &card.id,
                &taste,
                request,
                excluded,
                now_ms(),
                &self.style,
                self.mood,
            )
        })?;
        let mut draw = random_unit() * matches.iter().map(|item| item.score).sum::<f64>();
        for item in matches {
            draw -= item.score;
            if draw <= 0.0 {
                return Ok(Some(item.media));
            }
        }
        Ok(None)
    }
}

#[allow(clippy::too_many_arguments)]
fn rank(
    conn: &Connection,
    card: &str,
    taste: &Taste,
    request: Search<'_>,
    excluded: &[String],
    now: i64,
    style: &BTreeMap<String, f64>,
    mood: Option<StickerMood>,
) -> DbResult<Vec<Candidate>> {
    let suggesting = matches!(request, Search::Suggest(_));
    let (keyword, id) = match request {
        Search::Suggest(text) => (
            text.trim()
                .chars()
                .take(240)
                .collect::<String>()
                .to_lowercase(),
            None,
        ),
        Search::Keyword(text) => (text.trim().to_lowercase(), None),
        Search::Exact(id) => (String::new(), Some(id)),
    };
    let tokens = terms::terms(&keyword);
    let query_vibe = category(&keyword);
    let neighbors: Vec<_> = EMOTION_NEIGHBORS
        .iter()
        .copied()
        .filter(|cues| mentions(&keyword, cues))
        .collect();
    let qualified = COLUMNS
        .split(',')
        .map(|column| format!("s.{}", column.trim()))
        .collect::<Vec<_>>()
        .join(",");
    let mut query = conn.prepare_cached(&format!(
        "SELECT {qualified},coalesce(s.vibe,''),coalesce(s.emotion,''),s.tags,f.terms,
            coalesce(p.affinity,0),p.stolen_at_ms,p.last_sent_at_ms
         FROM stickers s LEFT JOIN ai_stickers_fts f ON f.rowid=s.rowid
         LEFT JOIN role_sticker_pocket p ON p.sticker_id=s.sticker_id AND p.card_id=?1
         WHERE s.library_scope='ai' AND s.tagged_at_ms IS NOT NULL AND s.emotion<>'含义不明'
           AND (p.last_sent_at_ms IS NULL OR p.last_sent_at_ms<=?2)
           AND (?3 IS NULL OR s.sticker_id=?3)
         ORDER BY s.sticker_id",
    ))?;
    let mut rows = query.query(params![card, now - 45 * MINUTE, id])?;
    let mut best_tier = 0;
    let mut scored = Vec::new();
    while let Some(row) = rows.next()? {
        let sticker = decode_sticker(row)?;
        let vibe: String = row.get(11)?;
        if taste.avoid.contains(&vibe) || excluded.contains(&sticker.sticker_id) {
            continue;
        }

        let emotion: String = row.get(12)?;
        if id.is_some() {
            return Ok(vec![Candidate {
                score: 1.0,
                emotion,
                vibe,
                usage: None,
                media: sticker.media(),
            }]);
        }
        let tags = row
            .get::<_, Option<String>>(13)?
            .map(|json| serde_json::from_str::<Vec<String>>(&json))
            .transpose()?
            .unwrap_or_default();
        let fields = tags
            .iter()
            .map(String::as_str)
            .chain(std::iter::once(emotion.as_str()));
        let exact_label = !keyword.is_empty()
            && fields
                .clone()
                .any(|label| label.eq_ignore_ascii_case(&keyword));
        let phrase_match = !keyword.is_empty()
            && fields
                .chain(sticker.description.as_deref())
                .any(|label| label.to_lowercase().contains(&keyword));
        let indexed: Option<String> = row.get(14)?;
        let matching = indexed
            .as_deref()
            .into_iter()
            .flat_map(str::split_whitespace)
            .filter(|term| tokens.contains(*term))
            .count();
        let coverage = matching as f64 / tokens.len().max(1) as f64;
        let related_emotion = neighbors
            .iter()
            .any(|cues| mentions(&emotion, cues) || tags.iter().any(|tag| mentions(tag, cues)));
        let related_style = query_vibe != "其他" && vibe == query_vibe;
        // A visual style or a shared object alone cannot establish the joke.
        let sensitive = matches!(vibe.as_str(), "抽象熊猫头" | "阴阳怪气" | "土味");
        let sensitive_penalty = if sensitive && sticker.description.as_deref() != Some(keyword.as_str()) {
            1.2
        } else {
            0.0
        };
        if !suggesting {
            let tier = if exact_label || phrase_match {
                3
            } else if related_emotion {
                2
            } else if matching >= 2 && coverage >= 0.6 && neighbors.is_empty() && !related_style {
                1
            } else {
                continue;
            };
            if tier < best_tier {
                continue;
            }
            if tier > best_tier {
                best_tier = tier;
                scored.clear();
            }
        }

        let lexical = 5.0 * coverage
            + 0.4 * matching.min(6) as f64
            + 2.0 * f64::from(exact_label)
            + f64::from(phrase_match)
            + 1.5 * f64::from(related_emotion)
            + f64::from(related_style);
        let affinity: f64 = row.get(15)?;
        let stolen: Option<i64> = row.get(16)?;
        let sent: Option<i64> = row.get(17)?;
        let freshness = stolen.map_or(0.0, |at| {
            1.65 * (1.0 - (now - at).max(0) as f64 / (2 * DAY) as f64).max(0.0)
        });
        let cooldown = sent.map_or(0.0, |at| {
            (1.0 - (now - at) as f64 / (12 * 60 * MINUTE) as f64).max(0.0)
        });
        let variety = if suggesting {
            random_unit()
                - 1.5 * f64::from(sensitive && !related_style && !taste.preferred.contains(&vibe))
        } else {
            0.0
        };
        let mood_bias = mood_adjustment(mood, &emotion, &vibe, suggesting);
        let upset_penalty = if suggesting
            && mood.is_some_and(|m| m.tone == crate::living_timeline::MoodTone::Upset)
            && (matches!(vibe.as_str(), "抽象熊猫头" | "阴阳怪气" | "土味")
                || mentions(&emotion, &["开心", "高兴", "兴奋", "偷笑", "笑死", "哈哈", "大笑", "得意"]))
        {
            2.0
        } else {
            0.0
        };
        let score = 3.0
            + lexical
            + variety
            + affinity
            + freshness
            + mood_bias
            + f64::from(taste.preferred.contains(&vibe))
            + style.get(&vibe).copied().unwrap_or_default()
            - cooldown
            - sensitive_penalty
            - upset_penalty;
        let usage = tags.into_iter().find(|tag| {
            tag != &emotion
                && tag.chars().count() <= 6
                && !sticker
                    .description
                    .as_deref()
                    .is_some_and(|desc| desc.contains(tag))
        });
        scored.push(Candidate {
            score: score.max(0.25),
            emotion,
            vibe,
            usage,
            media: sticker.media(),
        });
    }
    scored.sort_by(|a, b| b.score.total_cmp(&a.score));
    if !suggesting {
        scored.truncate(3);
    }
    Ok(scored)
}

pub(super) fn random_unit() -> f64 {
    (secure_random_u64() >> 11) as f64 / (1_u64 << 53) as f64
}

pub(crate) fn record_delivery(conn: &Connection, card: &str, id: &str, at: i64) -> DbResult<()> {
    let changed = conn.execute(
        "INSERT INTO role_sticker_pocket(card_id,sticker_id,affinity,last_sent_at_ms)
         SELECT ?1,sticker_id,0.1,?3 FROM stickers WHERE sticker_id=?2 AND library_scope='ai'
         ON CONFLICT(card_id,sticker_id) DO UPDATE SET last_sent_at_ms=excluded.last_sent_at_ms
         WHERE last_sent_at_ms IS NULL OR last_sent_at_ms<excluded.last_sent_at_ms",
        params![card, id, at],
    )?;
    if changed > 0 {
        conn.execute(
            "UPDATE stickers SET use_count=use_count+1,last_used_at_ms=max(coalesce(last_used_at_ms,0),?2)
             WHERE sticker_id=?1 AND library_scope='ai'",
            params![id,at],
        )?;
        conn.execute(
            "INSERT OR IGNORE INTO sticker_history_labels(sha256,emotion,vibe,description,tags)
             SELECT sha256,emotion,vibe,description,tags FROM stickers
             WHERE sticker_id=?1 AND tagged_at_ms IS NOT NULL",
            [id],
        )?;
    }
    Ok(())
}

pub(crate) fn feedback(
    store: &Store,
    card: &str,
    id: &str,
    message_id: &str,
    text: &str,
    replied_with_sticker: bool,
) -> DbResult<()> {
    let text = text.to_lowercase();
    let delta = if mentions(
        &text,
        &[
            "别发",
            "不喜欢",
            "难看",
            "不好笑",
            "别用",
            "stop sending",
            "don't like",
        ],
    ) {
        -0.45
    } else if mentions(
        &text,
        &[
            "哈哈",
            "笑死",
            "好可爱",
            "喜欢这张",
            "有梗",
            "lmao",
            "lol",
            "😂",
            "🤣",
        ],
    ) {
        0.25
    } else if replied_with_sticker {
        0.12
    } else {
        return Ok(());
    };
    store.write_with(|tx| {
        tx.execute(
            "UPDATE role_sticker_pocket SET affinity=max(-1.5,min(2.0,affinity+?4)),last_feedback_message_id=?3
             WHERE card_id=?1 AND sticker_id=?2 AND last_feedback_message_id IS NOT ?3
               AND last_sent_at_ms>?5",
            params![card,id,message_id,delta,now_ms()-DAY],
        )?;
        Ok(())
    })
}

fn mood_adjustment(mood: Option<StickerMood>, emotion: &str, vibe: &str, suggesting: bool) -> f64 {
    if !suggesting {
        return 0.0;
    }
    let Some(mood) = mood else {
        return 0.0;
    };
    use crate::living_timeline::{Energy, MoodTone};
    let mut delta = 0.0;
    match mood.tone {
        MoodTone::Upset => {
            if mentions(emotion, &["抱抱", "安慰", "安抚", "拍拍", "摸摸头", "委屈", "难过", "伤心"]) {
                delta += 1.2;
            }
            if vibe == "软萌猫狗" {
                delta += 0.4;
            }
        }
        MoodTone::Reflective => {
            if mentions(emotion, &["抱抱", "安慰", "疲惫", "困倦", "害羞"]) || vibe == "冷淡极简" {
                delta += 0.5;
            }
            if matches!(vibe, "抽象熊猫头" | "土味") {
                delta -= 0.8;
            }
        }
        MoodTone::Excited => {
            if mentions(emotion, &["开心", "高兴", "快乐", "兴奋", "好耶", "赞同", "鼓掌", "棒棒"]) {
                delta += 0.7;
            }
        }
        MoodTone::Neutral => {}
    }
    match mood.energy {
        Energy::Low => {
            if mentions(emotion, &["疲惫", "困倦", "想睡", "困困", "抱抱"]) {
                delta += 0.6;
            }
            if matches!(vibe, "抽象熊猫头" | "土味") {
                delta -= 0.5;
            }
        }
        Energy::High => {
            if mentions(emotion, &["兴奋", "开心", "好耶", "大笑"]) {
                delta += 0.4;
            }
        }
        Energy::Normal => {}
    }
    delta
}

#[cfg(test)]
pub(super) fn ranked_ids(
    conn: &Connection,
    card: &CharacterCardDto,
    keyword: &str,
    excluded: &[String],
    now: i64,
) -> Vec<String> {
    rank(
        conn,
        &card.id,
        &derive_taste(card),
        Search::Keyword(keyword),
        excluded,
        now,
        &BTreeMap::new(),
        None,
    )
    .unwrap()
    .into_iter()
    .map(|item| item.media.sticker_id.unwrap())
    .collect()
}
