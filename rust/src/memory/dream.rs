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
        let needs_local_cleanup = self.read_with(|db| {
            let row: Option<(bool, String)> = rusqlite::OptionalExtension::optional(
                db.query_row(
                    "SELECT manual_impression, impression FROM role_memory WHERE card_id=?1 AND deleted=0",
                    [&card.id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                ),
            )?;
            let Some((manual, stored)) = row else {
                return Ok(false);
            };
            if manual || stored.is_empty() {
                return Ok(false);
            }
            let activity = super::store::Activity::read(db, &card.id, &clock.local_date)?;
            let status = super::store::portrait_status(db, &card.id, &clock.local_date, &activity)?;
            Ok(status.text.is_empty())
        })?;
        if needs_local_cleanup {
            return Ok(Some(0));
        }
        if !self.needs_consolidation(&card.id, &clock.local_date, at)? {
            return Ok(None);
        }
        self.read_with(|db| {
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
            Ok(Some(2 * 60 * MINUTE))
        })
    }
}
