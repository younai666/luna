//! Plan only work that the automatic portrait pass would already have done.
//! The durable pending flags, not a second copy of the conversation, are the queue.
use crate::api::provider_config::CharacterCardDto;
use crate::living_timeline::{group_wake_awake, group_wake_plan, resolve_local_clock};

use super::{DbResult, Store};

const MINUTE: i64 = 60_000;

impl Store {
    pub(crate) fn dream_delay(
        &self,
        card: &CharacterCardDto,
        at: i64,
        offset: i32,
    ) -> DbResult<Option<i64>> {
        let clock = resolve_local_clock(at, offset);
        let Some(plan) = self.portrait(&card.id, &clock.local_date, true, false)? else {
            return Ok(None);
        };
        if plan.notes.is_empty() {
            return Ok(Some(0)); // Invalidated portrait: local cleanup, no network.
        }
        self.read_with(|db| {
            // Read the existing day plan and card defaults, never generate one or
            // change presence. Overnight chats can move the next rest into tomorrow.
            for day in 0..=1 {
                let when = at + day * 1440 * MINUTE;
                let schedule = group_wake_plan(db, card, when, offset)?;
                for slot in &schedule.slots {
                    if group_wake_awake(slot) {
                        continue;
                    }
                    let base = day * 1440 - i64::from(clock.minute_of_day);
                    let start = (base + i64::from(slot.start_minute)).max(0);
                    let end = base + i64::from(slot.end_minute);
                    if end - start >= 15 {
                        return Ok(Some((start + 15) * MINUTE));
                    }
                }
            }
            // A sleepless character can still consolidate during app inactivity.
            Ok(Some(2 * 60 * MINUTE))
        })
    }
}
