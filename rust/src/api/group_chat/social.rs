use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use ring::digest::{digest, SHA256};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::{GroupDetailsDto, GroupMentionDto};
use crate::api::provider_config::{display_name_for_card, CharacterCardDto};
use crate::memory::DbResult;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Event {
    Invite,
    Settings,
    Pat,
    Leave,
}

impl Event {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Invite => "invite",
            Self::Settings => "settings",
            Self::Pat => "pat",
            Self::Leave => "leave",
        }
    }

    pub(super) fn parse(value: &str) -> Option<Self> {
        match value {
            "invite" => Some(Self::Invite),
            "settings" => Some(Self::Settings),
            "pat" => Some(Self::Pat),
            "leave" => Some(Self::Leave),
            _ => None,
        }
    }
}

pub(super) fn mentions(content: &str, actor: &str, group: &GroupDetailsDto) -> Vec<GroupMentionDto> {
    mention_matches(content, actor, group)
        .into_iter()
        .map(|item| {
            let label = &content[item.bytes.clone()];
            let start = content[..item.bytes.start].encode_utf16().count() as u32;
            GroupMentionDto {
                label: label.into(),
                card_id: item.card.map(str::to_owned),
                is_user: item.user,
                start,
                end: start + label.encode_utf16().count() as u32,
            }
        })
        .collect()
}

pub(super) fn mention_ranges(
    content: &str,
    actor: &str,
    group: &GroupDetailsDto,
) -> Vec<Range<usize>> {
    mention_matches(content, actor, group)
        .into_iter()
        .map(|item| item.bytes)
        .collect()
}

struct Mention<'a> {
    bytes: Range<usize>,
    card: Option<&'a str>,
    user: bool,
}

/// A nickname is atomic for layout and only an unambiguous match can ping someone.
fn mention_matches<'a>(content: &str, actor: &str, group: &'a GroupDetailsDto) -> Vec<Mention<'a>> {
    let mut markers = content.match_indices(['@', '＠']).peekable();
    if markers.peek().is_none() {
        return Vec::new();
    }
    let mut names: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for member in &group.members {
        if !member.nickname.is_empty() {
            names.entry(&member.nickname).or_default().push(&member.card_id);
        }
    }
    let mut people = names.into_iter().map(|(name, cards)| {
        (name, (cards.len() == 1).then(|| cards[0]), false)
    }).collect::<Vec<_>>();
    people.push(("你", None, true));
    if group.effective_user_name != "你" {
        people.push((&group.effective_user_name, None, true));
    }
    people.sort_by_key(|(name, _, user)| std::cmp::Reverse((name.len(), *user)));
    let mut found = Vec::new();
    let mut skip_until = 0;
    for (offset, marker) in markers {
        if offset < skip_until || content[..offset].chars().next_back().is_some_and(ascii_identifier) {
            continue;
        }
        let remainder = &content[offset + marker.len()..];
        let Some((name, card, user)) = people.iter().find(|(name, _, _)| {
            remainder.strip_prefix(*name).is_some_and(|tail| {
                tail.chars().next().is_none_or(|ch| !ch.is_alphanumeric() && ch != '_')
            })
        }) else { continue; };
        let end = offset + marker.len() + name.len();
        skip_until = end;
        if *card == Some(actor) || !user && card.is_none() {
            continue;
        }
        // An explicit @你 always addresses the user. A shared exact name is
        // ambiguous, so avoid pinging the wrong member or haptics by guessing.
        if *name != "你" && people.iter().any(|(other, _, is_user)| other == name && is_user != user) {
            continue;
        }
        found.push(Mention {
            bytes: offset..end,
            card: *card,
            user: *user,
        });
    }
    found
}

fn ascii_identifier(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_' || ch == '.'
}

use super::formatter::matching_close as matching_mention_close;

