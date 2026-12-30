use std::collections::BTreeSet;

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::super::input::{grounded, safe_field};
use super::super::terms::normalize;
use super::{clean_text, DbResult, Mentions};

#[cfg(test)]
mod tests;

const ARCHIVE_ROWS: usize = 84;
const ARCHIVE_BYTES: usize = 30_000;
const RETAIN_ROWS: usize = 44;
const RETAIN_BYTES: usize = 16_000;
const BLOCK_ROWS: usize = 48;
const BLOCK_BYTES: usize = 20_000;
const QUIET_MS: i64 = 20 * 60_000;

pub(super) struct Archive {
    retained: i64,
    boundary: i64,
    messages: Vec<ArchiveMessage>,
    previous: Vec<RecentThread>,
    pub(super) more: bool,
}

struct ArchiveMessage {
    reference: String,
    id: String,
    speaker: String,
    text: String,
    date: String,
}

#[derive(Deserialize)]
pub(super) struct ProposedThread {
    text: String,
    refs: Vec<String>,
}

#[derive(Deserialize, Serialize)]
pub(super) struct RecentThread {
    text: String,
    message_ids: BTreeSet<String>,
}

struct Row {
    position: i64,
    user: bool,
    at: i64,
    bytes: usize,
}

fn ready(count: usize, bytes: usize) -> bool {
    count >= ARCHIVE_ROWS || bytes >= ARCHIVE_BYTES
}

impl Archive {
    pub(super) fn load(db: &Connection, group: &str) -> DbResult<Option<Self>> {
        let (retained, previous): (i64, String) = db
            .prepare_cached(
                "SELECT retained_position,recent_threads FROM chat_groups WHERE group_id=?1",
            )?
            .query_row([group], |row| Ok((row.get(0)?, row.get(1)?)))?;
        let mut rows = db.prepare_cached(
            "SELECT position,sender_card_id IS NULL AND message_kind='chat' AND recalled=0,sent_at_ms,
                 min(length(CAST(content AS BLOB)),6000)+length(CAST(sender_name AS BLOB))+32
                 +CASE WHEN sticker_id IS NOT NULL OR sticker_media_json IS NOT NULL OR sticker_desc IS NOT NULL
                       THEN min(coalesce(length(CAST(sticker_desc AS BLOB)),0),720)+14 ELSE 0 END
                 +CASE WHEN photo_count>0 THEN 9 ELSE 0 END
             FROM group_messages WHERE group_id=?1 AND position>=?2 ORDER BY position",
        )?;
        let rows: Vec<Row> = rows
            .query_map(params![group, retained], |row| {
                Ok(Row {
                    position: row.get(0)?,
                    user: row.get(1)?,
                    at: row.get(2)?,
                    bytes: row.get::<_, i64>(3)?.max(0) as usize,
                })
            })?
            .collect::<Result<_, _>>()?;
        let bytes = rows.iter().map(|row| row.bytes).sum();
        if !ready(rows.len(), bytes) {
            return Ok(None);
        }

        let mut tail_bytes = 0;
        let byte_start = rows
            .iter()
            .rposition(|row| {
                tail_bytes += row.bytes;
                tail_bytes > RETAIN_BYTES
            })
            .map_or(0, |index| index + 1);
        let target = byte_start
            .max(rows.len().saturating_sub(RETAIN_ROWS))
            .max(1);
        // A migrated group can have much more history than fits in one request.
        let mut block_bytes = 0;
        let block_end = rows
            .iter()
            .take(BLOCK_ROWS)
            .take_while(|row| {
                block_bytes += row.bytes;
                block_bytes <= BLOCK_BYTES
            })
            .count()
            .min(rows.len() - 1);
        let Some(cut) = (1..=target.min(block_end))
            .rev()
            .chain((target + 1)..=block_end)
            .find(|&index| rows[index].user || rows[index].at - rows[index - 1].at >= QUIET_MS)
        else {
            return Ok(None);
        };
        let boundary = rows[cut].position;
        let mut stmt = db.prepare_cached(
            "SELECT position,message_id,sender_name,content,sender_card_id IS NOT NULL,local_date,mentions_json
             FROM group_messages WHERE group_id=?1 AND position>=?2 AND position<?3
               AND recalled=0 AND message_kind='chat' ORDER BY position",
        )?;
        let mut scanned = stmt.query(params![group, retained, boundary])?;
        let mut messages = Vec::new();
        while let Some(row) = scanned.next()? {
            let is_ai: bool = row.get(4)?;
            // Directed user requests belong to role memory. Peer responses still
            // describe what happened in the shared conversation.
            if !is_ai && serde_json::from_str::<Mentions>(row.get_ref(6)?.as_str()?)?.direct().is_some() {
                continue;
            }
            let content = row.get_ref(3)?.as_str()?;
            if let Some(text) = clean_text(content, is_ai) {
                messages.push(ArchiveMessage {
                    reference: format!("m{}", row.get::<_, i64>(0)?),
                    id: row.get(1)?,
                    speaker: row.get(2)?,
                    text,
                    date: row.get(5)?,
                });
            }
        }
        if messages.is_empty() {
            return Ok(None);
        }
        Ok(Some(Self {
            retained,
            boundary,
            messages,
            previous: visible_threads(db, group, &previous)?,
            more: ready(
                rows.len() - cut,
                rows[cut..].iter().map(|row| row.bytes).sum(),
            ),
        }))
    }

