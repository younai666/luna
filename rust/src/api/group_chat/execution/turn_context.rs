use super::*;

pub(super) fn batch_rows(
    db: &rusqlite::Connection,
    group: &str,
    turn: &str,
    user: &GroupMessageDto,
    earlier: &[String],
) -> DbResult<Vec<GroupMessageDto>> {
    let ids: BTreeSet<_> = earlier.iter().collect();
    let mut messages = Vec::new();
    for id in ids {
        if let Some(row) = storage::mergeable_user_message(db, group, turn, user.position, id)? {
            messages.push(row);
        }
    }
    messages.sort_unstable_by_key(|row| row.position);
    Ok(messages)
}

pub(super) fn combined_user(user: &GroupMessageDto, earlier: &[GroupMessageDto]) -> GroupMessageDto {
    let mut combined = user.clone();
    if !earlier.is_empty() {
        let remaining = 8_000usize.saturating_sub(user.content.chars().count() + 1);
        let prior = earlier
            .iter()
            .map(|row| row.content.as_str())
            .filter(|content| !content.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        let suffix_start = prior
            .char_indices()
            .rev()
            .nth(remaining.saturating_sub(1))
            .map_or(0, |(index, _)| index);
        if remaining > 0 && !prior.is_empty() {
            combined.content = [&prior[suffix_start..], &user.content]
                .into_iter()
                .filter(|text| !text.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
        }
        let mut mentions: BTreeSet<_> = user.mentioned_card_ids.iter().cloned().collect();
        for row in earlier.iter().rev() {
            mentions.extend(row.mentioned_card_ids.iter().cloned());
            combined.is_mention_all |= row.is_mention_all;
            combined.photo_count = (combined.photo_count + row.photo_count).min(6);
            if combined.sticker.is_none() {
                combined.sticker = row.sticker.clone();
                combined.sticker_id = row.sticker_id.clone();
                combined.sticker_desc = row.sticker_desc.clone();
            }
            if combined.reply_to_message_id.is_none() {
                combined.reply_to_message_id = row.reply_to_message_id.clone();
            }
        }
        combined.mentioned_card_ids = mentions.into_iter().collect();
    }
    combined
}

pub(super) fn context(
    db: &rusqlite::Connection,
    group: &str,
    turn: &storage::ActiveTurn,
    at: i64,
    earlier: &[String],
) -> DbResult<Context> {
    let user = storage::message(db, group, &turn.user_id)?.ok_or(SUPERSEDED)?;
    let event = storage::event_for(db, group, &turn.user_id)?;
    let earlier = if event.is_none() {
        batch_rows(db, group, &turn.id, &user, earlier)?
    } else {
        vec![]
    };
    let frames = earlier
        .iter()
        .chain([&user])
        .filter(|row| row.sticker.is_some() && row.sticker_desc.as_deref().is_none_or(str::is_empty))
        .count();
    let user = combined_user(&user, &earlier);
    let quote = user
        .reply_to_message_id
        .as_deref()
        .map(|id| storage::message(db, group, id))
        .transpose()?
        .flatten()
        .filter(|message| !message.recalled && !message.is_system_event);
    let clock = resolve_local_clock(at, user.local_offset_minutes);
    Ok(Context {
        details: storage::details(db, group)?,
        user,
        quote,
        clock,
        merged_ids: earlier.into_iter().map(|row| row.message_id).collect(),
        frames,
        event,
    })
}

pub(super) fn member_presence(
    db: &rusqlite::Connection,
    member: &GroupMemberDto,
    card: &CharacterCardDto,
    at: i64,
    offset: i32,
) -> DbResult<(LiveCharacterState, bool)> {
    let recent = member
        .last_spoke_at_ms
        .is_some_and(|sent| director::recent_speech(at, sent));
    group_presence(db, card, at, offset, recent)
}

pub(super) fn online_member(
    db: &rusqlite::Connection,
    cards: &[CharacterCardDto],
    member: &GroupMemberDto,
    at: i64,
    offset: i32,
) -> DbResult<bool> {
    let Some(card) = cards.iter().find(|card| card.id == member.card_id) else {
        return Ok(false);
    };
    let (live, awake) = member_presence(db, member, card, at, offset)?;
    Ok(director::is_online(live.condition_at(at), awake) && GroupProvider::configured(&card.id).is_some())
}

pub(super) fn away_status(condition: CharacterCondition, awake: bool) -> Option<&'static str> {
    (!director::is_online(condition, awake)).then_some(if awake { "忙碌" } else { "睡眠中" })
}
