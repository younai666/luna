use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{params, Connection, OptionalExtension, Row, Transaction};
use serde::{Deserialize, Serialize};

use super::*;
use crate::api::provider_config::{all_character_cards_snapshot, clean_nickname, display_name_for_card, user_nickname};
use crate::background_inbox::unique_id;
use crate::living_timeline::resolve_local_clock;
use crate::memory::{group_dialogue_context, group_recent_threads, now_ms, terms, DbResult, ExpressionHabit, GroupDialogueContext, RecallQuery};

const MESSAGE: &str = "position,message_id,sender_card_id,sender_name,content,mentions_json,
    reactions_json,sticker_id,sticker_desc,sticker_media_json,photo_count,reply_to_message_id,
    sent_at_ms,local_date,local_offset_minutes,recalled,message_kind='system_event',photo_desc";
const SUMMARY: &str = "group_id,name,announcement,created_at_ms,updated_at_ms,
    (SELECT count(*) FROM chat_group_members WHERE group_id=g.group_id),user_group_nickname";
const MAX_MEMBERS: usize = 10;
const PAGE_LIMIT: u32 = 200;

#[flutter_rust_bridge::frb(ignore)]
#[derive(Default, Serialize)]
pub(super) struct SocialContext {
    #[serde(flatten)]
    recall: GroupDialogueContext,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    lore: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    relations: Vec<MemberImpression>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    earlier_exchanges: Vec<serde_json::Value>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) recent_voice_senders: Vec<String>,
    #[serde(skip)]
    pub(super) expressions: Vec<ExpressionHabit>,
}

#[flutter_rust_bridge::frb(ignore)]
#[derive(Serialize)]
struct MemberImpression {
    member: String,
    impression: String,
}

impl SocialContext {
    #[flutter_rust_bridge::frb(ignore)]
    pub(super) fn is_empty(&self) -> bool {
        self.recall.is_empty()
            && self.lore.is_empty()
            && self.relations.is_empty()
            && self.earlier_exchanges.is_empty()
            && self.recent_voice_senders.is_empty()
            && self.expressions.is_empty()
    }
}

pub(super) fn social_context(
    db: &Connection,
    group: &str,
    card: &str,
    today: &str,
    query: &RecallQuery,
) -> DbResult<SocialContext> {
    let recall = group_dialogue_context(db, card, group, today, query)?;
    let mut lore = db.prepare_cached(
        "SELECT content FROM group_lore WHERE group_id=?1 ORDER BY updated_at_ms DESC,lore_id LIMIT 5",
    )?;
    let lore = lore.query_map([group], |row| row.get(0))?.collect::<Result<_, _>>()?;
    let mut relations = db.prepare_cached(
        "SELECT m.nickname,r.impression FROM group_member_relations r
         JOIN chat_group_members m ON m.group_id=r.group_id AND m.card_id=r.to_card_id
         WHERE r.group_id=?1 AND r.from_card_id=?2 ORDER BY r.updated_at_ms DESC,r.to_card_id LIMIT 8",
    )?;
    let relations: Vec<_> = relations.query_map(params![group, card], |row| {
        Ok(MemberImpression { member: row.get(0)?, impression: row.get(1)? })
    })?.collect::<Result<_, _>>()?;
    // A directed impression and a past exchange are different evidence. Read
    // the latter from live rows so recalls and clears also remove the example.
    let mut earlier_exchanges = Vec::new();
    if !relations.is_empty() {
        let mut history = db.prepare_cached(
            "WITH own AS MATERIALIZED (
                SELECT group_id,reply_to_message_id,local_date,content,message_id,position
                FROM group_messages WHERE group_id=?1 AND sender_card_id=?2 AND recalled=0
                AND sender_card_id IS NOT NULL AND message_kind='chat' AND local_date<?3
                ORDER BY sent_at_ms DESC LIMIT 64
             ) SELECT own.local_date,m.nickname,substr(q.content,1,48),substr(own.content,1,48)
             FROM own JOIN group_messages q ON q.group_id=own.group_id AND q.message_id=own.reply_to_message_id
             JOIN group_member_relations r ON r.group_id=q.group_id AND r.from_card_id=?2 AND r.to_card_id=q.sender_card_id
             JOIN chat_group_members m ON m.group_id=q.group_id AND m.card_id=q.sender_card_id
             WHERE q.recalled=0 AND q.message_kind='chat' AND q.content<>'' AND own.content<>''
             AND NOT EXISTS (SELECT 1 FROM hidden_group_memory_sources h WHERE h.card_id=?2 AND h.group_id=?1
                             AND h.message_id IN (q.message_id,own.message_id))
             ORDER BY own.position DESC LIMIT 1",
        )?;
        if let Some(exchange) = history.query_row(params![group,card,today], |row| {
            Ok(serde_json::json!({"day":row.get::<_,String>(0)?,"member":row.get::<_,String>(1)?,
                "said":row.get::<_,String>(2)?,"my_reply":row.get::<_,String>(3)?}))
        }).optional()? { earlier_exchanges.push(exchange); }
    }
    Ok(SocialContext {
        earlier_exchanges,
        recent_voice_senders: Vec::new(),
        recall,
        lore,
        relations,
        expressions: Vec::new(),
    })
}