    pub(super) fn prompt_data(&self) -> Value {
        let messages: Vec<_> = self.messages.iter().map(|row| {
            json!({"id":row.reference,"speaker":row.speaker,"text":row.text,"date":row.date})
        }).collect();
        let previous: Vec<_> = self
            .previous
            .iter()
            .enumerate()
            .map(|(index, thread)| json!({"id":format!("t{}",index + 1),"text":thread.text}))
            .collect();
        json!({"messages":messages,"previous":previous})
    }

    pub(super) fn validate(&self, proposed: Vec<ProposedThread>) -> Option<Vec<RecentThread>> {
        let mut seen = BTreeSet::new();
        let mut has_new_evidence = false;
        let threads: Vec<_> = proposed
            .into_iter()
            .take(8)
            .filter_map(|thread| {
                let text = thread.text.trim();
                if !safe_field(text, 5..=160) || thread.refs.len() > 8 {
                    return None;
                }
                let mut references = Vec::new();
                let mut ids = BTreeSet::new();
                let mut new_evidence = false;
                for reference in thread.refs {
                    if let Some(row) = self.messages.iter().find(|row| row.reference == reference) {
                        references.extend([row.text.as_str(), row.date.as_str()]);
                        ids.insert(row.id.clone());
                        new_evidence = true;
                    } else {
                        let index = reference
                            .strip_prefix('t')?
                            .parse::<usize>()
                            .ok()?
                            .checked_sub(1)?;
                        let prior = self.previous.get(index)?;
                        references.push(prior.text.as_str());
                        ids.extend(prior.message_ids.iter().cloned());
                    }
                }
                if ids.len() > 48 || !grounded(text, &references) || !seen.insert(normalize(text)) {
                    return None;
                }
                has_new_evidence |= new_evidence;
                Some(RecentThread {
                    text: text.to_owned(),
                    message_ids: ids,
                })
            })
            .take(4)
            .collect();
        (!threads.is_empty() && has_new_evidence).then_some(threads)
    }

    pub(super) fn commit(
        &self,
        db: &Connection,
        group: &str,
        threads: &[RecentThread],
    ) -> DbResult<bool> {
        for thread in threads {
            if !visible(db, group, &thread.message_ids)? {
                return Ok(false);
            }
        }
        Ok(db.execute(
            "UPDATE chat_groups SET retained_position=?2,recent_threads=?3
             WHERE group_id=?1 AND retained_position=?4",
            params![
                group,
                self.boundary,
                serde_json::to_string(threads)?,
                self.retained
            ],
        )? != 0)
    }
}

fn visible(db: &Connection, group: &str, ids: &BTreeSet<String>) -> DbResult<bool> {
    Ok(db.prepare_cached(
        "SELECT NOT EXISTS(
             SELECT 1 FROM json_each(?2) AS evidence WHERE NOT EXISTS(
                 SELECT 1 FROM group_messages AS m WHERE m.group_id=?1 AND m.message_id=evidence.value
                   AND m.recalled=0 AND m.message_kind='chat'
             )
         )",
    )?.query_row(params![group, serde_json::to_string(ids)?], |row| row.get(0))?)
}

fn visible_threads(db: &Connection, group: &str, stored: &str) -> DbResult<Vec<RecentThread>> {
    let mut threads = Vec::new();
    for thread in serde_json::from_str::<Vec<RecentThread>>(stored)? {
        if visible(db, group, &thread.message_ids)? {
            threads.push(thread);
        }
    }
    Ok(threads)
}

pub(crate) fn group_recent_threads(
    db: &Connection,
    group: &str,
    stored: &str,
) -> DbResult<Vec<String>> {
    Ok(visible_threads(db, group, stored)?
        .into_iter()
        .map(|thread| thread.text)
        .collect())
}