fn is_mention_trailing_punct(ch: char) -> bool {
    ch.is_ascii_punctuation()
        || matches!(
            ch,
            '，' | '。' | '！' | '？' | '：' | '；' | '、' | '“' | '”' | '‘' | '’' | '（' | '）'
                | '【' | '】' | '［' | '］' | '《' | '》' | '〈' | '〉' | '—' | '…' | '·' | '～'
                | '「' | '」' | '『' | '』'
        )
}

/// Unwraps paired brackets tightly wrapping a valid `@mention` (e.g. `[@林溪]`, `[[@林溪]]`,
/// `【@林溪】`), restoring a bare `@mention` without touching ordinary prose brackets.
pub(super) fn unwrap_bracketed_mentions(content: &str, actor: &str, group: &GroupDetailsDto) -> String {
    let matches = mention_matches(content, actor, group);
    if matches.is_empty() {
        return content.to_owned();
    }
    let mut out = String::new();
    let mut cursor = 0usize;
    for item in matches {
        let before = &content[cursor..item.bytes.start];
        let after = &content[item.bytes.end..];
        let mut wrapped = None;
        for depth in [2usize, 1usize] {
            let mut opens = before.chars().rev();
            let mut left_len = 0usize;
            let mut expected_closes = Vec::with_capacity(depth);
            for _ in 0..depth {
                if let Some(ch) = opens.next().filter(|c| matching_mention_close(*c).is_some()) {
                    left_len += ch.len_utf8();
                    expected_closes.push(matching_mention_close(ch).unwrap());
                } else {
                    expected_closes.clear();
                    break;
                }
            }
            if expected_closes.len() != depth {
                continue;
            }
            let mut right_len = 0usize;
            let mut closes = after.chars();
            let matched = expected_closes.iter().all(|&expected| {
                if closes.next() == Some(expected) {
                    right_len += expected.len_utf8();
                    true
                } else {
                    false
                }
            });
            if matched {
                wrapped = Some((item.bytes.start - left_len, item.bytes.end + right_len));
                break;
            }
        }
        let Some((left_start, right_end)) = wrapped else {
            continue;
        };
        if out.is_empty() {
            out.reserve(content.len());
        }
        out.push_str(&content[cursor..left_start]);
        out.push_str(&content[item.bytes.clone()]);
        if let Some(next) = content[right_end..].chars().next() {
            if !next.is_whitespace() && !is_mention_trailing_punct(next) {
                out.push(' ');
            }
        }
        cursor = right_end;
    }
    if cursor == 0 {
        return content.to_owned();
    }
    out.push_str(&content[cursor..]);
    out
}

pub(super) fn mentioned_cards(tags: &[GroupMentionDto]) -> Vec<String> {
    let mut seen = BTreeSet::new();
    tags.iter().filter_map(|tag| tag.card_id.as_ref()).filter(|id| seen.insert(*id)).cloned().collect()
}

pub(super) fn casual_mentions<'a>(
    content: &str,
    actor: &str,
    group: &'a GroupDetailsDto,
) -> Vec<&'a str> {
    let mut hits = group.members.iter()
        .filter(|member| member.nickname.chars().count() >= 2)
        .flat_map(|member| {
            content.match_indices(&member.nickname)
                .map(move |(start, name)| (start, start + name.len(), member))
        })
        .collect::<Vec<_>>();
    hits.sort_unstable_by_key(|(start, end, _)| (*start, std::cmp::Reverse(*end)));
    let mut through = 0;
    let mut seen = BTreeSet::new();
    let mut targets = Vec::new();
    for (start, end, member) in hits {
        if start < through {
            continue;
        }
        through = end;
        let name = &member.nickname;
        if member.card_id == actor || name == &group.effective_user_name
            || group.members.iter().filter(|peer| peer.nickname == *name).count() != 1
        {
            continue;
        }
        let (before, after) = (&content[..start], &content[end..]);
        if before.ends_with(['@', '＠']) {
            continue;
        }
        let touches_word = before.chars().next_back().is_some_and(ascii_identifier)
            || after.chars().next().is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_');
        let edge = |c: char| !c.is_alphanumeric() && c != '_';
        let starts_name = before.chars().next_back().is_none_or(edge)
            || ["问", "找", "听", "让", "和", "跟", "给", "像", "是", "谢谢", "连"]
                .iter().any(|cue| before.ends_with(cue));
        let ends_name = after.chars().next().is_none_or(edge)
            || ["你", "说", "刚", "这", "也", "又", "可", "都", "的", "在", "来", "别", "呢", "呀", "啊", "吧"]
                .iter().any(|cue| after.starts_with(cue));
        if !touches_word && starts_name && ends_name && seen.insert(member.card_id.as_str()) {
            targets.push(member.card_id.as_str());
        }
    }
    targets
}

