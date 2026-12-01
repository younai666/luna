use rusqlite::{params, Connection};

use super::DbResult;
use crate::api::character_memory::MemoryActivation;

const MIN_STRENGTH: f64 = 0.05;
const BASE_HALF_LIFE: f64 = 12.0;
const MAX_RECALL_DAYS: u32 = 8;
const HALF_LIFE_PER_RECALL: f64 = 2.0;
// The most reinforced note reaches the floor after 122 chat days.
const MAX_ACTIVITY_DAYS: usize = 128;

pub(super) fn utc_day(sent_at_ms: i64) -> Option<String> {
    (sent_at_ms > 0)
        .then(|| chrono::DateTime::from_timestamp_millis(sent_at_ms))
        .flatten()
        .map(|time| time.date_naive().to_string())
        .filter(|day| day.len() == 10)
}

pub(super) struct ActivityClock(Vec<String>);

impl ActivityClock {
    pub(super) fn read(conn: &Connection, card: &str, today: &str) -> DbResult<Self> {
        let mut query = conn.prepare_cached(
            "SELECT local_date FROM memory_activity_days WHERE card_id=?1 AND local_date<=?2
             ORDER BY local_date DESC LIMIT ?3",
        )?;
        let days = query
            .query_map(params![card, today, MAX_ACTIVITY_DAYS], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(Self(days))
    }

    pub(super) fn strength(&self, pinned: bool, engaged_on: &str, recall_days: u32) -> f64 {
        if pinned {
            return 1.0;
        }
        let elapsed = self.0.partition_point(|day| day.as_str() > engaged_on);
        let half_life =
            BASE_HALF_LIFE + f64::from(recall_days.min(MAX_RECALL_DAYS)) * HALF_LIFE_PER_RECALL;
        (-(elapsed as f64) / half_life).exp2().max(MIN_STRENGTH)
    }
}

impl MemoryActivation {
    pub(super) fn from_strength(strength: f64, manually_archived: bool) -> Self {
        if manually_archived || strength < 0.22 {
            Self::Archived
        } else if strength < 0.60 {
            Self::Faded
        } else {
            Self::Active
        }
    }
}

pub(super) fn reinforce(
    conn: &Connection,
    card: &str,
    today: &str,
    ids: &[String],
) -> DbResult<usize> {
    let mut update = conn.prepare_cached(
        "UPDATE observations SET engaged_on=max(engaged_on,?3), last_recalled_on=?3,
           recall_days=min(recall_days+1,?4)
         WHERE card_id=?1 AND note_id=?2 AND state='active' AND pinned=0 AND manually_archived=0
           AND last_recalled_on<?3 AND (expires_on IS NULL OR expires_on>=?3)",
    )?;
    let mut changed = 0;
    for id in ids {
        changed += update.execute(params![card, id, today, MAX_RECALL_DAYS])?;
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activity_clock_uses_chat_days_and_has_a_nonzero_floor() {
        let days = (1..=128).rev().map(|day| format!("{day:03}")).collect();
        let clock = ActivityClock(days);
        assert_eq!(clock.strength(false, "128", 0), 1.0);
        assert_eq!(clock.strength(false, "116", 0), 0.5);
        assert!(clock.strength(false, "116", 4) > 0.5);
        assert_eq!(clock.strength(false, "000", 0), MIN_STRENGTH);
        assert_eq!(clock.strength(true, "000", 0), 1.0);
    }
}
