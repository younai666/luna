//! Property tests backed by real SQLite v1 (`private_chat.sqlite3`) and v26 (`memory.sqlite3`),
//! transfer ledger deduplication/undo, read-only call projection, DM-to-group schedule isolation,
//! `DialogueContext::compact`, and atomic file replacement.
//!
//! Maps to:
//! - `BUG-R20` / `INV-R06`: `DialogueContext::compact` evidence-over-impression & idempotence
//! - `BUG-R23` / `INV-R10`: Transfer dedup on re-import & undo protection for edited/pinned notes
//! - `BUG-R27` / `BUG-R28` / `INV-R12` / `INV-R13`: DM `ChatMutation` isolation from `group_presence`
//! - `BUG-R29` / `INV-R11`: Read-only `call_timeline_note` projection (zero DB mutations)
//! - `BUG-R43` / `INV-R24`: PrivateChat v1 paged read & `history_prefix` equivalence to full scan
//! - `BUG-R44` / `INV-R25`: `atomic_file::replace` leaves no partial bytes or temp artifacts

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::api::character_memory::PortableMemory;
use crate::api::private_chat::{
    open_private_chat_database, PrivateChatBatchDto, PrivateChatConversationDto,
    PrivateChatEditDto, PrivateChatInsertionDto, PrivateChatMessageDto, PrivateChatRecallDto,
    PrivateChatSender,
};
use crate::api::provider_config::CharacterCardDto;
use crate::atomic_file;
use crate::living_timeline::{
    call_timeline_note, group_presence, Availability, CharacterCondition, Energy, MoodTone,
    PlanSource, TimelineSlot,
};
use crate::memory::{DialogueContext, Store, SCHEMA_VERSION};

use super::harness::{
    check, check_property, fail, gen_offset_minutes, gen_timestamp_ms, gen_unicode_string,
    shrink_vec,
};

static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let id = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "luna-prop-{label}-{}-{id}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn make_note(content: &str, topic: &str, phase: &str) -> PortableMemory {
    PortableMemory {
        content: content.to_owned(),
        date: None,
        importance: 3,
        expires_on: None,
        archived: false,
        topic: topic.to_owned(),
        phase: phase.to_owned(),
        conflict: None,
    }
}

/// BUG-R20 / INV-R06: `DialogueContext::compact()` is idempotent, removes exact duplicates,
/// and guarantees an observation beats an identical subjective `impression`.
#[test]
fn prop_dialogue_context_compact_invariants() {
    let labels = [
        "相处边界",
        "相处片段",
        "共同经历",
        "过往共同经历",
        "已结束，勿追问",
        "尚未结束，结果未知",
        "你的近况",
        "你的近况，已结束",
        "你的近况，上次仍在进行",
    ];
    let bodies = [
        "用户喜欢喝冰美式",
        "不要叫用户小名",
        "周末一起去看了展",
        "猫的名字叫Pip",
        "准备周五出门",
        "昨天买了蓝色的杯子",
    ];
    check_property(
        "BUG-R20/INV-R06 DialogueContext::compact evidence-over-impression & idempotence",
        300,
        |rng| {
            let n_bg = rng.range_usize(0, 6);
            let mut recent_background = Vec::with_capacity(n_bg);
            for _ in 0..n_bg {
                let body = *rng.choose(&bodies);
                if rng.bool_prob(3, 4) {
                    let label = *rng.choose(&labels);
                    recent_background.push(format!("2026-12-19 · {label}：{body}"));
                } else {
                    recent_background.push(body.to_owned());
                }
            }
            let n_obs = rng.range_usize(0, 5);
            let observations: Vec<String> = (0..n_obs)
                .map(|_| (*rng.choose(&bodies)).to_owned())
                .collect();
            let impression = if rng.bool_prob(3, 4) {
                (*rng.choose(&bodies)).to_owned()
            } else {
                String::new()
            };
            (impression, recent_background, observations)
        },
        |_| Vec::new(),
        |(impression, recent_background, observations)| {
            let mut ctx = DialogueContext {
                impression: impression.clone(),
                recent_background: recent_background.clone(),
                observations: observations.clone(),
                ..Default::default()
            };
            ctx.compact();

            // 1. No exact duplicates within recent_background or observations.
            let mut bg_set = std::collections::BTreeSet::new();
            for line in &ctx.recent_background {
                if !bg_set.insert(line.as_str()) {
                    return fail(format!("duplicate in recent_background: {line:?}"));
                }
            }
            let mut obs_set = std::collections::BTreeSet::new();
            for note in &ctx.observations {
                if !obs_set.insert(note.as_str()) {
                    return fail(format!("duplicate in observations: {note:?}"));
                }
            }
            // 2. If impression equals any surviving observation or background entry, impression must be cleared.
            let imp = ctx.impression.trim();
            if !imp.is_empty() {
                if ctx.observations.iter().any(|o| o == imp) {
                    return fail(format!("impression shadowed matching observation: {imp:?}"));
                }
                if ctx.recent_background.iter().any(|b| b == imp) {
                    return fail(format!("impression shadowed matching recent_background: {imp:?}"));
                }
            }
            // 3. Idempotence: compacting twice changes nothing.
            let snap_imp = ctx.impression.clone();
            let snap_bg = ctx.recent_background.clone();
            let snap_obs = ctx.observations.clone();
            ctx.compact();
            if ctx.impression != snap_imp
                || ctx.recent_background != snap_bg
                || ctx.observations != snap_obs
            {
                return fail("DialogueContext::compact is not idempotent");
            }
            Ok(())
        },
    );
}