pub(super) fn peer_targets<'a>(
    row: &'a super::GroupMessageDto,
    actor: &str,
    group: &'a GroupDetailsDto,
) -> impl Iterator<Item = &'a str> {
    row.mentioned_card_ids.iter().map(String::as_str)
        .chain(casual_mentions(&row.content, actor, group))
}

pub(crate) fn persona_hash(card: &CharacterCardDto) -> String {
    // Keep the exact 9-field Beta 0.2.1 SHA-256 layout when `relationship_baseline`
    // is empty so existing cards stay current after upgrading without a migration.
    let bytes = if card.relationship_baseline.trim().is_empty() {
        serde_json::to_vec(&[
            &card.name, &card.remark_name, &card.description, &card.character_setting,
            &card.scene, &card.chat_style, &card.advanced_prompt, &card.opening_statement,
            &card.marks,
        ])
    } else {
        serde_json::to_vec(&[
            &card.name, &card.remark_name, &card.description, &card.character_setting,
            &card.relationship_baseline, &card.scene, &card.chat_style, &card.advanced_prompt,
            &card.opening_statement, &card.marks,
        ])
    }
    .expect("persona text serializes to JSON");
    digest(&SHA256, &bytes).as_ref().iter().map(|byte| format!("{byte:02x}")).collect()
}

const DAY: i64 = 24 * 60 * 60_000;

fn decay(now: i64, at: i64) -> f64 {
    (-(now.saturating_sub(at).max(0) as f64) / (7 * DAY) as f64).exp()
}

const NEUTRAL: f64 = 0.5;

