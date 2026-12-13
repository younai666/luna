//! Group storage, scheduling and incremental reply delivery.
mod director;
pub(in crate::api) use director::{is_farewell, is_serious_or_sad};
mod execution;
mod formatter;
mod images;
pub(crate) mod proactive;
mod social;
mod storage;

use serde::{Deserialize, Serialize};

use super::chat_completion::{ChatImageInput, ImageGenDirectiveDto, ReplyTypingRhythm};
use super::reply_delivery::ReplyAttention;
use super::stickers::StickerMediaDto;
use crate::memory::Store;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupMemberInput {
    pub card_id: String,
    pub nickname: String,
    pub role_summary: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupMemberDto {
    pub card_id: String,
    pub nickname: String,
    pub role_summary: String,
    pub last_spoke_at_ms: Option<i64>,
    pub joined_at_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupSummaryDto {
    pub group_id: String,
    pub name: String,
    pub announcement: String,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    pub member_count: u32,
    pub user_group_nickname: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupDetailsDto {
    pub group: GroupSummaryDto,
    pub members: Vec<GroupMemberDto>,
    pub effective_user_name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupMutationDto {
    pub details: GroupDetailsDto,
    pub event: Option<GroupMessageDto>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupMentionDto {
    pub label: String,
    pub card_id: Option<String>,
    pub is_user: bool,
    /// UTF-16 range, matching Flutter's text offsets.
    pub start: u32,
    pub end: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupReactionDto {
    pub card_id: String,
    pub emoji: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupMessageDto {
    pub position: i64,
    pub message_id: String,
    pub sender_card_id: Option<String>,
    pub sender_name: String,
    pub content: String,
    pub mentioned_card_ids: Vec<String>,
    pub is_mention_all: bool,
    pub is_system_event: bool,
    pub mentions_user: bool,
    pub mention_tags: Option<Vec<GroupMentionDto>>,
    pub reactions: Vec<GroupReactionDto>,
    pub sticker_id: Option<String>,
    pub sticker_desc: Option<String>,
    pub sticker: Option<StickerMediaDto>,
    pub photo_count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub photo_desc: Option<String>,
    pub reply_to_message_id: Option<String>,
    pub sent_at_ms: i64,
    pub local_date: String,
    pub local_offset_minutes: i32,
    pub recalled: bool,
}

#[derive(Clone, Debug)]
pub struct GroupUserMessageInput {
    /// The client must reuse this ID when retrying a submission.
    pub message_id: String,
    pub sender_name: String,
    pub content: String,
    pub mentioned_card_ids: Vec<String>,
    pub is_mention_all: bool,
    pub sticker: Option<StickerMediaDto>,
    pub photo_count: u32,
    pub reply_to_message_id: Option<String>,
    pub local_offset_minutes: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupTurnMode {
    Respond,
    ReactOnly,
    Silent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupReplyWave {
    First,
    Later,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupSpeakerPlanDto {
    pub card_id: String,
    pub after_card_id: Option<String>,
    pub wave: GroupReplyWave,
    pub not_before_ms: i64,
    pub brief: bool,
    pub intent: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupTurnPlanDto {
    pub turn_id: String,
    pub user_message_id: String,
    pub mode: GroupTurnMode,
    #[serde(default)]
    pub hot: bool,
    pub speakers: Vec<GroupSpeakerPlanDto>,
    pub reactions: Vec<GroupReactionDto>,
    pub late_lurker: Option<String>,
    pub ai_sticker_budget: u32,
    /// Previous user messages in the same short composer batch.
    #[serde(default)]
    pub merged_user_message_ids: Option<Vec<String>>,
    /// Roles that reserved image generation in this turn, including attempts
    /// interrupted before an image landed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_attempts: Option<Vec<String>>,
    /// Roles explicitly selected by the director to generate an image in this turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_speakers: Option<Vec<String>>,
    /// Members the user is specifically addressing (explicit @/quote or director inferred).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub addressed_card_ids: Option<Vec<String>>,
    /// Whether the user sent a new message mid-wave before this turn began.
    #[serde(default)]
    pub interrupted_mid_wave: bool,
    /// Whether this turn is a single-step follow-up for one speaker.
    #[serde(default)]
    pub self_followup: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupScheduledTurnDto {
    pub plan: GroupTurnPlanDto,
    pub user_message: GroupMessageDto,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GroupReplyStatus {
    Sent,
    Silent,
    Failed,
    /// An earlier slot is still pending. The caller may retry this slot.
    Waiting,
    /// A new user message, clear or deletion replaced the turn.
    Superseded,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupReplyResultDto {
    pub status: GroupReplyStatus,
    pub messages: Vec<GroupMessageDto>,
    pub reaction_message: Option<GroupMessageDto>,
    pub observer_reactions: Vec<GroupReactionDto>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupPreparedReplyDto {
    pub voice_requested: Option<bool>,
    pub status: GroupReplyStatus,
    pub messages: Vec<GroupMessageDto>,
    pub next_message_index: u32,
    pub completed: bool,
    pub attention: ReplyAttention,
    pub rhythm: ReplyTypingRhythm,
    pub pending_reaction: Option<GroupReactionDto>,
    pub image: Option<GroupReplyImageDto>,
    pub followup: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupReplyImageDto {
    pub message_index: u32,
    pub directive: ImageGenDirectiveDto,
}

fn store() -> Result<Store, String> {
    Store::current().map_err(|error| error.to_string())
}

pub fn get_user_nickname() -> String {
    super::provider_config::user_nickname()
}

pub fn set_user_nickname(nickname: String) -> Result<String, String> {
    super::provider_config::save_user_nickname(nickname)
}

pub fn get_user_gender() -> String {
    super::provider_config::user_gender()
}

pub fn set_user_gender(gender: String) -> Result<String, String> {
    super::provider_config::save_user_gender(gender)
}

pub fn set_group_user_nickname(group_id: String, nickname: String) -> Result<GroupDetailsDto, String> {
    storage::set_user_nickname(&store()?, &group_id, &nickname).map_err(|e| e.to_string())
}

pub fn create_chat_group(
    name: String,
    announcement: String,
    members: Vec<GroupMemberInput>,
) -> Result<GroupDetailsDto, String> {
    storage::create(&store()?, name, announcement, members).map_err(|e| e.to_string())
}

pub fn update_chat_group(
    group_id: String,
    name: String,
    announcement: String,
) -> Result<GroupDetailsDto, String> {
    storage::update(&store()?, &group_id, name, announcement).map_err(|e| e.to_string())
}

pub fn add_chat_group_member(
    group_id: String,
    member: GroupMemberInput,
) -> Result<GroupDetailsDto, String> {
    storage::add_member(&store()?, &group_id, member).map_err(|e| e.to_string())
}

pub fn remove_chat_group_member(
    group_id: String,
    card_id: String,
) -> Result<GroupDetailsDto, String> {
    storage::remove_member(&store()?, &group_id, &card_id).map_err(|e| e.to_string())
}

pub fn update_chat_group_with_event(
    group_id: String, name: String, announcement: String, local_offset_minutes: i32,
) -> Result<GroupMutationDto, String> {
    execution::update_group(&store()?, &group_id, name, announcement, local_offset_minutes)
        .map_err(|e| e.to_string())
}

pub fn add_chat_group_members_with_event(
    group_id: String, members: Vec<GroupMemberInput>, local_offset_minutes: i32,
) -> Result<GroupMutationDto, String> {
    execution::add_members(&store()?, &group_id, members, local_offset_minutes).map_err(|e| e.to_string())
}

pub fn remove_chat_group_member_with_event(
    group_id: String, card_id: String, local_offset_minutes: i32,
) -> Result<GroupMutationDto, String> {
    remove_chat_group_members_with_event(group_id, vec![card_id], local_offset_minutes)
}

pub fn remove_chat_group_members_with_event(
    group_id: String, card_ids: Vec<String>, local_offset_minutes: i32,
) -> Result<GroupMutationDto, String> {
    execution::remove_members(&store()?, &group_id, card_ids, local_offset_minutes).map_err(|e| e.to_string())
}

pub fn pat_group_member(
    group_id: String, card_id: String, local_offset_minutes: i32,
) -> Result<GroupMessageDto, String> {
    execution::pat(&store()?, &group_id, &card_id, local_offset_minutes).map_err(|e| e.to_string())
}

pub fn list_chat_groups() -> Result<Vec<GroupSummaryDto>, String> {
    store()?.read_with(storage::list).map_err(|e| e.to_string())
}

pub fn load_chat_group(group_id: String) -> Result<GroupDetailsDto, String> {
    store()?
        .read_with(|db| {
            let tx = db.unchecked_transaction()?;
            storage::details(&tx, &group_id)
        })
        .map_err(|e| e.to_string())
}

pub fn clear_chat_group_history(group_id: String) -> Result<(), String> {
    execution::clear(&store()?, &group_id, false)
}

pub fn delete_chat_group(group_id: String) -> Result<(), String> {
    execution::clear(&store()?, &group_id, true)
}

/// Observes newly committed chat in the background. Leaving the route flushes short batches.
pub async fn observe_group_memory(group_id: String, flush: bool) -> Result<(), String> {
    crate::memory::observe_group(group_id, flush, None).await.map(|_| ())
}

/// Displays a page in send order. Use the first position as the next cursor.
pub fn list_group_messages(
    group_id: String,
    before_position: Option<i64>,
    limit: u32,
) -> Result<Vec<GroupMessageDto>, String> {
    store()?
        .read_with(|db| {
            let tx = db.unchecked_transaction()?;
            storage::page(&tx, &group_id, before_position, limit)
        })
        .map_err(|e| e.to_string())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupUnreadDto {
    pub first_message_id: Option<String>,
    pub mentions_user: bool,
}

pub fn load_group_unread(
    group_id: String,
    read_through_message_id: Option<String>,
) -> Result<GroupUnreadDto, String> {
    store()?.read_with(|db| {
        let tx = db.unchecked_transaction()?;
        storage::unread(&tx, &group_id, read_through_message_id.as_deref())
    }).map_err(|e| e.to_string())
}

pub fn load_group_messages_by_id(
    group_id: String,
    message_ids: Vec<String>,
) -> Result<Vec<GroupMessageDto>, String> {
    store()?.read_with(|db| {
        let tx = db.unchecked_transaction()?;
        message_ids.iter().filter_map(|id| storage::message(&tx, &group_id, id).transpose())
            .collect()
    }).map_err(|e| e.to_string())
}

pub fn search_group_messages(
    group_id: String,
    query: String,
    limit: u32,
) -> Result<Vec<GroupMessageDto>, String> {
    store()?
        .read_with(|db| {
            let tx = db.unchecked_transaction()?;
            storage::search(&tx, &group_id, &query, limit)
        })
        .map_err(|e| e.to_string())
}

pub fn search_group_messages_filtered(
    group_id: String, query: String, sender_card_id: Option<String>, limit: u32,
) -> Result<Vec<GroupMessageDto>, String> {
    store()?.read_with(|db| {
        let tx = db.unchecked_transaction()?;
        storage::search_filtered(&tx, &group_id, &query, sender_card_id.as_deref(), limit)
    }).map_err(|e| e.to_string())
}

/// Returns the unfinished slots of the committed plan for the latest message.
/// If planning was interrupted before saving a plan, retry with the same
/// user message ID and payload.
pub fn load_active_group_plan(group_id: String) -> Result<Option<GroupTurnPlanDto>, String> {
    store()?.read_with(|db| {
        let tx = db.unchecked_transaction()?;
        storage::unfinished_plan(&tx, &group_id)
    }).map_err(|e| e.to_string())
}

pub fn load_pending_group_trigger(group_id: String) -> Result<Option<GroupMessageDto>, String> {
    store()?.read_with(|db| {
        let tx = db.unchecked_transaction()?;
        let Some(active) = storage::active(&tx, &group_id)? else { return Ok(None); };
        if let Some(plan) = storage::unfinished_plan(&tx, &group_id)? {
            if plan.speakers.is_empty() && plan.reactions.is_empty() { return Ok(None); }
        }
        storage::message(&tx, &group_id, &active.user_id)
    }).map_err(|e| e.to_string())
}

pub fn apply_group_reaction(
    group_id: String, turn_id: String, reaction: GroupReactionDto, request_id: u32,
) -> Result<Option<GroupMessageDto>, String> {
    execution::apply_reaction(&store()?, &group_id, &turn_id, reaction, Some(request_id))
        .map_err(|e| e.to_string())
}

pub fn next_group_mention_speaker(
    group_id: String, turn_id: String, card_id: String, request_id: u32,
) -> Result<Option<GroupSpeakerPlanDto>, String> {
    execution::prioritize_mention(&store()?, &group_id, &turn_id, &card_id, request_id)
        .map_err(|e| e.to_string())
}

/// Commits the user bubble locally before a caller starts scheduling replies.
/// Calling `plan_group_turn` with the same input reuses this turn.
pub async fn append_group_user_message(
    group_id: String,
    message: GroupUserMessageInput,
) -> Result<GroupMessageDto, String> {
    execution::append_and_observe(store()?, group_id, message).await
}

/// Appends the user message and makes this turn current before any provider call.
pub async fn plan_group_turn(
    group_id: String,
    message: GroupUserMessageInput,
) -> Result<GroupTurnPlanDto, String> {
    execution::plan(store()?, group_id, message).await
}

/// Plans only the current, already committed user message.
pub async fn schedule_group_turn(
    group_id: String,
    user_message_id: String,
    merged_user_message_ids: Vec<String>,
    interrupted_mid_wave: bool,
    request_id: u32,
) -> Result<GroupScheduledTurnDto, String> {
    execution::schedule(
        store()?,
        group_id,
        user_message_id,
        merged_user_message_ids,
        interrupted_mid_wave,
        request_id,
    )
    .await
}

/// Runs one planned speaker. Pass optional current-user photos, never old history images.
/// A successful result contains already committed messages in display order.
pub async fn generate_group_reply(
    group_id: String,
    turn_id: String,
    card_id: String,
    current_photos: Vec<ChatImageInput>,
) -> Result<GroupReplyResultDto, String> {
    execution::generate(store()?, group_id, turn_id, card_id, current_photos).await
}

/// Generates a role's draft without publishing a chat bubble.
pub async fn prepare_group_reply(
    group_id: String,
    turn_id: String,
    card_id: String,
    current_photos: Vec<ChatImageInput>,
    request_id: u32,
) -> Result<GroupPreparedReplyDto, String> {
    execution::prepare(
        store()?,
        group_id,
        turn_id,
        card_id,
        current_photos,
        Some(request_id),
    )
    .await
}

/// Generates a single-step follow-up reply without invoking the director.
pub async fn prepare_group_followup(
    group_id: String,
    turn_id: String,
    card_id: String,
    request_id: u32,
) -> Result<GroupPreparedReplyDto, String> {
    execution::prepare_followup(store()?, group_id, turn_id, card_id, Some(request_id)).await
}

/// Publishes one due bubble, or commits a reaction-only draft at index zero.
/// An image is publishable after its file and manifest have been archived.
pub async fn deliver_group_reply(
    group_id: String,
    turn_id: String,
    card_id: String,
    message_index: u32,
    image_saved: bool,
    graceful: bool,
    request_id: u32,
) -> Result<GroupReplyResultDto, String> {
    execution::deliver(
        store()?,
        group_id,
        turn_id,
        card_id,
        message_index as usize,
        image_saved,
        graceful,
        Some(request_id),
    )
    .await
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn remove_card_memberships(
    db: &rusqlite::Connection,
    card: &str,
) -> crate::memory::DbResult<()> {
    storage::remove_card_memberships(db, card)
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn character_persona_hash(card: &super::provider_config::CharacterCardDto) -> String {
    social::persona_hash(card)
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn refresh_character_persona(card_id: &str, previous: Option<&str>) -> Result<(), String> {
    if super::provider_config::storage_dir_clone().is_none() { return Ok(()); }
    store()?.write_with(|db| {
        if let Some(card) = super::provider_config::all_character_cards_snapshot().into_iter().find(|card| card.id == card_id) {
            social::refresh_persona(db, &card, previous, crate::memory::now_ms())?;
        }
        Ok(())
    }).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests;