/// BUG-R23 / INV-R10: Transfer preview/import deduplicates 100% of exact repeats,
/// and undo protects edited/pinned notes while deleting untouched imported rows.
#[test]
fn prop_transfer_dedup_and_undo_protection() {
    let dir = TempDir::new("transfer");
    let store = Store::at(&dir.0).expect("open memory store");
    // Verify v26 schema version.
    let ver: i64 = store
        .read_with(|conn| Ok(conn.query_row("PRAGMA user_version", [], |r| r.get(0))?))
        .expect("read schema version");
    assert_eq!(ver, SCHEMA_VERSION as i64, "memory schema version must stay v26");

    let mut card_seq = 0usize;
    check_property(
        "BUG-R23/INV-R10 transfer dedup & undo safety",
        200,
        |rng| {
            let n = rng.range_usize(1, 5);
            let mut items = Vec::with_capacity(n);
            let pool = ["喜欢喝拿铁", "养了一只橘猫", "住处靠海边", "每周三打球", "对花生过敏"];
            for _ in 0..n {
                let base = *rng.choose(&pool);
                let content = if rng.bool_prob(2, 3) {
                    base.to_owned()
                } else {
                    format!("{base}{}", rng.range_usize(1, 4))
                };
                let touch_idx = rng.bool_prob(1, 2);
                items.push((content, touch_idx));
            }
            items
        },
        |v| shrink_vec(v, |_| Vec::new()),
        |items| {
            card_seq += 1;
            let card = format!("prop-card-{card_seq}");
            let notes: Vec<PortableMemory> = items
                .iter()
                .map(|(c, _)| make_note(c, "", ""))
                .collect();
            let unique_count = {
                let mut s = std::collections::BTreeSet::new();
                for (c, _) in items {
                    s.insert(c.as_str());
                }
                s.len() as u32
            };

            let imported = store
                .import_notes(&card, notes.clone(), "2026-12-19", 1_767_225_600_000)
                .map_err(|e| e.to_string())?;
            if imported != unique_count {
                return fail(format!("expected {unique_count} unique imports, got {imported}"));
            }
            // Re-preview & re-import identical notes: must skip 100%.
            let preview = store
                .preview_notes(&card, notes.clone())
                .map_err(|e| e.to_string())?;
            if !preview.entries.is_empty() || preview.skipped != notes.len() as u32 {
                return fail(format!(
                    "re-preview did not skip all: entries={}, skipped={}, expected={}",
                    preview.entries.len(),
                    preview.skipped,
                    notes.len()
                ));
            }
            let reimported = store
                .import_notes(&card, notes, "2026-12-19", 1_767_225_600_001)
                .map_err(|e| e.to_string())?;
            if reimported != 0 {
                return fail(format!("re-import inserted {reimported} duplicates"));
            }

            // Simulate user editing one imported note (updating updated_at_ms > imported).
            let mut protected = 0u32;
            let touch_content = items
                .iter()
                .find(|(_, touch)| *touch)
                .map(|(c, _)| c.clone());
            if let Some(target) = &touch_content {
                let changed = store
                    .write_with(|tx| {
                        let n = tx.execute(
                            "UPDATE memories SET updated_at_ms = updated_at_ms + 5000
                             WHERE card_id=?1 AND content=?2 AND retired=0",
                            rusqlite::params![card, target],
                        )?;
                        Ok(n)
                    })
                    .map_err(|e| e.to_string())?;
                if changed > 0 {
                    protected = 1;
                }
            }

            let batches = store.batches(&card).map_err(|e| e.to_string())?;
            let expected_undoable = unique_count - protected;
            if expected_undoable == 0 {
                if !batches.is_empty() {
                    return fail(format!(
                        "expected 0 undoable batches when all notes protected, got {}",
                        batches.len()
                    ));
                }
            } else {
                if batches.len() != 1 {
                    return fail(format!("expected 1 batch, got {}", batches.len()));
                }
                let undone = store
                    .undo_notes(&card, &batches[0].id, 1_767_225_610_000)
                    .map_err(|e| e.to_string())?;
                if undone != expected_undoable {
                    return fail(format!(
                        "undo removed {undone}, expected {expected_undoable} (unique={unique_count}, protected={protected})"
                    ));
                }
            }
            let remaining: u32 = store
                .read_with(|conn| {
                    Ok(conn.query_row(
                        "SELECT COUNT(*) FROM memories WHERE card_id=?1 AND retired=0",
                        [&card],
                        |r| r.get(0),
                    )?)
                })
                .map_err(|e| e.to_string())?;
            if remaining != protected {
                return fail(format!("remaining={remaining}, expected protected={protected}"));
            }
            Ok(())
        },
    );
}