pub(super) fn activity_weights(db: &Connection, group: &str, now: i64) -> DbResult<BTreeMap<String, i32>> {
    let mut statement = db.prepare_cached(
        "SELECT card_id,participation_ema,participation_at_ms,turns_seen FROM chat_group_members WHERE group_id=?1",
    )?;
    let rows = statement.query_map([group], |row| {
        let card: String = row.get(0)?;
        let weight: f64 = row.get(1)?;
        let at: i64 = row.get(2)?;
        let turns: u32 = row.get(3)?;
        let freshness = 5_u32.saturating_sub(turns) as i32;
        let learned = ((weight - NEUTRAL) * decay(now, at) * 18.0).round() as i32;
        Ok((card, freshness + learned))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(super) fn record_participation(
    db: &Connection, group: &str, card: &str, now: i64, observation: f64,
) -> DbResult<()> {
    let prior = db.prepare_cached(
        "SELECT participation_ema,participation_at_ms FROM chat_group_members WHERE group_id=?1 AND card_id=?2",
    )?.query_row(params![group, card], |row| Ok((row.get::<_, f64>(0)?, row.get(1)?))).optional()?;
    if let Some((weight, at)) = prior {
        let decayed = NEUTRAL + (weight - NEUTRAL) * decay(now, at);
        let updated = decayed + 0.12 * (observation - decayed);
        db.prepare_cached(
            "UPDATE chat_group_members SET participation_ema=?3,participation_at_ms=?4 WHERE group_id=?1 AND card_id=?2",
        )?.execute(params![group, card, updated, now])?;
    }
    Ok(())
}

#[derive(Serialize, Deserialize)]
struct StyleWeight { weight: f64, at: i64 }

fn style(db: &Connection, group: &str, card: &str) -> DbResult<BTreeMap<String, StyleWeight>> {
    let raw: Option<String> = db.prepare_cached(
        "SELECT style_ema_json FROM chat_group_members WHERE group_id=?1 AND card_id=?2",
    )?.query_row(params![group, card], |row| row.get(0)).optional()?;
    raw.map(|json| serde_json::from_str(&json).map_err(Into::into)).transpose().map(Option::unwrap_or_default)
}

pub(super) fn style_weights(db: &Connection, group: &str, card: &str, now: i64) -> DbResult<BTreeMap<String, f64>> {
    Ok(style(db, group, card)?.into_iter().map(|(name, item)| (name, item.weight * decay(now, item.at))).collect())
}

pub(super) fn record_style(db: &Connection, group: &str, card: &str, sha: &str, now: i64) -> DbResult<()> {
    let vibe: Option<String> = db.prepare_cached(
        "SELECT vibe FROM sticker_history_labels WHERE sha256=?1 AND vibe<>''",
    )?.query_row([sha], |row| row.get(0)).optional()?;
    let Some(vibe) = vibe else { return Ok(()); };
    let mut weights = style(db, group, card)?;
    let prior = weights.get(&vibe).map_or(0.0, |item| item.weight * decay(now, item.at));
    weights.insert(vibe, StyleWeight { weight: prior + 0.10 * (0.65 - prior), at: now });
    db.prepare_cached("UPDATE chat_group_members SET style_ema_json=?3 WHERE group_id=?1 AND card_id=?2")?
        .execute(params![group, card, serde_json::to_string(&weights)?])?;
    Ok(())
}

pub(crate) fn refresh_persona(
    db: &Connection, card: &CharacterCardDto, previous_hash: Option<&str>, now: i64,
) -> DbResult<()> {
    let next = persona_hash(card);
    let previous: Option<String> = db.prepare_cached(
        "SELECT persona_hash FROM character_persona_versions WHERE card_id=?1",
    )?.query_row([&card.id], |row| row.get(0)).optional()?;
    let changed = previous.as_deref().or(previous_hash).is_some_and(|prior| prior != next);
    if !changed && previous.is_some() { return Ok(()); }
    db.prepare_cached("INSERT INTO character_persona_versions(card_id,persona_hash) VALUES(?1,?2)
        ON CONFLICT(card_id) DO UPDATE SET persona_hash=excluded.persona_hash")?
        .execute(params![card.id, next])?;
    if !changed { return Ok(()); }

    let description = [&card.description, &card.character_setting, &card.chat_style].into_iter()
        .find(|value| !value.trim().is_empty()).map_or("", String::as_str);
    let mut groups = db.prepare_cached("SELECT group_id FROM chat_group_members WHERE card_id=?1")?;
    let groups = groups.query_map([&card.id], |row| row.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
    for group in groups {
        let mut styles = style(db, &group, &card.id)?;
        for item in styles.values_mut() {
            item.weight *= 0.3 * decay(now, item.at);
            item.at = now;
        }
        db.prepare_cached(
            "UPDATE chat_group_members SET nickname=?3,role_summary=?4,persona_hash=?5,
             participation_ema=0.5+(participation_ema-0.5)*0.3, participation_at_ms=?6,
             style_ema_json=?7,turns_seen=min(turns_seen,2) WHERE group_id=?1 AND card_id=?2",
        )?.execute(params![group, card.id, display_name_for_card(card), super::storage::bounded(description, 40),
            next, now, serde_json::to_string(&styles)?])?;
    }
    db.execute("DELETE FROM character_daily_plans WHERE card_id=?1", [&card.id])?;
    db.execute("DELETE FROM character_live_states WHERE card_id=?1", [&card.id])?;
    db.execute("DELETE FROM role_sticker_taste WHERE card_id=?1", [&card.id])?;
    crate::memory::expressions::clear_card_expressions(db, &card.id)?;
    db.execute(
        "UPDATE role_memory SET revoice_pending=1 WHERE card_id=?1 AND deleted=0",
        [&card.id],
    )?;
    Ok(())
}