pub(super) fn director_relations(db: &Connection, group: &str) -> DbResult<Vec<(String, String, String)>> {
    let mut statement = db.prepare_cached(
        "SELECT from_card_id,to_card_id,impression FROM group_member_relations
         WHERE group_id=?1 ORDER BY updated_at_ms DESC,from_card_id,to_card_id",
    )?;
    let rows = statement.query_map([group], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(super) fn create(
    store: &Store,
    name: String,
    announcement: String,
    members: Vec<GroupMemberInput>,
) -> DbResult<GroupDetailsDto> {
    if !(2..=MAX_MEMBERS).contains(&members.len()) {
        return Err("建群需要 2 至 10 张角色卡".into());
    }
    let distinct: BTreeSet<_> = members.iter().map(|member| member.card_id.trim()).collect();
    if distinct.len() != members.len() {
        return Err("群成员重复".into());
    }
    let name = group_name(&name)?;
    let announcement = bounded(&announcement, 2_000);
    let id = unique_id("group");
    let now = now_ms();
    store.write_with(|tx| {
        tx.execute(
            "INSERT INTO chat_groups(group_id,name,announcement,created_at_ms,updated_at_ms)
             VALUES(?1,?2,?3,?4,?4)",
            params![id, name, announcement, now],
        )?;
        for member in members {
            insert_member(tx, &id, member, now)?;
        }
        details(tx, &id)
    })
}

pub(super) fn update(
    store: &Store,
    id: &str,
    name: String,
    announcement: String,
) -> DbResult<GroupDetailsDto> {
    Ok(update_with_event(store, id, name, announcement, None)?.details)
}

pub(super) fn update_with_event(
    store: &Store, id: &str, name: String, announcement: String, offset: Option<i32>,
) -> DbResult<GroupMutationDto> {
    let name = group_name(&name)?;
    let announcement = bounded(&announcement, 2_000);
    store.write_with(|tx| {
        let before = summary(tx, id)?;
        let changed_name = name != before.name;
        let changed_announcement = announcement != before.announcement;
        if !changed_name && !changed_announcement {
            return Ok(GroupMutationDto { details: details(tx, id)?, event: None });
        }
        let now = now_ms();
        tx.execute(
            "UPDATE chat_groups SET name=?2,announcement=?3,updated_at_ms=max(updated_at_ms+1,?4)
             WHERE group_id=?1",
            params![id, name, announcement, now],
        )?;
        let details = details(tx, id)?;
        let actor = &details.effective_user_name;
        let event = offset.map(|offset| {
            let text = match (changed_name, changed_announcement) {
                (true, true) => format!("{actor}修改群名为“{name}”并更新了群公告"),
                (true, false) => format!("{actor}修改群名为“{name}”"),
                (false, _) => format!("{actor}更新了群公告"),
            };
            insert_event(tx, id, &details, social::Event::Settings, text, vec![], now, offset)
        }).transpose()?;
        Ok(GroupMutationDto { details, event })
    })
}

#[cfg(test)]
pub(super) fn add_member(
    store: &Store,
    id: &str,
    member: GroupMemberInput,
) -> DbResult<GroupDetailsDto> {
    Ok(add_members(store, id, vec![member], None)?.details)
}

pub(super) fn add_members(
    store: &Store, id: &str, members: Vec<GroupMemberInput>, offset: Option<i32>,
) -> DbResult<GroupMutationDto> {
    store.write_with(|tx| {
        let count = summary(tx, id)?.member_count as usize;
        if members.len() > MAX_MEMBERS - count {
            return Err("群成员已达 10 人".into());
        }
        if members.is_empty() {
            return Ok(GroupMutationDto { details: details(tx, id)?, event: None });
        }
        let now = now_ms();
        let mut cards = Vec::new();
        let mut names = Vec::new();
        for member in members {
            cards.push(member.card_id.trim().to_owned());
            names.push(insert_member(tx, id, member, now)?);
        }
        touch(tx, id, now)?;
        let details = details(tx, id)?;
        let event = offset.map(|offset| {
            let names = names.iter().map(|name| format!("“{name}”")).collect::<Vec<_>>().join("、");
            let text = format!("{}邀请{names}加入了群聊", details.effective_user_name);
            insert_event(tx, id, &details, social::Event::Invite, text, cards, now, offset)
        }).transpose()?;
        Ok(GroupMutationDto { details, event })
    })
}

#[cfg(test)]
pub(super) fn remove_member(store: &Store, id: &str, card: &str) -> DbResult<GroupDetailsDto> {
    Ok(remove_members(store, id, &[card.to_owned()], None)?.details)
}

pub(super) fn remove_members(
    store: &Store, id: &str, cards: &[String], offset: Option<i32>,
) -> DbResult<GroupMutationDto> {
    store.write_with(|tx| {
        let before = details(tx, id)?;
        let removing = before.members.iter().filter(|member| cards.contains(&member.card_id)).collect::<Vec<_>>();
        if removing.is_empty() {
            return Ok(GroupMutationDto { details: before, event: None });
        }
        if offset.is_some() && before.members.len() - removing.len() < 2 {
            return Err("至少保留 2 位群友".into());
        }
        let now = now_ms();
        for member in &removing {
            let card = &member.card_id;
            tx.execute("DELETE FROM chat_group_members WHERE group_id=?1 AND card_id=?2", params![id, card])?;
            tx.execute("DELETE FROM group_member_relations WHERE group_id=?1 AND (from_card_id=?2 OR to_card_id=?2)", params![id, card])?;
        }
        touch(tx, id, now)?;
        let details = details(tx, id)?;
        let event = offset.map(|offset| {
            let names = removing.iter().map(|member| format!("“{}”", member.nickname)).collect::<Vec<_>>().join("、");
            insert_event(tx, id, &details, social::Event::Leave, format!("{names}离开了群聊"), vec![], now, offset)
        }).transpose()?;
        Ok(GroupMutationDto { details, event })
    })
}

pub(super) fn remove_card_memberships(db: &Connection, card: &str) -> DbResult<()> {
    db.execute(
        "UPDATE chat_groups SET updated_at_ms=max(updated_at_ms+1,?2)
         WHERE group_id IN (SELECT group_id FROM chat_group_members WHERE card_id=?1)",
        params![card, now_ms()],
    )?;
    db.execute("DELETE FROM chat_group_members WHERE card_id=?1", [card])?;
    db.execute("DELETE FROM character_persona_versions WHERE card_id=?1", [card])?;
    db.execute(
        "DELETE FROM group_member_relations WHERE from_card_id=?1 OR to_card_id=?1",
        [card],
    )?;
    Ok(())
}

fn insert_member(db: &Connection, group: &str, member: GroupMemberInput, now: i64) -> DbResult<String> {
    let card_id = member.card_id.trim();
    // Check cards while holding the SQLite writer lock. Card deletion cleans
    // memberships in the same writer queue after updating the card library.
    let card = all_character_cards_snapshot()
        .into_iter()
        .find(|card| card.id == card_id)
        .ok_or("未找到对应的角色卡")?;
    let nickname = bounded(&member.nickname, 28);
    let nickname = if nickname.is_empty() {
        display_name_for_card(&card)
    } else {
        nickname
    };
    if db.execute(
        "INSERT INTO chat_group_members(group_id,card_id,nickname,role_summary,joined_at_ms,persona_hash)
         VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(group_id,card_id) DO NOTHING",
        params![
            group,
            card_id,
            nickname,
            bounded(&member.role_summary, 40),
            now,
            social::persona_hash(&card),
        ],
    )? == 0
    {
        return Err("群成员重复".into());
    }
    Ok(nickname)
}

fn group_name(name: &str) -> DbResult<String> {
    let name = bounded(name, 64);
    if name.is_empty() {
        return Err("请输入群名称".into());
    }
    Ok(name)
}

pub(super) fn bounded(value: &str, length: usize) -> String {
    value.trim().chars().take(length).collect()
}

fn decode_summary(row: &Row<'_>) -> rusqlite::Result<GroupSummaryDto> {
    Ok(GroupSummaryDto {
        group_id: row.get(0)?,
        name: row.get(1)?,
        announcement: row.get(2)?,
        created_at_ms: row.get(3)?,
        updated_at_ms: row.get(4)?,
        member_count: row.get(5)?,
        user_group_nickname: row.get(6)?,
    })
}

fn summary(db: &Connection, id: &str) -> DbResult<GroupSummaryDto> {
    db.prepare_cached(&format!(
        "SELECT {SUMMARY} FROM chat_groups g WHERE group_id=?1 AND deleted=0"
    ))?
    .query_row([id], decode_summary)
    .optional()?
    .ok_or_else(|| "群聊不存在".into())
}

pub(super) fn list(db: &Connection) -> DbResult<Vec<GroupSummaryDto>> {
    let mut query = db.prepare_cached(&format!(
        "SELECT {SUMMARY} FROM chat_groups g WHERE deleted=0 ORDER BY updated_at_ms DESC,group_id"
    ))?;
    let rows = query.query_map([], decode_summary)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(super) fn details(db: &Connection, id: &str) -> DbResult<GroupDetailsDto> {
    let group = summary(db, id)?;
    let mut query = db.prepare_cached(
        "SELECT card_id,nickname,role_summary,last_spoke_at_ms,joined_at_ms
         FROM chat_group_members WHERE group_id=?1 ORDER BY card_id",
    )?;
    let members = query
        .query_map([id], |row| {
            Ok(GroupMemberDto {
                card_id: row.get(0)?,
                nickname: row.get(1)?,
                role_summary: row.get(2)?,
                last_spoke_at_ms: row.get(3)?,
                joined_at_ms: row.get(4)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    let effective_user_name = preferred_user_name(&group.user_group_nickname, &user_nickname());
    Ok(GroupDetailsDto { group, members, effective_user_name })
}

pub(super) fn preferred_user_name(local: &str, global: &str) -> String {
    [local, global].into_iter().find(|value| !value.is_empty()).unwrap_or("你").to_owned()
}

pub(super) fn set_user_nickname(store: &Store, id: &str, nickname: &str) -> DbResult<GroupDetailsDto> {
    let nickname = clean_nickname(nickname);
    store.write_with(|tx| {
        require_group(tx, id)?;
        tx.execute("UPDATE chat_groups SET user_group_nickname=?2 WHERE group_id=?1", params![id, nickname])?;
        details(tx, id)
    })
}

pub(super) fn is_member(db: &Connection, group: &str, card: &str) -> DbResult<bool> {
    Ok(db
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM chat_group_members WHERE group_id=?1 AND card_id=?2)",
        )?
        .query_row(params![group, card], |row| row.get(0))?)
}

pub(super) fn member_name(db: &Connection, group: &str, card: &str) -> DbResult<Option<String>> {
    Ok(db
        .prepare_cached("SELECT nickname FROM chat_group_members WHERE group_id=?1 AND card_id=?2")?
        .query_row(params![group, card], |row| row.get(0))
        .optional()?)
}

pub(super) fn require_group(db: &Connection, group: &str) -> DbResult<()> {
    let found: bool = db
        .prepare_cached("SELECT EXISTS(SELECT 1 FROM chat_groups WHERE group_id=?1 AND deleted=0)")?
        .query_row([group], |row| row.get(0))?;
    if !found {
        return Err("群聊不存在".into());
    }
    Ok(())
}

fn touch(db: &Connection, id: &str, now: i64) -> DbResult<()> {
    db.execute(
        "UPDATE chat_groups SET updated_at_ms=max(updated_at_ms+1,?2) WHERE group_id=?1",
        params![id, now],
    )?;
    Ok(())
}

pub(super) fn clear(db: &Connection, group: &str, delete: bool) -> DbResult<()> {
    let at = now_ms();
    if delete {
        if db.execute(
            "UPDATE chat_groups SET deleted=1,updated_at_ms=max(updated_at_ms+1,?2) WHERE group_id=?1",
            params![group, at],
        )? == 0 {
            return Err("群聊不存在".into());
        }
        db.execute("DELETE FROM chat_group_members WHERE group_id=?1", [group])?;
        db.execute("DELETE FROM group_lore WHERE group_id=?1", [group])?;
        db.execute("DELETE FROM group_member_relations WHERE group_id=?1", [group])?;
        db.execute("DELETE FROM learned_expressions WHERE scope_type='group' AND scope_id=?1", [group])?;
    } else {
        require_group(db, group)?;
        db.execute(
            "UPDATE chat_group_members SET last_spoke_at_ms=NULL WHERE group_id=?1",
            [group],
        )?;
        touch(db, group, at)?;
    }
    db.execute(
        "UPDATE chat_groups SET observed_position=0,observation_epoch=observation_epoch+1,
               retained_position=0,history_cut_position=0,recent_threads='[]' WHERE group_id=?1",
        [group],
    )?;
    Store::detach_group_evidence(db, group, at)?;
    db.execute("DELETE FROM group_active_turns WHERE group_id=?1", [group])?;
    db.execute("DELETE FROM group_messages WHERE group_id=?1", [group])?;
    proactive::clear(db, group, delete, at)?;
    Ok(())
}

#[flutter_rust_bridge::frb(ignore)]
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Mentions {
    cards: Vec<String>,
    all: bool,
    #[serde(default)]
    user: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tags: Option<Vec<GroupMentionDto>>,
}

fn decode_json<T: serde::de::DeserializeOwned>(row: &Row<'_>, index: usize) -> rusqlite::Result<T> {
    serde_json::from_str(row.get_ref(index)?.as_str()?).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(index, rusqlite::types::Type::Text, Box::new(e))
    })
}

fn decode_message(row: &Row<'_>) -> rusqlite::Result<GroupMessageDto> {
    let sender_card_id: Option<String> = row.get(2)?;
    let content: String = row.get(4)?;
    let mentions: Mentions = decode_json(row, 5)?;
    let reactions: BTreeMap<String, String> = decode_json(row, 6)?;
    let sticker_desc: Option<String> = row.get(8)?;
    let mut sticker: Option<StickerMediaDto> = match row.get_ref(9)? {
        rusqlite::types::ValueRef::Null => None,
        _ => Some(decode_json(row, 9)?),
    };
    if let Some(media) = &mut sticker {
        media.description.clone_from(&sticker_desc);
    }
    Ok(GroupMessageDto {
        position: row.get(0)?,
        message_id: row.get(1)?,
        content: if sender_card_id.is_some() {
            crate::api::chat_completion::clean_assistant_display(&content)
        } else {
            content
        },
        sender_card_id,
        sender_name: row.get(3)?,
        mentioned_card_ids: mentions.cards,
        is_mention_all: mentions.all,
        is_system_event: row.get(16)?,
        mentions_user: mentions.user,
        mention_tags: mentions.tags,
        reactions: reactions
            .into_iter()
            .map(|(card_id, emoji)| GroupReactionDto { card_id, emoji, message_id: None })
            .collect(),
        sticker_id: row.get(7)?,
        sticker_desc,
        sticker,
        photo_count: row.get(10)?,
        photo_desc: row.get(17)?,
        reply_to_message_id: row.get(11)?,
        sent_at_ms: row.get(12)?,
        local_date: row.get(13)?,
        local_offset_minutes: row.get(14)?,
        recalled: row.get(15)?,
    })
}

pub(super) fn message(db: &Connection, group: &str, id: &str) -> DbResult<Option<GroupMessageDto>> {
    Ok(db
        .prepare_cached(&format!(
            "SELECT {MESSAGE} FROM group_messages WHERE group_id=?1 AND message_id=?2"
        ))?
        .query_row(params![group, id], decode_message)
        .optional()?)
}

pub(super) fn unread(db: &Connection, group: &str, through: Option<&str>) -> DbResult<GroupUnreadDto> {
    let (first_message_id, mentions_user) = db.prepare_cached(
        "WITH unread AS (
            SELECT message_id,position,mentions_json FROM group_messages
            WHERE group_id=?1 AND sender_card_id IS NOT NULL AND message_kind='chat' AND recalled=0
              AND position > coalesce((SELECT position FROM group_messages WHERE group_id=?1 AND message_id=?2),0)
          )
          SELECT (SELECT message_id FROM unread ORDER BY position LIMIT 1),
                 EXISTS(SELECT 1 FROM unread WHERE json_extract(mentions_json,'$.user')=1)",
    )?.query_row(params![group, through], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(GroupUnreadDto { first_message_id, mentions_user })
}

pub(super) fn older_proactive_quote(db: &Connection, group: &str, card: &str, at: i64, roll: u64) -> DbResult<Option<GroupMessageDto>> {
    let mut rows = db.prepare_cached(&format!(
        "SELECT {MESSAGE} FROM group_messages WHERE group_id=?1 AND message_kind='chat' AND recalled=0
         AND sender_card_id IS NOT ?2 AND sent_at_ms BETWEEN ?3 AND ?4 ORDER BY sent_at_ms DESC LIMIT 16",
    ))?;
    let candidates = rows.query_map(params![group, card, at - 48 * 60 * 60_000, at - 2 * 60 * 60_000], decode_message)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok((!candidates.is_empty()).then(|| candidates[(roll as usize) % candidates.len()].clone()))
}

pub(super) fn mergeable_user_message(
    db: &Connection,
    group: &str,
    turn: &str,
    user_position: i64,
    id: &str,
) -> DbResult<Option<GroupMessageDto>> {
    let mut stmt = db.prepare_cached(&format!(
        "SELECT {MESSAGE} FROM group_messages source
         WHERE source.group_id=?1 AND source.message_id=?2
           AND source.sender_card_id IS NULL AND source.message_kind='chat' AND source.recalled=0 AND source.position<?3
           AND (source.turn_id=?4 OR NOT EXISTS (
               SELECT 1 FROM group_messages reply
               WHERE reply.group_id=source.group_id AND reply.turn_id=source.turn_id
                 AND reply.sender_card_id IS NOT NULL
           ))",
    ))?;
    Ok(stmt
        .query_row(params![group, id, user_position, turn], decode_message)
        .optional()?)
}

pub(super) fn page(
    db: &Connection,
    group: &str,
    before: Option<i64>,
    limit: u32,
) -> DbResult<Vec<GroupMessageDto>> {
    require_group(db, group)?;
    let mut stmt = db.prepare_cached(&format!(
        "SELECT {MESSAGE} FROM group_messages WHERE group_id=?1 AND position<?2
         ORDER BY position DESC LIMIT ?3"
    ))?;
    let rows = stmt.query_map(
        params![
            group,
            before.unwrap_or(i64::MAX),
            limit.clamp(1, PAGE_LIMIT)
        ],
        decode_message,
    )?;
    let mut messages = rows.collect::<Result<Vec<_>, _>>()?;
    messages.reverse();
    Ok(messages)
}

pub(super) struct PromptWindow {
    pub messages: Vec<GroupMessageDto>,
    pub recent_threads: Vec<String>,
}

pub(super) fn prompt_window(db: &Transaction<'_>, group: &str) -> DbResult<PromptWindow> {
    let (start, threads): (i64, String) = db.prepare_cached(
        "SELECT max(retained_position, history_cut_position),recent_threads FROM chat_groups WHERE group_id=?1 AND deleted=0",
    )?.query_row([group], |row| Ok((row.get(0)?, row.get(1)?)))?;
    let mut stmt = db.prepare_cached(&format!(
        "SELECT {MESSAGE} FROM group_messages WHERE group_id=?1 AND position>=?2 ORDER BY position"
    ))?;
    let messages = stmt.query_map(params![group, start], decode_message)?
        .collect::<Result<_, _>>()?;
    Ok(PromptWindow { messages, recent_threads: group_recent_threads(db, group, &threads)? })
}

pub(super) fn advance_history_cut(db: &Connection, group: &str) -> DbResult<()> {
    let start: i64 = db.prepare_cached(
        "SELECT max(retained_position, history_cut_position) FROM chat_groups WHERE group_id=?1 AND deleted=0",
    )?.query_row([group], |row| row.get(0))?;
    let mut stmt = db.prepare_cached(&format!(
        "SELECT {MESSAGE} FROM group_messages WHERE group_id=?1 AND position>=?2 ORDER BY position"
    ))?;
    let messages: Vec<GroupMessageDto> = stmt
        .query_map(params![group, start], decode_message)?
        .collect::<Result<_, _>>()?;
    if let Some(cut) = super::formatter::hysteresis_cut_position(&messages) {
        if cut > start {
            db.prepare_cached(
                "UPDATE chat_groups SET history_cut_position=max(history_cut_position,?2) WHERE group_id=?1",
            )?
            .execute(params![group, cut])?;
        }
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn search(
    db: &Connection,
    group: &str,
    query: &str,
    limit: u32,
) -> DbResult<Vec<GroupMessageDto>> {
    search_filtered(db, group, query, None, limit)
}

pub(super) fn search_filtered(
    db: &Connection, group: &str, query: &str, sender: Option<&str>, limit: u32,
) -> DbResult<Vec<GroupMessageDto>> {
    require_group(db, group)?;
    let expression = terms::terms(&bounded(query, 200))
        .into_iter()
        .take(16)
        .map(|term| format!("\"{term}\""))
        .collect::<Vec<_>>()
        .join(" AND ");
    if expression.is_empty() && (sender.is_none() || !query.trim().is_empty()) {
        return Ok(Vec::new());
    }
    let matches = if expression.is_empty() {
        "?2=''"
    } else {
        "row_id IN (SELECT rowid FROM group_messages_fts WHERE group_messages_fts MATCH ?2)"
    };
    let mut stmt = db.prepare_cached(&format!(
        "SELECT {MESSAGE} FROM group_messages WHERE group_id=?1 AND message_kind='chat' AND recalled=0
         AND {matches} AND (?4 IS NULL OR sender_card_id=?4) ORDER BY position DESC LIMIT ?3"
    ))?;
    let rows = stmt.query_map(
        params![group, expression, limit.clamp(1, PAGE_LIMIT), sender],
        decode_message,
    )?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(super) fn insert(
    db: &Connection,
    group: &str,
    turn: &str,
    mut message: GroupMessageDto,
) -> DbResult<GroupMessageDto> {
    message.position = db
        .prepare_cached("SELECT coalesce(max(position),0)+1 FROM group_messages WHERE group_id=?1")?
        .query_row([group], |row| row.get(0))?;
    let mentions = serde_json::to_string(&Mentions {
        cards: message.mentioned_card_ids.clone(),
        all: message.is_mention_all,
        user: message.mentions_user,
        tags: message.mention_tags.clone(),
    })?;
    let sticker = message
        .sticker
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    let indexed = if message.recalled || message.is_system_event {
        String::new()
    } else {
        terms::index(&[
            &message.content,
            message.sticker_desc.as_deref().unwrap_or_default(),
            message.photo_desc.as_deref().unwrap_or_default(),
        ])
    };
    db.prepare_cached(
        "INSERT INTO group_messages(group_id,position,message_id,sender_card_id,sender_name,content,
         mentions_json,sticker_id,sticker_desc,sticker_media_json,photo_count,reply_to_message_id,sent_at_ms,
         local_date,local_offset_minutes,recalled,turn_id,search_terms,message_kind,photo_desc)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20)",
    )?.execute(params![
        group, message.position, message.message_id, message.sender_card_id, message.sender_name,
        message.content, mentions, message.sticker_id, message.sticker_desc, sticker, message.photo_count,
        message.reply_to_message_id, message.sent_at_ms, message.local_date, message.local_offset_minutes,
        message.recalled, turn, indexed, if message.is_system_event { "system_event" } else { "chat" },
        message.photo_desc,
    ])?;
    touch(db, group, message.sent_at_ms)?;
    if let Some(card) = &message.sender_card_id {
        db.prepare_cached(
            "UPDATE chat_group_members SET last_spoke_at_ms=?3 WHERE group_id=?1 AND card_id=?2",
        )?
        .execute(params![group, card, message.sent_at_ms])?;
    }
    Ok(message)
}

#[derive(Clone, Debug)]
pub(super) struct ActiveTurn {
    pub id: String,
    pub user_id: String,
    pub plan: Option<GroupTurnPlanDto>,
    pub completed: Vec<(String, GroupReplyStatus)>,
    pub mention_hops: u32,
}

pub(super) fn active(db: &Connection, group: &str) -> DbResult<Option<ActiveTurn>> {
    Ok(db.prepare_cached(
        "SELECT turn_id,user_message_id,plan_json,completed_json,mention_hops FROM group_active_turns WHERE group_id=?1",
    )?.query_row([group], |row| {
        Ok(ActiveTurn {
            id: row.get(0)?,
            user_id: row.get(1)?,
            plan: match row.get_ref(2)? {
                rusqlite::types::ValueRef::Null => None,
                _ => Some(decode_json(row, 2)?),
            },
            completed: decode_json(row, 3)?,
            mention_hops: row.get(4)?,
        })
    }).optional()?)
}

pub(super) fn event_for(db: &Connection, group: &str, id: &str) -> DbResult<Option<social::Event>> {
    let name: Option<String> = db.prepare_cached(
        "SELECT system_event_type FROM group_messages WHERE group_id=?1 AND message_id=?2 AND message_kind='system_event'",
    )?.query_row(params![group, id], |row| row.get(0)).optional()?;
    Ok(name.as_deref().and_then(social::Event::parse))
}

pub(super) fn pat(
    store: &Store, group: &str, card: &str, offset: i32,
) -> DbResult<GroupMessageDto> {
    store.write_with(|tx| {
        let details = details(tx, group)?;
        let member = details.members.iter().find(|member| member.card_id == card).ok_or("群成员已移除")?;
        let now = now_ms();
        let recent: bool = tx.prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM group_messages WHERE group_id=?1 AND sent_at_ms>?2
              AND system_event_type='pat' AND json_extract(mentions_json,'$.cards[0]')=?3)",
        )?.query_row(params![group, now - 5_000, card], |row| row.get(0))?;
        if recent {
            return Err("刚刚拍过了".into());
        }
        let text = format!("{}拍了拍“{}”", details.effective_user_name, member.nickname);
        insert_event(tx, group, &details, social::Event::Pat, text, vec![card.into()], now, offset)
    })
}

#[allow(clippy::too_many_arguments, reason = "keep event-specific inputs explicit at the transaction boundary")]
fn insert_event(
    db: &Connection, group: &str, details: &GroupDetailsDto, event: social::Event,
    content: String, cards: Vec<String>, now: i64, offset: i32,
) -> DbResult<GroupMessageDto> {
    let turn = new_turn(unique_id("group_event"));
    let offset = offset.clamp(-720, 840);
    let row = insert(db, group, &turn.id, GroupMessageDto {
        position: 0,
        message_id: turn.user_id.clone(),
        sender_card_id: None,
        sender_name: details.effective_user_name.clone(),
        content,
        mentioned_card_ids: cards,
        is_mention_all: false,
        is_system_event: true,
        mentions_user: false,
        mention_tags: None,
        reactions: vec![],
        sticker_id: None,
        sticker_desc: None,
        sticker: None,
        photo_count: 0,
        photo_desc: None,
        reply_to_message_id: None,
        sent_at_ms: now,
        local_date: resolve_local_clock(now, offset).local_date,
        local_offset_minutes: offset,
        recalled: false,
    })?;
    db.prepare_cached("UPDATE group_messages SET system_event_type=?3 WHERE group_id=?1 AND message_id=?2")?
        .execute(params![group, row.message_id, event.as_str()])?;
    if event != social::Event::Leave {
        activate(db, group, &turn)?;
        proactive::interrupt(db, group, now, offset)?;
    }
    Ok(row)
}

fn new_turn(message_id: String) -> ActiveTurn {
    ActiveTurn { id: unique_id("group_turn"), user_id: message_id, plan: None, completed: Vec::new(), mention_hops: 0 }
}

fn activate(db: &Connection, group: &str, turn: &ActiveTurn) -> DbResult<()> {
    db.execute(
        "INSERT INTO group_active_turns(group_id,turn_id,user_message_id) VALUES(?1,?2,?3)
         ON CONFLICT(group_id) DO UPDATE SET turn_id=excluded.turn_id,
         user_message_id=excluded.user_message_id,plan_json=NULL,completed_json='[]',mention_hops=0",
        params![group, turn.id, turn.user_id],
    )?;
    Ok(())
}

pub(super) fn begin(
    db: &Connection,
    group: &str,
    input: GroupUserMessageInput,
    archive: impl FnOnce(StickerMediaDto) -> DbResult<StickerMediaDto>,
    now: i64,
) -> DbResult<(ActiveTurn, bool)> {
    require_group(db, group)?;
    let message_id = input.message_id.trim();
    if message_id.is_empty() || message_id.len() > 160 {
        return Err("群消息 ID 无效".into());
    }
    if let Some(turn) = active(db, group)?.filter(|active| active.user_id == message_id) {
        return Ok((turn, false));
    }
    if message(db, group, message_id)?.is_some() {
        return Err("群聊回合已更新".into());
    }
    let group_details = details(db, group)?;
    let named: BTreeSet<_> = group_details
        .members
        .iter()
        .map(|member| member.card_id.as_str())
        .collect();
    let mentioned_card_ids = input
        .mentioned_card_ids
        .into_iter()
        .filter(|card| named.contains(card.as_str()))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let content = bounded(&input.content, 8_000);
    let photo_count = input.photo_count.min(6);
    if content.is_empty() && photo_count == 0 && input.sticker.is_none() {
        return Err("群消息为空".into());
    }
    let reply_to_message_id = if let Some(id) = input.reply_to_message_id {
        message(db, group, &id)?
            .filter(|message| !message.recalled && !message.is_system_event)
            .map(|message| message.message_id)
    } else {
        None
    };
    let local_offset_minutes = input.local_offset_minutes.clamp(-720, 840);
    let sticker = input.sticker.map(archive).transpose()?;
    let turn = new_turn(message_id.to_owned());
    insert(
        db,
        group,
        &turn.id,
        GroupMessageDto {
            position: 0,
            message_id: turn.user_id.clone(),
            sender_card_id: None,
            sender_name: group_details.effective_user_name,
            content,
            mentioned_card_ids,
            is_mention_all: input.is_mention_all,
            is_system_event: false,
            mentions_user: false,
            mention_tags: None,
            reactions: Vec::new(),
            sticker_id: sticker.as_ref().and_then(|media| media.sticker_id.clone()),
            sticker_desc: sticker.as_ref().and_then(|media| media.description.clone()),
            sticker,
            photo_count,
            photo_desc: None,
            reply_to_message_id,
            sent_at_ms: now,
            local_date: resolve_local_clock(now, local_offset_minutes).local_date,
            local_offset_minutes,
            recalled: false,
        },
    )?;
    activate(db, group, &turn)?;
    advance_history_cut(db, group)?;
    proactive::interrupt(db, group, now, local_offset_minutes)?;
    Ok((turn, true))
}

pub(super) fn set_plan(
    db: &Connection,
    group: &str,
    mut plan: GroupTurnPlanDto,
) -> DbResult<GroupTurnPlanDto> {
    let active = active(db, group)?
        .filter(|turn| turn.id == plan.turn_id)
        .ok_or("群聊回合已更新")?;
    if let Some(saved) = active.plan {
        return Ok(saved);
    }
    if let Some(earlier) = plan.merged_user_message_ids.take() {
        let anchor = message(db, group, &active.user_id)?.ok_or("群聊回合已更新")?;
        let mut linked = Vec::new();
        for id in earlier {
            if mergeable_user_message(db, group, &active.id, anchor.position, &id)?.is_some() {
                db.prepare_cached(
                    "UPDATE group_messages SET turn_id=?3 WHERE group_id=?1 AND message_id=?2",
                )?
                .execute(params![group, id, active.id])?;
                linked.push(id);
            }
        }
        plan.merged_user_message_ids = (!linked.is_empty()).then_some(linked);
    }
    plan.reactions = plan.reactions.into_iter().filter_map(|reaction| {
        let result = reaction_target(db, group, &active, &reaction).map(|target| target.map(|_| reaction));
        result.transpose()
    }).collect::<DbResult<_>>()?;
    if plan.mode == GroupTurnMode::ReactOnly && plan.reactions.is_empty() {
        plan.mode = GroupTurnMode::Silent;
    }
    db.execute(
        "UPDATE group_active_turns SET plan_json=?2 WHERE group_id=?1",
        params![group, serde_json::to_string(&plan)?],
    )?;
    db.execute("UPDATE chat_group_members SET turns_seen=turns_seen+1 WHERE group_id=?1 AND turns_seen<5", [group])?;
    advance_history_cut(db, group)?;
    Ok(plan)
}

pub(super) fn reserve_image(
    db: &Connection,
    group: &str,
    plan: &GroupTurnPlanDto,
    card: &str,
) -> DbResult<()> {
    let mut plan = plan.clone();
    plan.image_attempts.get_or_insert_default().push(card.into());
    db.execute(
        "UPDATE group_active_turns SET plan_json=?2 WHERE group_id=?1",
        params![group, serde_json::to_string(&plan)?],
    )?;
    Ok(())
}

fn reaction_target(
    db: &Connection, group: &str, active: &ActiveTurn, reaction: &GroupReactionDto,
) -> DbResult<Option<GroupMessageDto>> {
    if !is_member(db, group, &reaction.card_id)? || !super::super::chat_completion::group_reaction_emoji(&reaction.emoji) {
        return Ok(None);
    }
    let target_id = reaction.message_id.as_deref().unwrap_or(&active.user_id);
    Ok(message(db, group, target_id)?.filter(|row| {
        !row.recalled && !row.is_system_event && row.sender_card_id.as_deref() != Some(&reaction.card_id)
            && row.reactions.iter().all(|existing| existing.card_id != reaction.card_id)
    }))
}

pub(super) fn unfinished_plan(db: &Connection, group: &str) -> DbResult<Option<GroupTurnPlanDto>> {
    let Some(active) = active(db, group)? else { return Ok(None); };
    let Some(mut plan) = active.plan.clone() else { return Ok(None); };
    let finished = |id: &str| active.completed.iter().any(|(card, _)| card == id);
    plan.speakers.retain(|slot| !finished(&slot.card_id));
    if plan.late_lurker.as_deref().is_some_and(finished) { plan.late_lurker = None; }
    plan.reactions = plan.reactions.into_iter().filter_map(|reaction| {
        reaction_target(db, group, &active, &reaction).map(|target| target.map(|_| reaction)).transpose()
    }).collect::<DbResult<_>>()?;
    Ok(Some(plan))
}

pub(super) fn apply_reaction(
    db: &Connection, group: &str, turn: &str, reaction: GroupReactionDto,
) -> DbResult<Option<GroupMessageDto>> {
    let Some(active) = active(db, group)?.filter(|active| active.id == turn) else { return Ok(None); };
    let Some(plan) = active.plan.as_ref() else { return Ok(None); };
    if !plan.reactions.contains(&reaction) { return Ok(None); }
    let Some(target) = reaction_target(db, group, &active, &reaction)? else { return Ok(None); };
    set_reaction(db, group, &target.message_id, &reaction)?;
    if let Some(sender) = &target.sender_card_id {
        let at = now_ms();
        social::record_participation(db, group, sender, at, 0.62)?;
        if let Some(sticker) = &target.sticker {
            social::record_style(db, group, sender, &sticker.sha256, at)?;
        }
    }
    message(db, group, &target.message_id)
}

pub(super) fn record_pending_reaction(
    db: &Connection, group: &str, active: &mut ActiveTurn, reaction: GroupReactionDto,
) -> DbResult<bool> {
    if reaction_target(db, group, active, &reaction)?.is_none() { return Ok(false); }
    record_reactions(db, group, active, [reaction])?;
    Ok(true)
}

pub(super) fn record_reactions(
    db: &Connection, group: &str, active: &mut ActiveTurn, reactions: impl IntoIterator<Item = GroupReactionDto>,
) -> DbResult<()> {
    let plan = active.plan.as_mut().expect("committed speaker's plan");
    plan.reactions.extend(reactions);
    db.execute("UPDATE group_active_turns SET plan_json=?2 WHERE group_id=?1", params![group, serde_json::to_string(plan)?])?;
    Ok(())
}

pub(super) fn turn_reply(
    db: &Connection, group: &str, turn: &str, message: &str,
) -> DbResult<Option<GroupMessageDto>> {
    Ok(db.prepare_cached(&format!(
        "SELECT {MESSAGE} FROM group_messages WHERE group_id=?1 AND turn_id=?2
         AND message_id=?3 AND sender_card_id IS NOT NULL",
    ))?.query_row(params![group, turn, message], decode_message).optional()?)
}

pub(super) fn set_photo_desc(
    db: &Connection,
    group: &str,
    message_id: &str,
    description: &str,
) -> DbResult<bool> {
    let description = bounded(description, 160);
    if description.is_empty() {
        return Ok(false);
    }
    let Some(row) = message(db, group, message_id)? else {
        return Ok(false);
    };
    if row.recalled || row.photo_count == 0 || row.photo_desc.is_some() {
        return Ok(false);
    }
    let indexed = terms::index(&[
        &row.content,
        row.sticker_desc.as_deref().unwrap_or_default(),
        &description,
    ]);
    let updated = db.prepare_cached(
        "UPDATE group_messages SET photo_desc=?3,search_terms=?4
         WHERE group_id=?1 AND message_id=?2 AND photo_desc IS NULL AND recalled=0",
    )?.execute(params![group, message_id, description, indexed])?;
    Ok(updated != 0)
}

pub(super) fn set_reaction(
    db: &Connection,
    group: &str,
    message: &str,
    reaction: &GroupReactionDto,
) -> DbResult<()> {
    let mut reactions: BTreeMap<String, String> = db
        .prepare_cached(
            "SELECT reactions_json FROM group_messages WHERE group_id=?1 AND message_id=?2",
        )?
        .query_row(params![group, message], |row| decode_json(row, 0))?;
    reactions.insert(reaction.card_id.clone(), reaction.emoji.clone());
    db.prepare_cached(
        "UPDATE group_messages SET reactions_json=?3 WHERE group_id=?1 AND message_id=?2",
    )?
    .execute(params![group, message, serde_json::to_string(&reactions)?])?;
    Ok(())
}

pub(super) fn set_completed(db: &Connection, group: &str, turn: &ActiveTurn) -> DbResult<()> {
    db.prepare_cached("UPDATE group_active_turns SET completed_json=?2 WHERE group_id=?1")?
        .execute(params![group, serde_json::to_string(&turn.completed)?])?;
    Ok(())
}

pub(super) fn replies(
    db: &Connection,
    group: &str,
    turn: &str,
    card: &str,
) -> DbResult<Vec<GroupMessageDto>> {
    let mut stmt = db.prepare_cached(&format!(
        "SELECT {MESSAGE} FROM group_messages
         WHERE group_id=?1 AND turn_id=?2 AND sender_card_id=?3 ORDER BY position",
    ))?;
    let rows = stmt.query_map(params![group, turn, card], decode_message)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(super) fn recent_count(db: &Connection, group: &str, since: i64) -> DbResult<u32> {
    Ok(db.prepare_cached(
        "SELECT count(*) FROM group_messages WHERE group_id=?1 AND sent_at_ms>=?2 AND recalled=0 AND message_kind='chat'",
    )?.query_row(params![group, since], |row| row.get(0))?)
}

pub(super) fn recent_recall(db: &Connection, group: &str, since: i64) -> DbResult<bool> {
    Ok(db.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM group_messages WHERE group_id=?1 AND sent_at_ms>=?2 AND recalled=1 AND sender_card_id IS NOT NULL)",
    )?.query_row(params![group, since], |row| row.get(0))?)
}

pub(super) fn sticker_context(
    db: &Connection,
    group: &str,
    turn: &str,
    allow_repeat: bool,
) -> DbResult<(u32, Vec<String>)> {
    let mut stmt = db.prepare_cached(
        "WITH recent(turn_id) AS (
             SELECT anchor.turn_id FROM group_messages anchor
             WHERE anchor.group_id=?1 AND anchor.sender_card_id IS NULL AND anchor.message_kind='chat' AND anchor.turn_id<>?2
               AND NOT EXISTS (
                 SELECT 1 FROM group_messages later
                 WHERE later.group_id=anchor.group_id AND later.turn_id=anchor.turn_id
                   AND later.sender_card_id IS NULL AND later.message_kind='chat' AND later.position>anchor.position
               )
             ORDER BY anchor.position DESC LIMIT 5
         )
         SELECT coalesce(ai.sticker_id,m.sticker_id),m.turn_id=?2 AND m.sender_card_id IS NOT NULL
         FROM group_messages m
         LEFT JOIN stickers ai ON ai.library_scope='ai'
           AND ai.sha256=json_extract(m.sticker_media_json,'$.sha256')
         WHERE m.group_id=?1 AND m.recalled=0 AND (m.sticker_id IS NOT NULL OR ai.sticker_id IS NOT NULL)
           AND (m.turn_id=?2 OR m.turn_id IN (SELECT turn_id FROM recent))
         ORDER BY m.position DESC",
    )?;
    let mut rows = stmt.query(params![group, turn])?;
    let mut used = 0;
    let mut ids = Vec::new();
    let mut last_in_turn = None;
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        if row.get::<_, bool>(1)? {
            used += 1;
            last_in_turn.get_or_insert_with(|| id.clone());
        }
        ids.push(id);
    }
    // A three-slot duel can repeat the latest image after two deliveries.
    if allow_repeat && used == 2 {
        ids.retain(|id| Some(id) != last_in_turn.as_ref());
    }
    ids.sort_unstable();
    ids.dedup();
    Ok((used, ids))
}