/// BUG-R27 / BUG-R29 / INV-R11 / INV-R13:
/// - `call_timeline_note` performs zero SQLite mutations across all timestamps/offsets/openings.
/// - `group_presence` never leaks private DM `ChatMutation` location/activity/mood.
#[test]
fn prop_timeline_call_readonly_and_group_isolation() {
    const SECRET: &str = "SECRET_DM_MARKER_9942";
    let dir = TempDir::new("timeline-iso");
    let store = Store::at(&dir.0).expect("open memory store");
    let card_id = "iso-card";
    let card = CharacterCardDto {
        id: card_id.to_owned(),
        name: "Luna".to_owned(),
        ..Default::default()
    };
    let slots = vec![TimelineSlot {
        start_minute: 0,
        end_minute: 1440,
        label: "日常".to_owned(),
        location: format!("秘密地点-{SECRET}"),
        activity: format!("秘密活动-{SECRET}"),
        mood: format!("秘密心情-{SECRET}"),
        condition: CharacterCondition {
            availability: Availability::Available,
            energy: Energy::Normal,
            tone: MoodTone::Neutral,
        },
        source: PlanSource::ChatMutation,
        group_scene: false,
    }];
    store
        .write_with(|tx| {
            tx.execute(
                "INSERT INTO character_daily_plans(card_id, local_date, weekday_label, weather_summary, slots_json, generated_at_ms)
                 VALUES(?1, '2026-01-01', '周四', '晴', ?2, 1000)",
                rusqlite::params![card_id, serde_json::to_string(&slots)?],
            )?;
            Ok(())
        })
        .expect("seed plan");

    let before_snapshot = || {
        store
            .read_with(|conn| {
                let plans: Vec<(String, String)> = conn
                    .prepare("SELECT local_date, slots_json FROM character_daily_plans WHERE card_id=?1 ORDER BY local_date")?
                    .query_map([card_id], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<Result<_, _>>()?;
                let lives: Vec<(String, String, i64)> = conn
                    .prepare("SELECT local_date, activity, updated_at_ms FROM character_live_states WHERE card_id=?1")?
                    .query_map([card_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                    .collect::<Result<_, _>>()?;
                Ok((plans, lives))
            })
            .expect("snapshot")
    };
    let baseline = before_snapshot();

    check_property(
        "BUG-R27/BUG-R29/INV-R11/INV-R13 call readonly & DM->group isolation",
        250,
        |rng| (gen_timestamp_ms(rng), gen_offset_minutes(rng), rng.bool(), rng.bool()),
        |_| Vec::new(),
        |&(ts, offset, opening, recent)| {
            let note = store
                .read_with(|conn| call_timeline_note(conn, card_id, ts, offset, opening))
                .map_err(|e| e.to_string())?;
            if note.is_empty() {
                return fail("call_timeline_note returned empty string");
            }
            let (projected, _awake) = store
                .read_with(|conn| group_presence(conn, &card, ts, offset, recent))
                .map_err(|e| e.to_string())?;
            for field in [&projected.location, &projected.activity, &projected.mood] {
                if field.contains(SECRET) {
                    return fail(format!("DM ChatMutation leaked into group_presence: {field:?}"));
                }
            }
            let after = before_snapshot();
            if after != baseline {
                return fail("call_timeline_note or group_presence mutated SQLite state");
            }
            Ok(())
        },
    );
}

fn make_msg(id: &str, text: &str, sent_at: i64, recalled: bool, is_call: bool) -> PrivateChatMessageDto {
    PrivateChatMessageDto {
        is_system_event: None,
        voice_path: None,
        call_id: is_call.then(|| id.to_owned()),
        snapshot_ids: None,
        id: id.to_owned(),
        sender: PrivateChatSender::User,
        text: text.to_owned(),
        photos: vec![],
        sticker: None,
        sender_card_id: None,
        sender_name: None,
        mentioned_card_ids: vec![],
        is_mention_all: false,
        reaction_emoji: None,
        sent_at_ms: Some(sent_at),
        sent_at_offset_minutes: None,
        local_date: None,
        recall: recalled.then(|| PrivateChatRecallDto {
            text: text.to_owned(),
            at_ms: sent_at + 10,
        }),
        reply_to_message_id: None,
        reply_group_id: None,
        interjected_during_reply_id: None,
        reply_turn_id: None,
        reply_state: None,
        reply_deferred: false,
        delivery_timing: None,
    }
}

/// BUG-R43 / INV-R24: PrivateChat v1 paged reads match full-scan order, IDs, and `history_prefix`
/// indexed row counts & recalled IDs (including `call_*` UI-only record exclusion).
#[test]
fn prop_private_chat_paged_read_equivalence() {
    let dir = TempDir::new("pchat-paging");
    let db = open_private_chat_database(dir.0.to_string_lossy().into_owned())
        .expect("open private chat db");

    let mut conv_seq = 0usize;
    check_property(
        "BUG-R43/INV-R24 PrivateChat v1 paging & history_prefix equivalence",
        200,
        |rng| {
            let count = rng.range_usize(1, 30);
            let page_size = rng.range_usize(1, 10) as u32;
            let mut flags = Vec::with_capacity(count);
            for _ in 0..count {
                let rec = rng.bool_prob(1, 4);
                let is_call = !rec && rng.bool_prob(1, 6);
                flags.push((rec, is_call));
            }
            let prefix_cut = rng.range_usize(0, count);
            (flags, page_size, prefix_cut)
        },
        |_| Vec::new(),
        |(flags, page_size, prefix_cut)| {
            conv_seq += 1;
            let conv_id = format!("conv-{conv_seq}");
            let messages: Vec<PrivateChatMessageDto> = flags
                .iter()
                .enumerate()
                .map(|(i, &(rec, is_call))| {
                    let id = if is_call {
                        format!("call_{conv_seq}_{i}")
                    } else {
                        format!("m-{conv_seq}-{i}")
                    };
                    make_msg(&id, &format!("msg {i}"), 1000 + i as i64 * 100, rec, is_call)
                })
                .collect();
            db.commit(PrivateChatBatchDto {
                conversations: vec![PrivateChatConversationDto {
                    id: conv_id.clone(),
                    card_id: Some("card".to_owned()),
                    title: "test".to_owned(),
                    pinned: false,
                    archived: false,
                    unread_count: 0,
                }],
                deleted_ids: vec![],
                edits: vec![PrivateChatEditDto {
                    conversation_id: conv_id.clone(),
                    removed_ids: vec![],
                    updates: vec![],
                    insertions: vec![PrivateChatInsertionDto {
                        after_id: None,
                        messages: messages.clone(),
                    }],
                }],
                state: None,
                drafts: vec![],
            })
            .map_err(|e| e.to_string())?;

            // Walk backward using `page` and reconstruct forward chronological sequence.
            let mut collected: Vec<PrivateChatMessageDto> = Vec::new();
            let mut before: Option<i64> = None;
            let mut guard = 0usize;
            loop {
                guard += 1;
                if guard > 100 {
                    return fail("pagination loop did not terminate");
                }
                let p = db
                    .page(conv_id.clone(), before, *page_size)
                    .map_err(|e| e.to_string())?;
                let mut batch = p.messages;
                batch.reverse();
                collected.extend(batch);
                match p.next_before {
                    Some(cursor) => {
                        if let Some(prev) = before {
                            if cursor >= prev {
                                return fail(format!("non-decreasing cursor: {prev} -> {cursor}"));
                            }
                        }
                        before = Some(cursor);
                    }
                    None => break,
                }
            }
            collected.reverse();
            if collected.len() != messages.len() {
                return fail(format!("paged len {} != full len {}", collected.len(), messages.len()));
            }
            for (got, exp) in collected.iter().zip(&messages) {
                if got.id != exp.id || got.text != exp.text || got.recall != exp.recall {
                    return fail(format!("mismatch at {}: got {:?}", exp.id, got.id));
                }
            }

            // Oracle check for `history_prefix` partial-index equivalence.
            // `private_chat_messages` spaces freshly inserted rows by POSITION_STEP = 1 << 20 starting at 1 << 20.
            let before_pos = (*prefix_cut as i64 + 1) * (1i64 << 20);
            let prefix = db
                .history_prefix(conv_id.clone(), before_pos)
                .map_err(|e| e.to_string())?;
            let slice = &messages[..*prefix_cut];
            let exp_calls = slice
                .iter()
                .filter(|m| m.id.starts_with("call_") && m.call_id.as_deref() == Some(m.id.as_str()))
                .count() as u32;
            let exp_indexed = slice.len() as u32 - exp_calls;
            let mut exp_recalled: Vec<&str> = slice
                .iter()
                .filter(|m| m.recall.is_some())
                .map(|m| m.id.as_str())
                .collect();
            exp_recalled.sort();
            let mut got_recalled: Vec<&str> =
                prefix.recalled_ids.iter().map(String::as_str).collect();
            got_recalled.sort();
            if prefix.indexed_rows != exp_indexed {
                return fail(format!(
                    "history_prefix indexed_rows={} != expected {exp_indexed} (cut={prefix_cut})",
                    prefix.indexed_rows
                ));
            }
            if got_recalled != exp_recalled {
                return fail(format!(
                    "history_prefix recalled_ids={got_recalled:?} != expected {exp_recalled:?}"
                ));
            }
            Ok(())
        },
    );
}

/// BUG-R44 / INV-R25: `atomic_file::replace` preserves exact bytes and leaves zero temp files.
#[test]
fn prop_atomic_file_replace_integrity() {
    let dir = TempDir::new("atomic");
    let target = dir.0.join("state.dat");
    check(
        "BUG-R44/INV-R25 atomic_file::replace exactness & no leftovers",
        |rng| gen_unicode_string(rng, 256),
        |_| Vec::new(),
        |payload| {
            atomic_file::replace(&target, payload.as_bytes()).map_err(|e| e.to_string())?;
            let read_back = std::fs::read(&target).map_err(|e| e.to_string())?;
            if read_back != payload.as_bytes() {
                return fail("read-back bytes did not match written payload");
            }
            let entries: Vec<_> = std::fs::read_dir(&dir.0)
                .map_err(|e| e.to_string())?
                .filter_map(Result::ok)
                .collect();
            if entries.len() != 1 {
                return fail(format!("unexpected leftover temp files: {}", entries.len()));
            }
            Ok(())
        },
    );
}
