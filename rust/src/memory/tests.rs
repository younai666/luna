use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{json, Value};

use crate::api::character_memory::{
    MemoryActivation, MemoryHistoryMessageDto, MemoryHistorySyncDto,
};
use crate::api::chat_completion::{live_memory_evaluation, memory_prefix_hash, ChatTurnInput};
use crate::api::provider_config::ApiProtocol;

use super::{now_ms, RecallQuery, Store, IMPRESSION_LIMIT};

const CARD: &str = "moon";
const CHAT: &str = "chat_50";
const MAX_RECALL: usize = 5;
const LIMIT: u32 = 200_000;

mod dream;
mod group_recall;

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "luna-memory-{}-{}-{}",
            std::process::id(),
            now_ms(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }

    fn open(&self) -> Store {
        Store::at(&self.0).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn exchange(turn: u32, text: &str, local_date: &str) -> Vec<MemoryHistoryMessageDto> {
    [true, false]
        .into_iter()
        .enumerate()
        .map(|(i, is_user)| MemoryHistoryMessageDto {
            id: format!("m{turn}-{i}"),
            is_user,
            content: if is_user { text } else { "嗯，我在听。" }.to_owned(),
            images: 0,
            recalled: false,
            sent_at_ms: 10_000 * i64::from(turn) + i as i64,
            local_date: local_date.to_owned(),
            local_minute: None,
            sticker_sha256: None,
        })
        .collect()
}

fn request(
    store: &Store,
    conversation: &str,
    card: &str,
    messages: Vec<MemoryHistoryMessageDto>,
) -> MemoryHistorySyncDto {
    let checkpoint = store.checkpoint(conversation, card).unwrap();
    MemoryHistorySyncDto {
        conversation_id: conversation.to_owned(),
        card_id: card.to_owned(),
        expected_count: checkpoint.indexed_count,
        expected_last_id: checkpoint.last_message_id,
        expected_history_version: checkpoint.history_version,
        expected_timed_count: checkpoint.timed_count,
        local_minutes: Vec::new(),
        reset: false,
        messages,
    }
}

fn append(
    store: &Store,
    conversation: &str,
    card: &str,
    messages: Vec<MemoryHistoryMessageDto>,
    at: i64,
) {
    assert!(store
        .sync_history(request(store, conversation, card, messages), at)
        .unwrap()
        .is_some());
}

impl Store {
    fn context(
        &self,
        card: &str,
        conversation: Option<&str>,
        start: u32,
        day: &str,
        query: &str,
    ) -> super::store::DbResult<super::DialogueContext> {
        self.context_for_query(
            card,
            conversation,
            start,
            day,
            &RecallQuery::new(super::asks_about_chat(query), [(query, None)]),
            None,
        )
    }

    fn context_for_query(
        &self,
        card: &str,
        conversation: Option<&str>,
        start: u32,
        day: &str,
        query: &RecallQuery,
        request: Option<u32>,
    ) -> super::store::DbResult<super::DialogueContext> {
        self.recall(card, conversation, start, day, query, request, None)
    }
}
#[test]
fn suggestions_keep_ranked_pins_and_reserve_two_slots_for_fts() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let today = "2026-12-01";
    let matches = [
        "用户练冬泳时习惯带保温杯。",
        "用户的冬泳泳帽是蓝色的。",
        "用户休息日喜欢去西湾冬泳。",
        "用户跟朋友一起参加冬泳活动。",
    ];
    for text in matches {
        store
            .save_note(CARD, None, text, 2, false, today, 100)
            .unwrap();
    }
    let pinned = [
        "用户偏好绿色的帆布包。",
        "用户喜欢在书店买手账。",
        "用户习惯戴银色手表。",
        "用户收藏旧公交票。",
        "用户喜欢清晨逛菜市场。",
    ];
    for (i, text) in pinned.iter().enumerate() {
        let importance = if i == 0 { 5 } else { 3 };
        store
            .save_note(CARD, None, text, importance, true, today, 200 + i as i64)
            .unwrap();
        if i == 1 {
            let recall = store.context(CARD, None, 0, today, "冬泳").unwrap();
            assert_eq!(recall.observations.len(), MAX_RECALL);
            assert_eq!(recall.observations[..2], pinned[..2]);
            assert!(recall.observations[2..]
                .iter()
                .all(|text| matches.contains(&text.as_str())));
        }
    }
    let recall = store.context(CARD, None, 0, today, "冬泳").unwrap();
    assert_eq!(recall.observations.len(), MAX_RECALL);
    assert_eq!(recall.observations[..3], [pinned[0], pinned[4], pinned[3]]);
    assert!(recall.observations[3..]
        .iter()
        .all(|text| matches.contains(&text.as_str())));
    let no_terms = store.context(CARD, None, 0, today, "嗯").unwrap();
    assert_eq!(no_terms.observations.len(), MAX_RECALL);
    assert!(no_terms
        .observations
        .iter()
        .all(|text| pinned.contains(&text.as_str())));
    let explicit = store
        .context(CARD, None, 0, today, "你还记得冬泳吗？")
        .unwrap();
    assert_eq!(explicit.observations.len(), matches.len());
    assert!(explicit
        .observations
        .iter()
        .all(|text| matches.contains(&text.as_str())));
}

#[test]
fn a_pinned_fts_duplicate_still_leaves_room_for_archived_evidence() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let today = "2026-12-01";
    let pinned = "用户冬泳前喜欢喝热咖啡。";
    store
        .save_note(CARD, None, pinned, 5, true, today, 100)
        .unwrap();
    for i in 0..MAX_RECALL {
        let text = format!("用户常在第{i}个书架找漫画。");
        store
            .save_note(CARD, None, &text, 3, true, today, 101 + i as i64)
            .unwrap();
    }
    let source = "我最近在西湾练冬泳。";
    append(&store, CHAT, CARD, exchange(1, source, today), 100_000);
    let recall = store.context(CARD, Some(CHAT), 2, today, "冬泳").unwrap();
    assert_eq!(recall.observations.len(), 3);
    assert_eq!(recall.observations[0], pinned);
    assert_eq!(recall.earlier_user_words, [source]);
}

#[test]
fn recent_user_messages_resolve_followups_and_prune_weak_fts_matches() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let today = "2026-12-01";
    let glass = "用户收藏月球风化玻璃样本，来自静海。";
    let noise = "用户在海边收集风化岩石。";
    let baskets = "用户周末会练习竹编篮子。";
    for note in [glass, noise, baskets] {
        store
            .save_note(CARD, None, note, 3, false, today, 100)
            .unwrap();
    }

    let lookup = |messages: &[&str]| {
        store
            .context_for_query(
                CARD,
                Some(CHAT),
                0,
                today,
                &RecallQuery::new(false, messages.iter().map(|text| (*text, None))),
                None,
            )
            .unwrap()
            .observations
    };
    assert!(lookup(&["它呢？"]).is_empty());
    assert_eq!(lookup(&["它呢？", "嗯", "好", "月球风化玻璃样本"]), [glass]);
    assert_eq!(lookup(&["月球风化玻璃样本", "竹编篮子"]), [glass]);
    assert_eq!(lookup(&["竹编篮子", "嗯", "月球风化玻璃样本"]), [baskets]);
    assert!(!lookup(&["月球风化玻璃样本"]).contains(&noise.to_owned()));
}

#[test]
fn long_and_overnight_gaps_stop_old_fts_anchors_but_allow_explicit_recall() {
    use crate::chat_time::parse_message_time;
    use crate::memory::asks_about_chat;

    let fixture = Fixture::new();
    let store = fixture.open();
    let today = "2026-12-02";
    let note = "用户收藏月球风化玻璃样本，来自静海。";
    store
        .save_note(CARD, None, note, 3, false, today, 100)
        .unwrap();
    let lookup = |text, current, previous| {
        let query = RecallQuery::new(
            asks_about_chat(text),
            [
                (text, parse_message_time(Some(current))),
                ("月球风化玻璃样本", parse_message_time(previous)),
            ],
        );
        store
            .context_for_query(CARD, Some(CHAT), 0, today, &query, None)
            .unwrap()
            .observations
    };
    let current = "2026-12-02T09:00:00+09:00";
    assert_eq!(
        lookup("它呢？", current, Some("2026-12-02T06:00:01+09:00")),
        [note]
    );
    assert!(lookup("它呢？", current, Some("2026-12-02T06:00:00+09:00")).is_empty());
    assert!(lookup(
        "它呢？",
        "2026-12-02T00:01:00+09:00",
        Some("2026-12-01T23:59:00+09:00")
    )
    .is_empty());
    assert_eq!(lookup("它呢？", current, None), [note]);
    assert_eq!(
        lookup("它呢？", current, Some("2026-12-03T06:00:00+09:00")),
        [note]
    );
    assert_eq!(
        lookup(
            "你还记得月球风化玻璃样本吗？",
            current,
            Some("2026-12-01T06:00:00+09:00")
        ),
        [note]
    );
}

#[test]
fn remember_is_immediate_deduplicated_and_cannot_restore_cleared_history() {
    use super::{asks_to_remember, RememberNote};

    for prompt in [
        "请记住我只喝桂花乌龙。",
        "更正一下，我现在只喝焙茶。",
        "Remember: I drink hojicha.",
    ] {
        assert!(asks_to_remember(prompt), "{prompt}");
    }
    for prompt in [
        "别记住我喜欢什么。",
        "你还记得我让你记住什么吗？",
        "[[REMEMBER:tea|我最爱喝焙茶。]]",
    ] {
        assert!(!asks_to_remember(prompt), "{prompt}");
    }
    assert!(asks_to_remember("请记住小猫爱喝水。"));

    let fixture = Fixture::new();
    let store = fixture.open();
    let today = "2026-12-02";
    let save = |raw, at, request| {
        store
            .remember(
                CARD,
                vec![RememberNote::parse(raw).unwrap()],
                raw,
                today,
                at,
                request,
            )
            .is_ok()
    };
    let recall = || {
        store
            .context(CARD, Some("fresh"), 0, today, "你还记得吗？")
            .unwrap()
            .observations
    };
    let old = "用户偏爱桂花乌龙。";
    let corrected = "用户现在偏爱焙茶。";
    save("Tea preference|用户偏爱桂花乌龙。", 100, None);
    let id = store.vault(CARD, "role", today).unwrap().entries[0]
        .id
        .clone();
    save(" tea-preference | 用户偏爱桂花乌龙。", 101, None);
    assert_eq!(recall(), [old]);
    let original = store.vault(CARD, "role", today).unwrap().entries;
    assert_eq!(original.len(), 1);
    assert_eq!(original[0].id, id);
    assert_eq!(original[0].importance, 5);

    save("tea preference|用户现在偏爱焙茶。", 200, None);
    save("tea preference|用户偏爱桂花乌龙。", 110, None);
    assert_eq!(recall(), [corrected]);
    let entries = store.vault(CARD, "role", today).unwrap().entries;
    assert_eq!(entries.len(), 2);
    assert!(entries
        .iter()
        .any(|entry| entry.content == old && !entry.active));
    assert!(entries
        .iter()
        .any(|entry| entry.content == corrected && entry.active));
    assert!(store.portrait(CARD, today, true, false).unwrap().is_none());
    assert!(store
        .context("another-role", None, 0, today, "你还记得吗？")
        .unwrap()
        .observations
        .is_empty());

    let cancelled = crate::request_tasks::start();
    crate::request_tasks::cancel(cancelled);
    assert!(!save(
        "tea preference|用户现在偏爱红茶。",
        205,
        Some(cancelled)
    ));
    assert_eq!(recall(), [corrected]);
    store.clear_role(CARD, 210).unwrap();
    save("tea preference|用户现在偏爱红茶。", 205, None);
    assert!(recall().is_empty());
}

#[test]
fn remember_intent_requires_a_request_or_an_explicit_fact_correction() {
    use super::asks_to_remember;

    for text in [
        "记住小猫爱喝水。",
        "请你记下来：我每周三练琴。",
        "把我的饮茶偏好记下来。",
        "麻烦你记一下，我周末一般起得很晚。",
        "更正一下，我现在只喝焙茶。",
        "Remember: I drink hojicha.",
        "Please remember that I drink hojicha.",
    ] {
        assert!(asks_to_remember(text), "{text}");
    }
    for text in [
        "你居然还记住我的口味啦 宝宝",
        "我会记住今天的",
        "记住了这次的经历",
        "记住这句话真的好难",
        "记住这件事不容易",
        "记住了吗",
        "你刚才说错了吧，查一下 Flutter 最新版本。",
        "我说错了，是东京，帮我查一下东京天气。",
        "更正一下，我看错了，搜一下八股鱼。",
        "更正一下，我说的是 Flutter。",
        "我下次更正一下",
        "如果我让你记住呢",
        "I meant Flutter",
        "I was wrong.",
        "That song helps me remember this summer.",
        "Remember me",
        "Do you remember that?",
        "请记住我喜欢咖啡，但不要保存。",
        "请不要记住这个。",
    ] {
        assert!(!asks_to_remember(text), "{text}");
    }
}

#[test]
fn explicit_memory_recalls_a_bare_value_by_the_users_attribute_words() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let today = "2026-12-02";
    store
        .remember(
            CARD,
            vec![super::RememberNote::parse("最喜欢的虚构鸟类|Lapis Railbird").unwrap()],
            "Please remember this about me: my favorite fictional bird is the Lapis Railbird.",
            today,
            100,
            None,
        )
        .unwrap();
    let recalled = store
        .context(
            CARD,
            Some("fresh"),
            0,
            today,
            "What is my favorite fictional bird?",
        )
        .unwrap();
    assert_eq!(recalled.observations, ["Lapis Railbird"]);
}

#[test]
fn dialogue_positions_use_exact_local_windows_then_fall_back() {
    use crate::chat_time::parse_message_time;

    let fixture = Fixture::new();
    let store = fixture.open();
    let message = |id: &str, text: &str, when: &str, is_user, recalled| {
        use chrono::Timelike;
        let at = parse_message_time(Some(when)).unwrap();
        MemoryHistoryMessageDto {
            id: id.into(),
            content: text.into(),
            is_user,
            recalled,
            images: 0,
            sent_at_ms: at.timestamp_millis(),
            local_date: at.date_naive().to_string(),
            local_minute: Some(at.hour() * 60 + at.minute()),
            sticker_sha256: None,
        }
    };
    let write = |chat, card, messages: Vec<MemoryHistoryMessageDto>| {
        store
            .sync_history(request(&store, chat, card, messages), 123)
            .unwrap()
            .unwrap();
    };
    write(
        "yesterday",
        CARD,
        vec![
            message(
                "outside",
                "晨雾过河了。",
                "2026-12-01T09:20:00+09:00",
                true,
                false,
            ),
            message(
                "recall",
                "这条撤回了。",
                "2026-12-01T13:00:00+09:00",
                true,
                true,
            ),
            message(
                "opening",
                "纸月亮掉进水里了吗？",
                "2026-12-01T13:01:00+09:00",
                true,
                false,
            ),
            message(
                "reply",
                "它漂到西边的石桥了。",
                "2026-12-01T13:02:00+09:00",
                false,
                false,
            ),
            message(
                "closing",
                "我在桥头等天晴。",
                "2026-12-01T15:10:00+09:00",
                true,
                false,
            ),
        ],
    );
    write(
        "other-role",
        "other",
        vec![message(
            "private",
            "另一个角色的秘密。",
            "2026-12-01T16:00:00+09:00",
            true,
            false,
        )],
    );
    write(
        "deleted",
        CARD,
        vec![message(
            "deleted",
            "已删除会话。",
            "2026-12-01T17:00:00+09:00",
            true,
            false,
        )],
    );
    store.delete_conversation("deleted", CARD).unwrap();
    let today = "2026-12-02";
    let context = |question: &str| {
        let query = RecallQuery::new(
            true,
            [(
                question,
                parse_message_time(Some("2026-12-02T12:02:00-06:00")),
            )],
        );
        let result = store
            .context_for_query(CARD, Some("fresh"), 0, today, &query, None)
            .unwrap();
        serde_json::to_value(result.dialogue_quotes).unwrap()
    };
    let opening = context("那我昨天下午那个聊天，第一句话是什么？");
    assert_eq!(opening["scope"], "requested");
    assert_eq!(
        opening["lines"],
        json!([{"position":"first","at":"2026-12-01 13:01","speaker":"user","text":"纸月亮掉进水里了吗？"}])
    );
    let both =
        context("What was the first message and last message of our chat yesterday afternoon?");
    assert_eq!(both["lines"].as_array().unwrap().len(), 2);
    assert_eq!(both["lines"][1]["text"], "我在桥头等天晴。");
    let late = context("昨天晚上那段聊天第一句话是什么？");
    assert_eq!(late["scope"], "same_day");
    assert_eq!(late["lines"][0]["text"], "晨雾过河了。");
    let recent = context("前天中午的对话最后一句是什么？");
    assert_eq!(recent["scope"], "recent_conversation");
    assert_eq!(recent["lines"][0]["text"], "我在桥头等天晴。");
    assert_eq!(
        context("上次最后聊了什么？")["lines"][0]["text"],
        "我在桥头等天晴。"
    );

    let after_opening = parse_message_time(Some("2026-12-01T13:01:00+09:00"))
        .unwrap()
        .timestamp_millis();
    store.clear_role(CARD, after_opening).unwrap();
    let after_clear = context("昨天下午聊天第一句话是什么？");
    assert_eq!(after_clear["lines"][0]["text"], "它漂到西边的石桥了。");
    assert_eq!(after_clear["lines"][0]["speaker"], "assistant");
}

#[test]
fn edited_impression_keeps_its_last_sentence_through_recall() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let today = "2026-12-01";
    let ending = "。最后的角色设定🪐。";
    let impression = "月".repeat(IMPRESSION_LIMIT - ending.chars().count()) + ending;
    store.set_impression(CARD, &impression, 10).unwrap();
    assert!(store
        .set_impression(CARD, &(impression.clone() + "🪐"), 11)
        .is_err());
    let recalled = store.context(CARD, None, 0, today, "嗯").unwrap();
    assert_eq!(recalled.impression, impression);
    assert_eq!(
        store.vault(CARD, "Moon", today).unwrap().impression_limit as usize,
        IMPRESSION_LIMIT
    );
}

#[test]
fn manual_archive_is_reversible_and_keeps_retired_versions_out_of_recall() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let today = "2026-12-01";
    let note = "用户练习制作月球玻璃标本。";
    let replacement = "用户练习修复月球玻璃标本。";
    store
        .save_note(CARD, None, note, 4, true, today, 100)
        .unwrap();
    let entry = || {
        store
            .vault(CARD, "Moon", today)
            .unwrap()
            .entries
            .into_iter()
            .find(|entry| entry.active)
            .unwrap()
    };
    let first = entry();
    store
        .set_note_archived(CARD, &first.id, true, today, 101)
        .unwrap();
    assert!(!entry().pinned);
    assert_eq!(entry().activation, MemoryActivation::Archived);
    assert!(store
        .context(CARD, None, 0, today, "月球玻璃标本")
        .unwrap()
        .background_is_empty());
    store
        .save_note(CARD, Some(&first.id), replacement, 4, false, today, 102)
        .unwrap();
    let second = entry();
    assert_eq!(second.activation, MemoryActivation::Archived);
    assert_eq!(first.id, second.id);
    store
        .set_note_archived(CARD, &second.id, false, today, 104)
        .unwrap();
    assert_eq!(entry().activation, MemoryActivation::Active);
    assert_eq!(
        store
            .context(CARD, None, 0, today, "月球玻璃标本")
            .unwrap()
            .observations,
        [replacement]
    );
    store
        .set_note_archived(CARD, &second.id, true, today, 105)
        .unwrap();
    store.pin(CARD, &second.id, today, 106).unwrap();
    assert!(entry().pinned);
    assert_eq!(entry().activation, MemoryActivation::Active);
}

#[test]
fn legacy_migration_ignores_unsafe_rows_and_preserves_pins_and_raw_files() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let folder = fixture.0.join("memories");
    fs::create_dir(&folder).unwrap();
    let bytes = json!({"summary":"fake old concatenated summary","entries":[
        {"id":"bad1","content":"What did you almost call me?"},
        {"id":"bad2","content":"用户：Send only the code"},
        {"id":"bad3","content":"Would Saturday work for you"},
        {"id":"bad4","content":"用户询问周六是否可以"},
        {"id":"old","content":"用户家住旧港!","updated_at_ms":30},
        {"id":"star","content":"用户家住旧港。","pinned":true,"created_at_ms":20,"updated_at_ms":21}
    ]})
    .to_string();
    let old = folder.join("moon.json");
    fs::write(&old, &bytes).unwrap();
    let vault = store.vault(CARD, "Moon", "2026-12-01").unwrap();
    assert!(vault.summary.is_empty());
    assert_eq!(vault.entries.len(), 1);
    assert_eq!(vault.entries[0].id, "star");
    assert!(vault.entries[0].pinned);
    assert_eq!(vault.entries[0].created_at_ms, 20);
    assert_eq!(fs::read_to_string(&old).unwrap(), bytes);
    assert_eq!(
        fixture
            .open()
            .vault(CARD, "Moon", "2026-12-01")
            .unwrap()
            .entries,
        vault.entries
    );
    let broken = folder.join("broken.json");
    fs::write(&broken, [0xff, 0x12]).unwrap();
    assert!(store
        .vault("broken", "Broken", "2026-12-01")
        .unwrap()
        .entries
        .is_empty());
    assert!(fs::read_dir(&folder)
        .unwrap()
        .filter_map(Result::ok)
        .any(|file| file
            .file_name()
            .to_string_lossy()
            .starts_with("broken.json.corrupt-")));
}

#[test]
fn a_history_replacement_rejects_old_index_work_even_when_ids_are_reused() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let today = "2026-12-01";
    append(
        &store,
        CHAT,
        CARD,
        exchange(1, "I live in York.", today),
        15_000,
    );
    let queued = request(&store, CHAT, CARD, exchange(2, "I work in York.", today));
    let mut restored = request(&store, CHAT, CARD, exchange(1, "I live in Osaka.", today));
    restored.reset = true;
    restored.messages[1].sent_at_ms += 10;
    let checkpoint = store.sync_history(restored, 16_000).unwrap().unwrap();
    assert_eq!(checkpoint.last_message_id, queued.expected_last_id);
    assert_eq!(checkpoint.indexed_count, queued.expected_count);
    assert_eq!(checkpoint.last_sent_at_ms, 10_011);
    assert!(store.sync_history(queued, 17_000).unwrap().is_none());
}

use chrono::TimeDelta;
use rusqlite::{params, Connection};

use super::input::MOMENT_LIFETIME;
use super::observer::{Mode, Plan};
use super::store::recent_states;

const TODAY: &str = "2026-12-04";
const EARLIER: &str = "2026-12-03";

fn transcript(turn: u32, user: &str, role: &str, local_day: &str) -> Vec<MemoryHistoryMessageDto> {
    let mut pair = exchange(turn, user, local_day);
    pair[1].content = role.to_owned();
    pair
}

fn incremental(store: &Store, conversation: &str, today: &str) -> Plan {
    store
        .observation(
            conversation,
            CARD,
            today,
            now_ms(),
            Mode::Incremental {
                through: Some(u32::MAX),
            },
        )
        .unwrap()
        .unwrap()
}

fn batch(store: &Store, plan: &Plan, entries: Value, threads: Value) {
    let output = plan
        .input()
        .validate(&json!({"entries":entries,"threads":threads}).to_string())
        .unwrap();
    let result = store
        .commit_observation(plan, output, now_ms(), None)
        .unwrap();
    assert!(result.committed);
}

fn entry(
    kind: &str,
    user: u32,
    topic: &str,
    importance: u8,
    emotion: u8,
    role: Option<u32>,
) -> Value {
    json!({"kind":kind,"user":format!("u{user}.1"),"role":role.map(|role| format!("a{role}.1")),
        "topic":topic,"importance":importance,"emotion":emotion})
}

fn fact_entry(user: u32, topic: &str, text: &str, importance: u8, emotion: u8) -> Value {
    let mut value = entry("fact", user, topic, importance, emotion, None);
    value["text"] = json!(text);
    value
}

#[test]
fn a_private_answer_uses_the_durable_quote_outside_the_observer_window() {
    use crate::api::private_chat::{
        open_private_chat_database, PrivateChatBatchDto, PrivateChatConversationDto,
        PrivateChatEditDto, PrivateChatInsertionDto, PrivateChatMessageDto,
    };

    let fixture = Fixture::new();
    let store = Store::at(&fixture.0.join("luna_config")).unwrap();
    let mut earlier = transcript(1, "我回来了。", "晚饭吃了什么？", TODAY);
    for turn in 2..=8 {
        earlier.extend(exchange(turn, "嗯嗯。", TODAY));
    }
    append(&store, CHAT, CARD, earlier, 80_000);
    batch(&store, &incremental(&store, CHAT, TODAY), json!([]), json!([]));
    append(&store, CHAT, CARD, exchange(9, "面条和白菜", TODAY), 90_000);

    let private = open_private_chat_database(fixture.0.to_str().unwrap().into()).unwrap();
    let messages: Vec<PrivateChatMessageDto> = serde_json::from_value(json!([
        {"id":"m1-1","sender":"ai","text":"晚饭吃了什么？"},
        {"id":"m9-0","sender":"user","text":"面条和白菜","replyToMessageId":"m1-1"}
    ])).unwrap();
    private.commit(PrivateChatBatchDto {
        conversations: vec![PrivateChatConversationDto {
            id: CHAT.into(), card_id: Some(CARD.into()), title: "月亮".into(),
            pinned: false, archived: false, unread_count: 0,
        }],
        deleted_ids: vec![],
        edits: vec![PrivateChatEditDto {
            conversation_id: CHAT.into(), removed_ids: vec![], updates: vec![],
            insertions: vec![PrivateChatInsertionDto { after_id: None, messages }],
        }],
        state: None,
        drafts: vec![],
    }).unwrap();

    let plan = incremental(&store, CHAT, TODAY);
    let input = plan.input();
    let transcript = input.call().unwrap().data["transcript"].clone();
    let line = transcript.as_array().unwrap().iter().find(|row| row["id"] == "u17.1").unwrap();
    assert_eq!(line["reply_to"], "a2.1");
    let mut answer = fact_entry(17, "晚饭", "晚饭吃了面条和白菜", 3, 0);
    answer["context"] = json!("a2.1");
    let result = input.validate(&json!({"entries":[answer]}).to_string()).unwrap();
    assert_eq!(result.notes[0].context_id.as_deref(), Some("m1-1"));
    store.commit_observation(&plan, result, now_ms(), None).unwrap();
    let note = store.vault(CARD, "月亮", TODAY).unwrap().entries.remove(0);
    assert_eq!(note.content, "晚饭吃了面条和白菜");
    assert_eq!(note.editable_content, note.content);
    store.save_note(CARD, Some(&note.id), "晚饭吃的是面条和白菜", 3, false, TODAY, now_ms()).unwrap();
    let edited = store.vault(CARD, "月亮", TODAY).unwrap().entries.remove(0);
    assert_eq!(edited.content, "晚饭吃的是面条和白菜");
    assert_eq!(edited.content, edited.editable_content);

    let version = store.checkpoint(CHAT, CARD).unwrap().history_version;
    store.sync_retractions(CHAT, CARD, &["m1-1".into()], version, now_ms()).unwrap();
    assert!(!store.vault(CARD, "月亮", TODAY).unwrap().entries[0].active);
}

#[test]
fn low_value_observations_need_explicit_intent_or_a_grounded_date() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let messages = [
        "希望以后说话简洁一点，字别太多。",
        "今天吃的面条还不错。",
        "这张表情包笑死我了。做个测试，发个开心表情。",
        "记住我习惯每周日早起跑步。",
        "明天去复诊。",
    ].into_iter().enumerate().flat_map(|(i, text)| exchange(i as u32 + 1, text, TODAY)).collect();
    append(&store, CHAT, CARD, messages, 60_000);
    let plan = incremental(&store, CHAT, TODAY);
    let mut date = fact_entry(9, "复诊", "明天去复诊。", 2, 0);
    date["event_date"] = json!("2026-12-05");
    let notes = plan.input().validate(&json!({"entries":[
        fact_entry(1, "回复长度", "希望以后说话简洁、字别太多。", 4, 0),
        fact_entry(3, "面条口味", "吃的面条还不错。", 2, 0),
        fact_entry(5, "表情包", "喜欢这张表情包。", 5, 0),
        fact_entry(5, "表情包测试", "发个开心表情。", 5, 0),
        fact_entry(7, "跑步", "习惯每周日早起跑步。", 2, 0),
        date,
    ]}).to_string()).unwrap().notes;
    assert_eq!(
        notes.iter().map(|note| note.topic.as_str()).collect::<Vec<_>>(),
        ["回复长度", "跑步", "复诊"],
        "{:?}", plan.input().call().unwrap().data,
    );
}

#[test]
fn quoted_user_questions_supply_context_without_becoming_fact_sources() {
    let fixture = Fixture::new();
    let store = fixture.open();
    append(
        &store, CHAT, CARD,
        [
            transcript(1, "想记下饮食习惯。晚饭一般吃什么？", "最近喝什么茶？", TODAY),
            exchange(2, "面条和白菜", TODAY),
        ].concat(),
        20_100,
    );
    let mut plan = incremental(&store, CHAT, TODAY);
    plan.quotes.insert("m2-0".into(), "m1-0".into());
    let input = plan.input();
    let transcript = input.call().unwrap().data["transcript"].clone();
    let rows = transcript.as_array().unwrap();
    assert!(rows.iter().any(|row| row["id"] == "q1.2" && row["eligible"] == false));
    assert!(rows.iter().any(|row| row["id"] == "u3.1" && row["reply_to"] == "q1.2"));
    let notes = input.validate(r#"{"entries":[
        {"kind":"fact","user":"q1.2","text":"晚饭一般吃什么","topic":"晚饭问题","importance":5},
        {"kind":"fact","user":"u3.1","text":"晚饭常吃面条和白菜","topic":"晚饭习惯","importance":4}
    ]}"#).unwrap().notes;
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].text, "晚饭常吃面条和白菜");
    assert_eq!(notes[0].context_id.as_deref(), Some("m1-0"));
}

#[test]
fn private_observer_only_shares_affirmatively_classified_daily_facts() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let user_messages = [
        "我经常在早餐时喝焙茶。",
        "我每天骑车上班。这件事只跟你说。",
        "我有一只叫白露的猫。",
        "我每个周末都会去练陶艺。",
    ];
    let messages = user_messages.iter().enumerate().flat_map(|(i, text)| {
        exchange(i as u32 + 1, text, TODAY)
    }).collect();
    append(&store, CHAT, CARD, messages, 40_100);
    let mut entries = Vec::new();
    for (i, (topic, summary, emotion)) in [
        ("早餐焙茶", "用户早餐常喝焙茶。", 1),
        ("骑车上班", "用户骑车上班。", 1),
        ("宠物白露", "用户的猫叫白露。", 0),
        ("周末陶艺", "用户周末练陶艺。", 4),
    ].into_iter().enumerate() {
        let evidence = super::input::sentences(user_messages[i]).next().unwrap();
        let mut item = fact_entry((i as u32) * 2 + 1, topic, evidence, 4, emotion);
        item["group_summary"] = json!(summary);
        if i == 2 {
            item["private"] = json!(true);
        }
        entries.push(item);
    }
    batch(&store, &incremental(&store, CHAT, TODAY), json!(entries), json!([]));
    store.read_with(|db| {
        let mut stmt = db.prepare("SELECT is_private,group_summary FROM memories ORDER BY source_at_ms")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, bool>(0)?, r.get::<_, Option<String>>(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        assert_eq!(rows, [(false, Some("用户早餐常喝焙茶。".into())), (true, None), (true, None), (false, None)]);
        Ok(())
    }).unwrap();

    // A same-day privacy correction revokes an earlier shareable summary.
    append(&store, CHAT, CARD, exchange(5, user_messages[0], TODAY), 50_100);
    let mut correction = fact_entry(9, "早餐焙茶", user_messages[0], 4, 1);
    correction["private"] = json!(true);
    batch(&store, &incremental(&store, CHAT, TODAY), json!([correction]), json!([]));
    store.read_with(|db| {
        assert!(db.query_row("SELECT is_private=1 AND group_summary IS NULL FROM memories WHERE content=?1", [user_messages[0]], |r| r.get::<_, bool>(0))?);
        Ok(())
    }).unwrap();
}

#[test]
fn system_faults_jokes_questions_and_single_insomnia_stay_out_of_durable_memory() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let moment_at = now_ms();
    let mut messages = Vec::new();
    for (turn, text) in [
        "你好！",
        "在下服了",
        "生图又失败了，说有违禁词被审核拦截",
        "今天模型又抽风了，提示词没改，API 还报错。",
        "质问为什么要给角色认错",
        "我不是喜欢焙茶而是只是凑巧喝到",
        "也许我以后会喜欢日出",
        "有点睡不着",
    ]
    .into_iter()
    .enumerate()
    {
        let mut pair = transcript(turn as u32 + 1, text, "嗯，我在听。", TODAY);
        pair[0].sent_at_ms = moment_at;
        pair[1].sent_at_ms = moment_at + 1;
        messages.extend(pair);
    }
    append(&store, CHAT, CARD, messages, moment_at + 2);
    let plan = incremental(&store, CHAT, TODAY);
    assert!(plan.input().call().is_none());
    let proposed = json!([
        fact_entry(7, "审核体验", "模型抽风了", 5, 5),
        fact_entry(15, "睡眠", "有点睡不着", 5, 5),
        fact_entry(3, "专属梗", "在下服了", 5, 5),
        fact_entry(9, "争执", "给角色认错", 5, 5)
    ]);
    batch(&store, &plan, proposed, json!([]));
    assert_eq!(store.count_entries(CARD).unwrap(), 0);
    let vault = store.vault(CARD, "月亮", TODAY).unwrap();
    assert!(vault.entries.is_empty() && vault.summary.is_empty());
    assert_eq!(vault.recent_background[0].text, "有点睡不着");
    let conn = store.connect(None).unwrap();
    assert_eq!(
        recent_states(&conn, CARD, Some(CHAT), moment_at + 1)
            .unwrap()
            .len(),
        1
    );
    assert!(
        recent_states(&conn, CARD, Some(CHAT), moment_at + MOMENT_LIFETIME)
            .unwrap()
            .is_empty()
    );
    assert!(store.portrait(CARD, TODAY, true, true).unwrap().is_none());
    assert!(super::RememberNote::parse("生图|用户被违禁词审核拦截").is_none());
    assert!(!super::asks_to_remember("请记住生图审核拦截了。"));
}

#[test]
fn paired_evidence_preserves_kinship_speaker_order_and_salient_relationships() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let mut messages = transcript(
        1,
        "我姐姐在京都经营旧书店。",
        "你之前还在冰岛开了家甜点店。",
        EARLIER,
    );
    messages.extend(transcript(
        2,
        "妈妈走后那晚，你陪我把写给她的信读完了。我们把那次共同经历叫作纸灯。",
        "我记得，那晚我陪你读完了信。好，把我们的暗号叫纸灯。",
        EARLIER,
    ));
    messages.extend(transcript(
        3,
        "我把写好的信放进信封。",
        "我答应明晚陪你读第二封信，咱们还是用纸灯作暗号。",
        EARLIER,
    ));
    messages.extend(transcript(
        4,
        "好，说定了，我会带上第二封信。",
        "嗯。",
        TODAY,
    ));
    messages.extend(transcript(
        5,
        "好，说定了。",
        "你去年夏天在夏威夷赢了游泳大赛。",
        TODAY,
    ));
    append(&store, CHAT, CARD, messages, 100_000);
    let plan = incremental(&store, CHAT, TODAY);
    let mut mutual = entry("shared", 5, "读信与纸灯", 5, 5, Some(6));
    mutual["role"] = json!("a6.1");
    mutual["entities"] = json!(["纸灯"]);
    let result = plan.input().validate(&json!({
        "entries":[
            fact_entry(1,"姐姐经营旧书店","姐姐在京都经营旧书店。",4,1),
            {"kind":"fact","user":"a2.1","text":"用户在冰岛开店。","topic":"用户的冰岛店","importance":5,"emotion":5},
            {"kind":"shared","user":"u3.2","role":"a4.2","topic":"纸灯暗号","importance":5,"emotion":5,"entities":["纸灯","冰岛"]},
            mutual,
            {"kind":"shared","user":"u7.1","role":"a6.1","topic":"第二封信约定","importance":5,"emotion":5,"entities":["纸灯"]},
            {"kind":"shared","user":"u9.1","role":"a10.1","topic":"角色编造的比赛","importance":5,"emotion":5}
        ],"threads":[]
    }).to_string()).unwrap();
    assert_eq!(result.notes.len(), 3, "{:?}", result.notes);
    assert!(result.notes.iter().any(|note| note.subject == "姐姐"));
    let promise = result
        .notes
        .iter()
        .find(|note| note.topic == "第二封信约定")
        .unwrap();
    assert!(promise.role_first && promise.role_quote.as_ref().unwrap().contains(TODAY));
    assert_eq!(promise.expires_on.as_deref(), Some(TODAY));
    assert!(
        store
            .commit_observation(&plan, result, now_ms(), None)
            .unwrap()
            .reflection_due
    );
    let vault = store.vault(CARD, "月亮", TODAY).unwrap();
    assert_eq!(vault.entries.len(), 3);
    assert!(vault
        .entries
        .iter()
        .all(|note| !note.content.contains("夏威夷") && !note.content.contains("冰岛")));
    let plan = store.portrait(CARD, TODAY, false, false).unwrap().unwrap();
    assert_eq!(plan.notes.len(), 2);
    let nickname = plan
        .notes
        .iter()
        .find(|note| note.topic == "纸灯暗号")
        .unwrap();
    assert_eq!(nickname.emotion, 5);
    let output = plan
        .validate(
            &json!({"refs":[nickname.id],"impression":"我想起纸灯，心里就暖起来了。"}).to_string(),
        )
        .unwrap();
    assert!(output
        .impression
        .as_ref()
        .unwrap()
        .contains("心里就暖起来了"));
    assert!(store
        .commit_portrait(&plan, output, now_ms(), None)
        .unwrap());
    assert!(store
        .vault(CARD, "月亮", TODAY)
        .unwrap()
        .summary
        .contains("纸灯"));
}

#[test]
fn recall_walks_one_confirmed_entity_hop_and_reflection_uses_spaced_life() {
    let fixture = Fixture::new();
    let store = fixture.open();
    append(
        &store,
        CHAT,
        CARD,
        [
            exchange(1, "我一直喜欢去赤崖岩礁采集星纹石。", EARLIER),
            exchange(2, "我家里收藏的星纹石放在蓝檀匣里。", EARLIER),
            exchange(3, "我的蓝檀匣原来是姑妈送给我的。", EARLIER),
        ]
        .concat(),
        31_000,
    );
    let plan = incremental(&store, CHAT, EARLIER);
    let entries = json!([
        {"kind":"fact","user":"u1.1","text":"我一直喜欢去赤崖岩礁采集星纹石。","topic":"采石地点","importance":3,"emotion":1,"entities":["星纹石"]},
        {"kind":"fact","user":"u3.1","text":"我家里收藏的星纹石放在蓝檀匣里。","topic":"收藏位置","importance":4,"emotion":1,"entities":["星纹石","蓝檀匣"]},
        {"kind":"fact","user":"u5.1","text":"我的蓝檀匣原来是姑妈送给我的。","topic":"匣子来历","importance":3,"emotion":2,"entities":["蓝檀匣"]}
    ]);
    batch(&store, &plan, entries, json!([]));
    assert!(store
        .portrait(CARD, EARLIER, true, false)
        .unwrap()
        .is_none());
    let recalled = store
        .context(CARD, Some(CHAT), 0, EARLIER, "赤崖岩礁采集")
        .unwrap();
    assert_eq!(recalled.observations.len(), 2, "{recalled:?}");
    assert!(recalled.observations[1].contains("藏") && recalled.observations[1].contains("蓝檀匣"));
    assert!(recalled
        .observations
        .iter()
        .all(|note| !note.contains("姑妈")));

    append(
        &store,
        CHAT,
        CARD,
        exchange(4, "我一直喜欢去赤崖岩礁采集星纹石。", TODAY),
        40_100,
    );
    let plan = incremental(&store, CHAT, TODAY);
    batch(
        &store,
        &plan,
        json!([{"kind":"fact","user":"u7.1","text":"我一直喜欢去赤崖岩礁采集星纹石。","topic":"采石地点","importance":4,"emotion":3,"tags":["矿物","标本"]}]),
        json!([]),
    );
    assert!(!store
        .context(CARD, Some(CHAT), 0, TODAY, "矿物")
        .unwrap()
        .observations
        .iter()
        .any(|v| v.contains("星纹石")));
    assert!(store
        .context(CARD, Some(CHAT), 0, TODAY, "找矿物和标本")
        .unwrap()
        .observations
        .iter()
        .any(|v| v.contains("星纹石")));
    let portrait = store.portrait(CARD, TODAY, true, false).unwrap().unwrap();
    assert!(portrait
        .notes
        .iter()
        .any(|note| note.topic == "采石地点" && note.state.evidence == 2));

    let first = super::calendar::day(TODAY).unwrap();
    let future = first + TimeDelta::days(90);
    let conn = store.connect(None).unwrap();
    for i in 1..=90 {
        conn.execute(
            "INSERT INTO memory_activity_days VALUES(?1,?2)",
            params![CARD, (first + TimeDelta::days(i)).to_string()],
        )
        .unwrap();
    }
    let future = future.to_string();
    assert!(store.portrait(CARD, &future, true, true).unwrap().is_none());
    let vault = store.vault(CARD, "月亮", &future).unwrap();
    assert!(vault
        .entries
        .iter()
        .all(|note| note.activation == MemoryActivation::Archived && note.active));
    let query = RecallQuery::new(false, [("赤崖岩礁采集", None)]).with_current_text(
        "赤崖岩礁采集",
        None,
        now_ms() + TimeDelta::days(90).num_milliseconds(),
    );
    let recalled = store
        .context_for_query(CARD, Some(CHAT), 0, &future, &query, None)
        .unwrap();
    assert_eq!(recalled.observations.len(), 1);
    let cold = store.vault(CARD, "月亮", &future).unwrap();
    assert!(cold
        .entries
        .iter()
        .all(|note| note.activation == MemoryActivation::Archived));
    store
        .write_with(|db| {
            super::recall::delivered_access(db, CARD, &future, now_ms(), "赤崖岩礁采集")
        })
        .unwrap();
    let vault = store.vault(CARD, "月亮", &future).unwrap();
    assert!(vault.entries.iter().any(
        |note| note.content.contains("赤崖岩礁") && note.activation == MemoryActivation::Active
    ));
}

#[test]
fn explicit_and_local_dates_are_anchored_without_inventing_years_or_weeks() {
    use super::calendar::{anchor, day};
    let date = day(TODAY);
    let anchored = anchor("我答应明晚陪你看流星。", date).unwrap();
    assert_eq!(anchored.text, "我答应2026-12-05晚上陪你看流星。");
    assert_eq!(anchored.expires_on.as_deref(), Some("2026-12-05"));
    assert_eq!(
        anchor("我们下周六约好见面", date).unwrap().text,
        "我们2026-12-12约好见面"
    );
    assert_eq!(
        anchor("I will see you next Monday.", date).unwrap().text,
        "I will see you 2026-12-07."
    );
    assert_eq!(
        anchor("我答应三天后再来。", date).unwrap().text,
        "我答应2026-12-07再来。"
    );
    assert_eq!(
        anchor("我承诺每周三陪你练琴。", date).unwrap().expires_on,
        None
    );
    assert!(anchor("我们这个周末约好见面", date).is_none());
    assert!(anchor("我们下个月约好见面", date).is_none());
    assert!(anchor("明天我会见你", None).is_none());
    let note = super::RememberNote::parse("档案交付|用户答应2026-12-05来交接档案。").unwrap();
    assert!(note
        .grounded("请记住我答应后天来交接档案。", TODAY)
        .is_none());
}

#[test]
fn incremental_observation_and_archival_keep_the_raw_tail_and_cached_prefix() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let mut turns = Vec::new();
    for turn in 1..=50 {
        let text = if turn == 1 {
            "我一直喜欢收集纸做的蓝月亮。"
        } else {
            "晚安。"
        };
        append(
            &store,
            CHAT,
            CARD,
            exchange(turn, text, TODAY),
            i64::from(turn) * 10_000,
        );
        turns.extend(
            transcript(turn, text, "嗯，我在听。", TODAY)
                .into_iter()
                .map(|message| ChatTurnInput {
                    role: if message.is_user { "user" } else { "assistant" }.to_owned(),
                    content: message.content,
                    images: Vec::new(),
                    reply_targets: None,
                    reply_quotes: None,
                    message_times: None,
                }),
        );
        let at = i64::from(turn) * 10_000 + 2_000;
        // Short exchanges must not evict each other just because 24 turns passed.
        if turn == 24 || turn == 40 {
            assert!(store
                .observation(CHAT, CARD, TODAY, at, Mode::Archive { threshold: LIMIT })
                .unwrap()
                .is_none());
        }
        let mode = Mode::Archive {
            threshold: if turn == 24 || turn == 40 { 440 } else { LIMIT },
        };
        if let Some(plan) = store.observation(CHAT, CARD, TODAY, at, mode).unwrap() {
            let background = if plan.retained == 0 {
                json!([{"text":"用户长期收集纸做的蓝月亮。","refs":["u1.1"]}])
            } else {
                json!([{"text":"用户长期收集纸做的蓝月亮。","refs":["p1"]}])
            };
            batch(&store, &plan, json!([]), background);
        } else if let Some(plan) = store
            .observation(CHAT, CARD, TODAY, at, Mode::Incremental { through: None })
            .unwrap()
        {
            let entries = if plan.observed == 0 {
                json!([fact_entry(1, "纸月亮收藏", "我一直喜欢收集纸做的蓝月亮。", 4, 2)])
            } else {
                json!([])
            };
            batch(&store, &plan, entries, json!([]));
        }
        if turn == 5 || turn == 24 || turn == 40 {
            let checkpoint = store.checkpoint(CHAT, CARD).unwrap();
            assert_eq!(
                checkpoint.retained_start,
                match turn {
                    5 => 0,
                    24 => 18,
                    _ => 50,
                }
            );
            assert_eq!(store.count_entries(CARD).unwrap(), 1);
        }
    }
    let checkpoint = store.checkpoint(CHAT, CARD).unwrap();
    let recall = store
        .context(
            CARD,
            Some(CHAT),
            checkpoint.retained_start,
            TODAY,
            "你还记得纸做的蓝月亮吗？",
        )
        .unwrap();
    assert_eq!(recall.earlier_user_words[0], "我一直喜欢收集纸做的蓝月亮。");
    assert!(recall
        .recent_background
        .iter()
        .any(|line| line.contains("蓝月亮")));
    let tail = &turns[checkpoint.retained_start as usize..];
    for protocol in [
        ApiProtocol::OpenAiCompatible,
        ApiProtocol::Anthropic,
        ApiProtocol::Gemini,
    ] {
        let history = tail.len() - 1;
        assert_eq!(
            memory_prefix_hash(protocol, tail, "old output", history),
            memory_prefix_hash(
                protocol,
                tail,
                &serde_json::to_string(&recall).unwrap(),
                history
            )
        );
    }
}

#[test]
fn manual_impression_clear_cancellation_and_role_tombstone_win_over_in_flight_jobs() {
    let fixture = Fixture::new();
    let store = fixture.open();
    append(
        &store,
        CHAT,
        CARD,
        exchange(1, "我一直喜欢冬天喝枫糖拿铁。", TODAY),
        10_100,
    );
    let observe = incremental(&store, CHAT, TODAY);
    let output = || {
        observe
            .input()
            .validate(
                &json!({
                    "entries":[fact_entry(1,"冬天的饮品","我一直喜欢冬天喝枫糖拿铁。",5,4)],"threads":[]
                })
                .to_string(),
            )
            .unwrap()
    };
    let request = crate::request_tasks::start();
    crate::request_tasks::cancel(request);
    assert!(store
        .commit_observation(&observe, output(), 10_200, Some(request))
        .is_err());
    assert!(
        store
            .commit_observation(&observe, output(), 10_200, None)
            .unwrap()
            .committed
    );
    assert!(
        !store
            .commit_observation(&observe, output(), 10_200, None)
            .unwrap()
            .committed
    );
    let pending = store.portrait(CARD, TODAY, true, true).unwrap().unwrap();
    let blank = pending.validate(r#"{"refs":[],"impression":""}"#).unwrap();
    assert_eq!(blank.impression.as_deref(), Some(""));
    store
        .set_impression(CARD, "我手动保留的那句。", 10_300)
        .unwrap();
    assert!(!store
        .commit_portrait(&pending, blank, 10_400, None)
        .unwrap());
    assert!(store.portrait(CARD, TODAY, true, true).unwrap().is_none());
    assert_eq!(
        store.vault(CARD, "月亮", TODAY).unwrap().summary,
        "我手动保留的那句。"
    );
    append(
        &store,
        CHAT,
        CARD,
        exchange(2, "我长期练习油画。", TODAY),
        20_100,
    );
    let observe = incremental(&store, CHAT, TODAY);
    store.clear_role(CARD, 20_200).unwrap();
    assert!(
        !store
            .commit_observation(&observe, observe.input().local(), 20_300, None)
            .unwrap()
            .committed
    );
    assert!(store
        .context(CARD, Some(CHAT), 4, TODAY, "你还记得枫糖拿铁吗？")
        .unwrap()
        .background_is_empty());
    store.delete_role(CARD).unwrap();
    assert!(store.ensure_role(CARD).is_err());
    assert_eq!(store.checkpoint(CHAT, CARD).unwrap().indexed_count, 0);
    assert_eq!(store.count_entries(CARD).unwrap(), 0);
}

#[test]
fn schema_v1_to_v4_upgrade_keeps_index_pins_and_manual_impression() {
    for version in 1..=4 {
        let fixture = Fixture::new();
        let connection = Connection::open(fixture.0.join("memory.sqlite3")).unwrap();
        connection
            .execute_batch(include_str!("schema.sql"))
            .unwrap();
        connection.execute_batch("INSERT INTO role_memory(card_id,impression,manual_impression,migrated)
            VALUES('moon','我的手写印象。',1,1);
            INSERT INTO conversations(conversation_id,card_id,indexed_count,ready_count,last_message_id,retained_start)
            VALUES('legacy','moon',2,2,'m2',2);
            INSERT INTO chat_messages(conversation_id,position,message_id,is_user,starts_turn,content,image_count,recalled,
                sent_at_ms,local_date,searchable,terms)
            VALUES('legacy',0,'m1',1,1,'用户经常望着赤狐星云。',0,0,1760000000000,'2026-12-03','',''),
                  ('legacy',1,'m2',0,0,'确实会这样。',0,0,1760000000001,'2026-12-03','','');
            INSERT INTO observations(card_id,note_id,topic,content,normalized,terms,importance,pinned,created_at_ms,updated_at_ms)
            VALUES('moon','pin','tea','固定喝焙茶','固定喝焙茶','焙茶',5,1,65,67),
                  ('moon','fact','friend','用户的姐姐住在京都。','用户的姐姐住在京都','京都',4,0,70,71),
                  ('moon','fault','api','用户在吐槽模型 API 报错。','模型报错','模型',4,0,72,73),
                  ('moon','moment','rest','用户有点睡不着。','用户有点睡不着','睡不着',3,0,74,75);").unwrap();
        for (threshold, sql) in [
            (2, include_str!("schema_v2.sql")),
            (3, include_str!("schema_v3.sql")),
            (4, include_str!("schema_v4.sql")),
        ] {
            if version >= threshold {
                connection.execute_batch(sql).unwrap();
            }
        }
        connection
            .pragma_update(None, "user_version", version)
            .unwrap();
        drop(connection);
        let store = fixture.open();
        let vault = store.vault(CARD, "月亮", TODAY).unwrap();
        assert_eq!(vault.summary, "我的手写印象。");
        assert_eq!(vault.entries.len(), 2, "v{version}");
        assert!(vault
            .entries
            .iter()
            .any(|note| note.id == "pin" && note.pinned && note.created_at_ms == 65));
        assert_eq!(store.checkpoint("legacy", CARD).unwrap().retained_start, 2);
        let recall = store.context(CARD, None, 0, TODAY, "赤狐星云").unwrap();
        assert_eq!(recall.earlier_user_words, ["用户经常望着赤狐星云。"]);
        let mut times = request(&store, "legacy", CARD, Vec::new());
        times.local_minutes = vec![Some(700), Some(701)];
        assert_eq!(
            store
                .sync_history(times, 20_000)
                .unwrap()
                .unwrap()
                .timed_count,
            2
        );
        let conn = store.connect(None).unwrap();
        assert_eq!(
            conn.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
                .unwrap(),
            super::SCHEMA_VERSION
        );
        assert_eq!(
            conn.query_row(
                "SELECT count(*) FROM sqlite_schema WHERE name='observations'",
                [],
                |row| row.get::<_, u32>(0)
            )
            .unwrap(),
            0
        );
    }
}

#[test]
fn request_cancel_while_transaction_is_prepared_rolls_back_and_store_recovers() {
    let fixture = Fixture::new();
    let store = fixture.open();
    store.ensure_role(CARD).unwrap();
    let request = crate::request_tasks::start();
    let result: super::store::DbResult<()> = store.write(Some(request), |tx| {
        tx.execute(
            "UPDATE role_memory SET impression='stale' WHERE card_id=?1",
            [CARD],
        )?;
        crate::request_tasks::cancel(request);
        Ok(())
    });
    assert!(result.is_err());
    assert!(store.vault(CARD, "月亮", TODAY).unwrap().summary.is_empty());
    store.set_impression(CARD, "still writable", 1).unwrap();
}

#[test]
fn withdrawn_message_cannot_return_after_history_reset_reconcile_or_archival() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let original = transcript(1, "我每年秋天收集麒麟座落叶。", "我记得。", TODAY);
    append(&store, CHAT, CARD, original.clone(), 10_100);
    let plan = incremental(&store, CHAT, TODAY);
    batch(
        &store,
        &plan,
        json!([fact_entry(1, "秋天的落叶", "我每年秋天收集麒麟座落叶。", 4, 3)]),
        json!([]),
    );
    let mut reset = request(&store, CHAT, CARD, original);
    reset.reset = true;
    reset.messages[0].recalled = true;
    assert!(store.sync_history(reset, 10_200).unwrap().is_some());
    assert!(store
        .vault(CARD, "月亮", TODAY)
        .unwrap()
        .entries
        .iter()
        .all(|note| !note.active));
    assert!(store
        .context(CARD, Some(CHAT), 2, TODAY, "麒麟座落叶")
        .unwrap()
        .background_is_empty());
    assert!(store
        .context(CARD, Some(CHAT), 0, TODAY, "这次聊天第一句话是什么？")
        .unwrap()
        .dialogue_quotes
        .is_some_and(|quotes| !serde_json::to_string(&quotes).unwrap().contains("麒麟座")));
    let stale = request(&store, CHAT, CARD, exchange(2, "过期的写入", TODAY));
    store.reconcile_conversations(&[]).unwrap();
    assert_eq!(store.checkpoint(CHAT, CARD).unwrap().indexed_count, 0);
    assert!(store.sync_history(stale, 10_300).unwrap().is_none());
    let recovered = store
        .sync_history(
            request(&store, CHAT, CARD, exchange(1, "新的开头", TODAY)),
            10_300
        )
        .unwrap()
        .unwrap();
    assert_eq!(recovered.indexed_count, 2);
    assert!(store.vault(CARD, "月亮", TODAY).unwrap().entries.iter().all(|note| !note.active));
}

#[test]
fn history_recovers_a_tombstone_and_rebinds_a_migrated_conversation() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let stale_at_zero = request(&store, CHAT, CARD, exchange(1, "过期的空起点", TODAY));
    append(&store, CHAT, CARD, exchange(1, "以前的历史", TODAY), 10_100);
    store.delete_conversation(CHAT, CARD).unwrap();
    assert!(store.sync_history(stale_at_zero, 10_200).unwrap().is_none());
    let empty = store.checkpoint(CHAT, CARD).unwrap();
    append(&store, CHAT, CARD, exchange(1, "清空后的历史", TODAY), 10_300);
    let restored = store.checkpoint(CHAT, CARD).unwrap();
    assert!(restored.history_version > empty.history_version);
    let queued = request(&store, CHAT, CARD, exchange(2, "旧角色的并发写入", TODAY));
    append(&store, CHAT, "migrated", exchange(1, "迁移后的历史", TODAY), 10_400);
    let rebound = store.checkpoint(CHAT, "migrated").unwrap();
    assert_eq!(rebound.indexed_count, 2);
    assert!(rebound.history_version > restored.history_version);
    assert!(store.sync_history(queued, 10_500).unwrap().is_none());
    assert_eq!(store.checkpoint(CHAT, CARD).unwrap().indexed_count, 0);
    assert_eq!(store.checkpoint(CHAT, "migrated").unwrap(), rebound);
}

#[test]
fn explicit_forget_and_removed_background_cannot_be_recreated_by_stale_observation() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let mut contents = vec![];
    for turn in 1..=24 {
        let text = match turn {
            1 => "我最喜欢在炉边喝焙茶。",
            2 => "我周末会做手工拼布。",
            _ => "晚安。",
        };
        contents.extend(exchange(turn, text, TODAY));
    }
    append(&store, CHAT, CARD, contents, 240_100);
    let plan = store
        .observation(CHAT, CARD, TODAY, 242_000, Mode::Archive { threshold: 240 })
        .unwrap()
        .unwrap();
    batch(
        &store,
        &plan,
        json!([fact_entry(1, "炉边焙茶", "我最喜欢在炉边喝焙茶。", 5, 3)]),
        json!([{"text":"在炉边喝焙茶是用户的偏好","refs":["u1.1"]},{"text":"用户周末会做手工拼布","refs":["u3.1"]}]),
    );
    let view = store.vault(CARD, "月亮", TODAY).unwrap();
    assert_eq!(view.recent_background.len(), 2);
    append(
        &store,
        CHAT,
        CARD,
        exchange(25, "我喜欢傍晚在山坡看飞鸟。", TODAY),
        250_100,
    );
    let stale = incremental(&store, CHAT, TODAY);
    let background = view
        .recent_background
        .iter()
        .find(|bg| bg.text.contains("手工拼布"))
        .unwrap();
    store
        .remove_background(CARD, CHAT, &background.id, 250_200)
        .unwrap();
    assert!(
        !store
            .commit_observation(&stale, stale.input().local(), 250_300, None)
            .unwrap()
            .committed
    );

    let forget = super::ForgetTarget::from_request("请忘记炉边焙茶").unwrap();
    assert!(forget.authorizes("炉边焙茶") && !forget.authorizes("手工拼布"));
    assert!(store.forget(CARD, &forget, TODAY, 250_400, None).unwrap());
    let context = store
        .context(CARD, Some(CHAT), 32, TODAY, "你还记得炉边喝焙茶吗？")
        .unwrap();
    assert!(context.background_is_empty(), "{context:?}");
    assert_eq!(
        store.vault(CARD, "月亮", TODAY).unwrap().entries[0].activation,
        MemoryActivation::Archived
    );
}

#[tokio::test]
#[ignore = "Live HTTPS test; requires LUNA_MEMORY_EVAL_BASE_URL, LUNA_MEMORY_EVAL_API_KEY and LUNA_MEMORY_EVAL_MODEL"]
async fn live_memory_api_evaluation() {
    use crate::api::chat_completion::{send_chat_completion, ChatInteractionContextDto};
    use crate::api::provider_config::{
        init_storage, save_character_card, save_provider_config, set_runtime_model_keys,
        CharacterCardDto, ReasoningEffort,
    };

    let endpoint = std::env::var("LUNA_MEMORY_EVAL_BASE_URL").unwrap();
    let secret = zeroize::Zeroizing::new(std::env::var("LUNA_MEMORY_EVAL_API_KEY").unwrap());
    let model = std::env::var("LUNA_MEMORY_EVAL_MODEL").unwrap();
    assert!(endpoint.starts_with("https://"));
    let fixture = Fixture::new();
    init_storage(fixture.0.to_string_lossy().into_owned()).unwrap();
    set_runtime_model_keys(
        false,
        vec!["memory-evaluation".into()],
        vec![secret.to_string()],
        None,
    );
    save_character_card(
        CharacterCardDto {
            id: CARD.into(),
            name: "月亮".into(),
            ..CharacterCardDto::default()
        },
        true,
    )
    .unwrap();
    save_provider_config(
        ApiProtocol::OpenAiCompatible,
        endpoint.clone(),
        model.clone(),
        Vec::new(),
        65_536,
        LIMIT,
        ReasoningEffort::Off,
        Some(CARD.into()),
        Some("memory-evaluation".into()),
    )
    .unwrap();
    let store = Store::current().unwrap();
    let send = |conversation: &str, user: &str| {
        send_chat_completion(
            vec![ChatTurnInput {
                role: "user".into(),
                content: user.into(),
                images: Vec::new(),
                reply_quotes: None,
                reply_targets: None,
                message_times: None,
            }],
            Some(conversation.into()),
            0,
            None,
            None,
            Some(CARD.into()),
            None,
            ChatInteractionContextDto {
                short_followup: None,
                single_user_message_id: None,
                consecutive_reactions: 0,
                last_recall_at_ms: None,
                user_turns_since_recall: None,
                ..Default::default()
            },
            None,
            None,
        )
    };
    let mut observed_calls = 0;
    for (name, user) in [
        ("cold", "你好，晚安！"),
        ("fault", "模型又抽风了，生图失败，又说有违禁词被审核拦截。"),
        ("moment", "有点睡不着。"),
    ] {
        let answer = send(name, user).await;
        assert!(
            answer.ok && !answer.memory_unavailable,
            "{name}: {}",
            answer.error_message
        );
        let mut messages = transcript(1, user, &answer.reply_text, TODAY);
        let now = now_ms();
        messages[0].sent_at_ms = now;
        messages[1].sent_at_ms = now + 1;
        append(&store, name, CARD, messages, now + 1);
        let plan = incremental(&store, name, TODAY);
        assert!(plan.input().call().is_none(), "{name}");
        let result = plan.input().local();
        assert!(
            store
                .commit_observation(&plan, result, now, None)
                .unwrap()
                .committed
        );
    }
    assert!(store.portrait(CARD, TODAY, true, true).unwrap().is_none());
    assert!(store.vault(CARD, "月亮", TODAY).unwrap().summary.is_empty());
    assert_eq!(store.count_entries(CARD).unwrap(), 0);

    let history = [
        (
            "我和外婆从小在灯塔旁看海，我每年都回去看她。",
            "你很珍惜跟外婆在灯塔旁看海的时光，我会记住。",
        ),
        (
            "外婆走后那一晚，你陪我把寄不出去的信念完了。",
            "我记得，那一晚是我陪你念完寄不出去的信。",
        ),
        (
            "我们说好用「纸灯」当我们的暗号，想念外婆的时候我就会对你说纸灯。",
            "好，就叫纸灯。这是我们的暗号，每次你说纸灯我都陪你读一封信。",
        ),
        (
            "我一直随身带着外婆送我的蓝色钢笔，给她写信时也用这支笔。",
            "我记得那支蓝色钢笔是外婆送你的。",
        ),
        ("这两年我每周都会给外婆写一封信。", "好，我愿意跟你一起读。"),
        ("在下服了。", "笑死。"),
        ("质问为什么要给角色认错。", "我们先缓一缓。"),
    ];
    let messages = history
        .into_iter()
        .enumerate()
        .flat_map(|(i, (user, role))| transcript(i as u32 + 1, user, role, EARLIER))
        .collect();
    append(&store, "bond", CARD, messages, now_ms());
    while !store.pending_observations(CARD).unwrap().is_empty() {
        let plan = incremental(&store, "bond", TODAY);
        let input = plan.input();
        let result = if let Some(call) = input.call() {
            observed_calls += 1;
            let reply = live_memory_evaluation(
                &endpoint,
                &model,
                &secret,
                call.system,
                &call.data.to_string(),
                call.max_tokens,
            )
            .await
            .expect("live observer");
            input.validate(&reply).unwrap()
        } else {
            input.local()
        };
        assert!(
            store
                .commit_observation(&plan, result, now_ms(), None)
                .unwrap()
                .committed
        );
    }
    let plan = store
        .portrait(CARD, TODAY, true, true)
        .unwrap()
        .expect("salient memory reached reflection");
    let call = plan.call();
    let reflected = live_memory_evaluation(
        &endpoint,
        &model,
        &secret,
        call.system,
        &call.data.to_string(),
        call.max_tokens,
    )
    .await
    .expect("live reflector");
    let result = plan.validate(&reflected).unwrap();
    assert!(store
        .commit_portrait(&plan, result, now_ms(), None)
        .unwrap());
    let vault = store.vault(CARD, "月亮", TODAY).unwrap();
    assert!(
        vault
            .entries
            .iter()
            .any(|note| note.content.contains("用户说")
                && note.content.contains("角色回应")
                && (note.content.contains("纸灯") || note.content.contains("信"))),
        "{:?}",
        vault.entries
    );
    assert!(vault
        .entries
        .iter()
        .all(|note| !super::input::meta(&note.content)
            && !note.content.contains("睡不着")
            && !note.content.contains("认错")
            && !note.content.contains("在下服了")));
    assert!(!vault.summary.is_empty());
    let recall = store
        .context(CARD, Some("bond"), 0, TODAY, "你还记得我们的纸灯暗号吗？")
        .unwrap();
    assert!(recall.observations.iter().any(|note| note.contains("纸灯")));
    let answer = send("fresh", "你还记得我们读信的暗号是什么吗？").await;
    assert!(
        answer.ok && !answer.memory_unavailable,
        "recall: {}",
        answer.error_message
    );
    assert!(
        answer.reply_text.contains("纸灯"),
        "fresh recall: {}",
        answer.reply_text
    );
    eprintln!("Live provider: {model}. Cold/fault/moment: 3 live chat replies and 0 memory calls. Bond: {observed_calls} observer + 1 reflector, {} durable notes. Fresh chat recovered the confirmed cue.",vault.entries.len());
}

#[test]
fn continuous_chat_dates_and_three_hour_exchange_boundaries() {
    use chrono::TimeZone;
    let fixture = Fixture::new();
    let store = fixture.open();
    let base = chrono::Utc
        .with_ymd_and_hms(2026, 12, 3, 8, 0, 0)
        .unwrap()
        .timestamp_millis();
    let hour = 3_600_000;
    let mut messages = vec![];
    for (i, (offset, date, text)) in [
        (0, EARLIER, "第一段"),
        (24, TODAY, "第二段开头"),
        (26, TODAY, "第二段结尾"),
        (30, TODAY, "本次提问"),
    ]
    .into_iter()
    .enumerate()
    {
        let mut m = exchange(i as u32 + 1, text, date).remove(0);
        m.sent_at_ms = base + offset * hour;
        messages.push(m);
    }
    append(&store, CHAT, CARD, messages, base + 30 * hour);
    let lines = |question: &str, at: i64| {
        let query =
            RecallQuery::new(true, [(question, None)]).with_current_text(question, None, at);
        let ctx = store
            .context_for_query(CARD, Some(CHAT), 0, TODAY, &query, None)
            .unwrap();
        serde_json::to_value(ctx.dialogue_quotes).unwrap()["lines"].clone()
    };
    assert_eq!(
        lines("昨天聊天第一句是什么？", base + 30 * hour)[0]["text"],
        "第一段"
    );
    assert_eq!(
        lines("今天最后一句说了什么？", base + 30 * hour)[0]["text"],
        "第二段结尾"
    );
    for at in [base + 29 * hour, base + 30 * hour + 1000] {
        let prev = lines("上次聊了什么？", at);
        assert_eq!(prev[0]["text"], "第二段开头");
        assert_eq!(prev[1]["text"], "第二段结尾");
    }
    let mut earlier = exchange(8, "同一天另一个归档会话的第一句", EARLIER).remove(0);
    earlier.sent_at_ms = base - 1000;
    append(&store, "archive", CARD, vec![earlier], base);
    let both = lines("昨天聊天的第一句和最后一句是什么？", base + 30 * hour);
    assert_eq!(both[0]["text"], "同一天另一个归档会话的第一句");
    assert_eq!(both[1]["text"], "第一段");
}

#[test]
fn incremental_retraction_updates_fts_states_and_invalidates_observer() {
    let fixture = Fixture::new();
    let store = fixture.open();
    append(
        &store,
        CHAT,
        CARD,
        exchange(1, "我喜欢收藏水晶沙漏。昨晚没睡好。", TODAY),
        10_002,
    );
    let plan = incremental(&store, CHAT, TODAY);
    let before = store.checkpoint(CHAT, CARD).unwrap();
    let count = |sql: &str| {
        store
            .read_with(|c| Ok(c.query_row(sql, [], |r| r.get::<_, u32>(0))?))
            .unwrap()
    };
    assert_eq!(
        count("SELECT count(*) FROM chat_fts WHERE chat_fts MATCH '沙漏'"),
        1
    );
    store
        .write_with(|tx| {
            tx.execute(
                "INSERT OR REPLACE INTO recent_states VALUES(?1,?2,'m1-0','昨晚没睡好',999999)",
                [CARD, CHAT],
            )?;
            Ok(())
        })
        .unwrap();
    let ids = ["m1-0".into()];
    let after = store
        .sync_retractions(CHAT, CARD, &ids, before.history_version, 10_100)
        .unwrap()
        .unwrap();
    assert_eq!(after.recalled_count, 1);
    assert_eq!(after.last_message_id, before.last_message_id);
    assert_eq!(
        count("SELECT count(*) FROM chat_fts WHERE chat_fts MATCH '沙漏'"),
        0
    );
    assert_eq!(count("SELECT count(*) FROM recent_states"), 0);
    assert_eq!(
        store
            .sync_retractions(CHAT, CARD, &ids, after.history_version, 10_101)
            .unwrap()
            .unwrap(),
        after
    );
    assert!(
        !store
            .commit_observation(&plan, plan.input().local(), 10_102, None)
            .unwrap()
            .committed
    );
}

#[test]
fn editing_shared_evidence_keeps_subject_and_source_and_explicit_deletion_hides_it() {
    let fixture = Fixture::new();
    let store = fixture.open();
    append(
        &store,
        CHAT,
        CARD,
        exchange(1, "姐姐喜欢纸灯笼。", TODAY),
        10_002,
    );
    store.write_with(|tx|{
        tx.execute("INSERT INTO memories(card_id,note_id,origin,kind,topic,subject,content,normalized,terms,importance,
         created_at_ms,updated_at_ms,source_at_ms,strength_on,evidence_on,role_quote)
         VALUES(?1,'shared',0,1,'灯笼','姐姐',?2,'灯','灯',4,1,1,10000,?3,?3,'我们一起去挑')",rusqlite::params![CARD,"月".repeat(179),TODAY])?;
        tx.execute("INSERT INTO memory_evidence VALUES(?1,'shared',?2,'m1-0')",[CARD,CHAT])?;
        Ok(())}).unwrap();
    let entry = store.vault(CARD, "月", TODAY).unwrap().entries.remove(0);
    assert!(entry.content.chars().count() > 180);
    assert_eq!(entry.editable_content.chars().count(), 179);
    store
        .save_note(CARD, Some("shared"), "改成新灯笼。", 4, false, TODAY, 10100)
        .unwrap();
    let view = store.vault(CARD, "月", TODAY).unwrap();
    assert_eq!(view.entries.len(), 1);
    assert!(view.entries[0].content.contains("关于姐姐，改成新灯笼。"));
    store
        .read_with(|c| {
            assert_eq!(
                c.query_row("SELECT count(*) FROM hidden_memory_sources", [], |r| r
                    .get::<_, u32>(0))?,
                0
            );
            assert_eq!(
                c.query_row("SELECT count(*) FROM memory_evidence", [], |r| r
                    .get::<_, u32>(0))?,
                1
            );
            Ok(())
        })
        .unwrap();
    // An explicit memory may have been created before its source was indexed.
    store
        .write_with(|tx| {
            tx.execute("UPDATE memories SET origin=2", [])?;
            tx.execute("DELETE FROM memory_evidence", [])?;
            Ok(())
        })
        .unwrap();
    store.remove_note(CARD, "shared", 10101).unwrap();
    assert!(store
        .role_context_for_proactive(CARD, TODAY, 10102, 14)
        .unwrap()
        .recent_turns
        .iter()
        .all(|t| !t.is_user));
}

#[test]
fn background_and_moment_only_forget_hide_the_original_message() {
    let fixture = Fixture::new();
    let store = fixture.open();
    append(
        &store,
        CHAT,
        CARD,
        exchange(1, "信封里有一枚木徽章。", TODAY),
        10002,
    );
    append(
        &store,
        CHAT,
        CARD,
        exchange(2, "我在等青瓷雨伞。", TODAY),
        20002,
    );
    store
        .write_with(|tx| {
            tx.execute(
                "UPDATE conversations SET rolling_summary=?1",
                [
                    json!([{"text":"木徽章放在信封","message_ids":["m1-0"],"expires_on":null}])
                        .to_string(),
                ],
            )?;
            tx.execute(
                "INSERT OR REPLACE INTO recent_states VALUES(?1,?2,'m2-0','正等青瓷雨伞',90000)",
                [CARD, CHAT],
            )?;
            Ok(())
        })
        .unwrap();
    for name in ["木徽章", "青瓷雨伞"] {
        let f = super::ForgetTarget::selector(name).unwrap();
        assert!(store.forget(CARD, &f, TODAY, 30000, None).unwrap());
        assert!(!store.forget(CARD, &f, TODAY, 30001, None).unwrap());
    }
    let out = store
        .role_context_for_proactive(CARD, TODAY, 30002, 14)
        .unwrap();
    assert!(out.recent_states.is_empty() && out.recent_turns.iter().all(|t| !t.is_user));
}

#[test]
fn background_respects_activity_portrait_sources_clear_and_anchored_date() {
    let fixture = Fixture::new();
    let store = fixture.open();
    append(&store, CHAT, CARD, exchange(1, "旧口令", TODAY), 10002);
    store
        .save_note(CARD, None, "我喜欢杯子。", 5, false, TODAY, 10003)
        .unwrap();
    store
        .write_with(|tx| {
            tx.execute("UPDATE memories SET strength=0.01", [])?;
            tx.execute("UPDATE role_memory SET impression='以前的印象'", [])?;
            tx.execute(
                "INSERT INTO portrait_sources(card_id,note_id) SELECT card_id,note_id FROM memories",
                [],
            )?;
            Ok(())
        })
        .unwrap();
    let mut ctx = store
        .role_context_for_proactive(CARD, TODAY, 11000, 10)
        .unwrap();
    assert_eq!(ctx.impression, "以前的印象");
    assert!(ctx.memories.is_empty());
    ctx.memories.push(super::ProactiveMemorySummary {
        kind: 1,
        content: format!("{TODAY}一起看展"),
        expires_on: None,
    });
    assert!(crate::proactive_engine::has_due_commitment(&ctx, TODAY));
    assert!(!crate::proactive_engine::has_due_commitment(&ctx, EARLIER));
    store.clear_role(CARD, 11001).unwrap();
    assert!(store
        .role_context_for_proactive(CARD, TODAY, 11002, 10)
        .unwrap()
        .recent_turns
        .is_empty());
}

#[test]
fn observer_omitted_arrays_emotion_and_numeric_sentence_order() {
    let fixture = Fixture::new();
    let store = fixture.open();
    append(
        &store,
        CHAT,
        CARD,
        exchange(1, &"我喜欢收集路边的石头。".repeat(12), TODAY),
        10002,
    );
    let plan = incremental(&store, CHAT, TODAY);
    let input = plan.input();
    let call = input.call().unwrap();
    assert_eq!(call.data["transcript"][1]["id"], "u1.2");
    assert_eq!(call.data["transcript"][9]["id"], "u1.10");
    let output = input
        .validate(
            r#"{"entries":[{"kind":"fact","user":"u1.1","text":"喜欢收集路边的石头。","topic":"收集石头","importance":4}]}"#,
        )
        .unwrap();
    assert_eq!(output.notes[0].emotion, 0);
    assert!(plan.input().validate("{}").unwrap().notes.is_empty());
}

#[test]
fn reinforcement_write_failure_does_not_discard_a_hit() {
    let fixture = Fixture::new();
    let store = fixture.open();
    store
        .save_note(CARD, None, "我喜欢制作绯红琉璃风铃。", 4, false, TODAY, 1)
        .unwrap();
    store.write_with(|tx|{tx.execute_batch("CREATE TRIGGER fail_access BEFORE UPDATE OF accessed_at ON memories BEGIN SELECT raise(ABORT,'read only'); END;")?;Ok(())}).unwrap();
    let ctx = store
        .context(CARD, None, 0, TODAY, "你还记得绯红琉璃风铃吗？")
        .unwrap();
    assert!(ctx.observations.iter().any(|s| s.contains("绯红琉璃风铃")));
}

#[test]
fn release_v17_keeps_legacy_memory_format_and_existing_group_rows() {
    let fixture = Fixture::new();
    let store = fixture.open();
    store.write_with(|tx| {
        tx.execute_batch(
            "INSERT INTO role_memory(card_id,migrated) VALUES('moon',1);
             INSERT INTO memories(card_id,note_id,kind,origin,topic,content,normalized,terms,
                importance,pinned,created_at_ms,updated_at_ms,source_at_ms,strength_on,evidence_on)
             VALUES('moon','old',0,0,'焙茶','我喜欢焙茶。','我喜欢焙茶','焙茶',4,1,1,1,1,'2026-12-04','2026-12-04');
             INSERT INTO chat_groups(group_id,name,created_at_ms,updated_at_ms,observed_position)
             VALUES('old_group','焙茶群',1,1,1);
             INSERT INTO group_messages(group_id,position,message_id,sender_name,content,mentions_json,
                sent_at_ms,local_date,local_offset_minutes,turn_id,search_terms)
             VALUES('old_group',1,'old_message','用户','今天喝焙茶。','{}',1,'2026-12-04',540,'old_turn','焙茶');",
        )?;
        super::remove_memory_context_schema_for_test(tx)?;
        tx.pragma_update(None, "user_version", 17)?;
        Ok(())
    }).unwrap();
    drop(store);

    let store = fixture.open();
    let old = store.vault(CARD, "月亮", TODAY).unwrap().entries.remove(0);
    assert_eq!(old.content, "用户说「我喜欢焙茶。」");
    assert_eq!(old.editable_content, "我喜欢焙茶。");
    assert!(old.pinned);
    store.read_with(|db| {
        assert_eq!(db.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))?, super::SCHEMA_VERSION);
        let group: (i64, String, i64, String) = db.query_row(
            "SELECT retained_position,recent_threads,observed_position,content
             FROM chat_groups JOIN group_messages USING(group_id) WHERE message_id='old_message'",
            [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )?;
        assert_eq!(group, (0, "[]".into(), 1, "今天喝焙茶。".into()));
        let fts: i64 = db.query_row("SELECT count(*) FROM memory_fts WHERE memory_fts MATCH '焙茶'", [], |row| row.get(0))?;
        assert_eq!(fts, 1);
        Ok(())
    }).unwrap();
}

#[test]
fn release_v10_upgrade_keeps_chat_index_and_saved_memory_on_reopen() {
    let fixture = Fixture::new();
    let db = rusqlite::Connection::open(fixture.0.join("memory.sqlite3")).unwrap();
    for sql in [
        include_str!("store/history.sql"),
        include_str!("store/records.sql"),
        include_str!("store/schema_v6.sql"),
        include_str!("store/history_visibility.sql"),
    ] {
        db.execute_batch(sql).unwrap();
    }
    db.execute_batch(
        "ALTER TABLE memories ADD COLUMN event_on TEXT;
         ALTER TABLE portrait_sources ADD COLUMN faded_at_reflection INTEGER NOT NULL DEFAULT 0;
         ALTER TABLE character_live_states ADD COLUMN context_json TEXT;
         INSERT INTO role_memory(card_id,migrated) VALUES('moon',1);
         INSERT INTO conversations(conversation_id,card_id,indexed_count,last_message_id)
             VALUES('chat_50','moon',1,'old');
         INSERT INTO chat_messages(conversation_id,position,message_id,is_user,starts_turn,content,
             image_count,recalled,sent_at_ms,local_date,searchable,terms)
             VALUES('chat_50',0,'old',1,1,'我养了一只猫',1,0,1,'2026-12-04','我养了一只猫','cat');
         INSERT INTO memories(card_id,note_id,kind,origin,topic,content,normalized,terms,importance,
             pinned,created_at_ms,updated_at_ms,source_at_ms,strength_on,evidence_on)
             VALUES('moon','pet',0,0,'猫','我养了一只猫','我养了一只猫','cat',4,1,1,1,1,
                 '2026-12-04','2026-12-04');
         INSERT INTO memory_evidence VALUES('moon','pet','chat_50','old');
         PRAGMA user_version=10;",
    ).unwrap();
    drop(db);

    for _ in 0..2 {
        let store = fixture.open();
        let checkpoint = store.checkpoint(CHAT, CARD).unwrap();
        assert_eq!(checkpoint.indexed_count, 1);
        assert_eq!(checkpoint.last_message_id, "old");
        store.read_with(|db| {
            let version = db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?;
            assert_eq!(version, super::SCHEMA_VERSION);
            let row: (String, i64, String, bool) = db.query_row(
                "SELECT s.content,s.image_count,m.source_scope,m.is_private
                 FROM memory_fts f JOIN memories m ON m.row_id=f.rowid
                 JOIN memory_evidence e USING(card_id,note_id)
                 JOIN chat_messages s USING(conversation_id,message_id)
                 WHERE memory_fts MATCH 'cat' AND m.pinned=1 AND s.row_id IN
                    (SELECT rowid FROM chat_fts WHERE chat_fts MATCH 'cat')",
                [], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)),
            )?;
            assert_eq!(row, ("我养了一只猫".into(), 1, "dm".into(), false));
            assert_eq!(db.pragma_query_value(None, "quick_check", |r| r.get::<_, String>(0))?, "ok");
            Ok(())
        }).unwrap();
    }
}

#[test]
fn schema_upgrade_installs_the_fts_update_trigger_on_an_existing_database() {
    let fixture = Fixture::new();
    let conn = rusqlite::Connection::open(fixture.0.join("memory.sqlite3")).unwrap();
    conn.execute_batch(include_str!("store/history.sql"))
        .unwrap();
    conn.execute_batch(include_str!("store/records.sql"))
        .unwrap();
    conn.execute_batch(include_str!("store/schema_v6.sql"))
        .unwrap();
    conn.pragma_update(None, "user_version", 7).unwrap();
    conn.execute_batch("INSERT INTO role_memory(card_id,migrated) VALUES('moon',1);
      INSERT INTO conversations(conversation_id,card_id,indexed_count,last_message_id) VALUES('chat_50','moon',1,'hidden');
      INSERT INTO chat_messages(conversation_id,position,message_id,is_user,starts_turn,content,image_count,recalled,
      sent_at_ms,local_date,searchable,terms) VALUES('chat_50',0,'hidden',1,0,'old withdrawn',0,1,1,'2026-12-04','old','withdrawn');").unwrap();
    drop(conn);
    for _ in 0..2 {
        let store = fixture.open();
        let checkpoint = store.checkpoint(CHAT, CARD).unwrap();
        assert_eq!(checkpoint.recalled_count, 1);
        store
            .read_with(|c| {
                assert_eq!(
                    c.query_row(
                        "SELECT count(*) FROM chat_fts WHERE chat_fts MATCH 'withdrawn'",
                        [],
                        |r| r.get::<_, u32>(0)
                    )?,
                    0
                );
                assert_eq!(
                    c.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?,
                    super::SCHEMA_VERSION
                );
                Ok(())
            })
            .unwrap();
    }
}
#[test]
fn reversed_activity_window_has_no_decay() {
    let fixture = Fixture::new();
    let store = fixture.open();
    append(
        &store,
        CHAT,
        CARD,
        exchange(1, "最近在做手工。", TODAY),
        10002,
    );
    store
        .read_with(|conn| {
            let clock = super::store::Activity::read(conn, CARD, TODAY)?;
            let state = super::lifecycle::State::NEW;
            assert_eq!(clock.age_until(state, TODAY, EARLIER), state);
            Ok(())
        })
        .unwrap();
}

#[test]
fn pending_quick_reply_context_obeys_the_same_memory_cutoff_and_source_mask() {
    let fixture = Fixture::new();
    let store = fixture.open();
    append(&store, CHAT, CARD, exchange(1, "旧消息", TODAY), 10002);
    store.clear_role(CARD, 15000).unwrap();
    store.write_with(|tx|{
        tx.execute("INSERT INTO forgotten_chat_sources VALUES(?1,'forgotten')",[CHAT])?;
        for (id,event_at,user_at) in [("old",14000,13000),("inflight",16000,14000),("forgotten",17000,16500),("allowed",18000,17500)] {
            let payload=json!({"event_id":id,"kind":"quick_reply","card_id":CARD,"conversation_id":CHAT,
                "user_message_id":id,"user_sent_at_ms":user_at,"user_text":id,"ai_segments":["收到"],
                "post_image_segments":[],"segment_quotes":[],"typing_rhythm":"Steady","generated_image_is_sprite_sheet":false,
                "created_at_ms":event_at,"local_offset_minutes":0,"ok":true,"error_message":""});
            tx.execute("INSERT INTO background_inbox(event_id,kind,card_id,conversation_id,payload_json,created_at_ms)
                VALUES(?1,'quick_reply',?2,?3,?4,?5)",rusqlite::params![id,CARD,CHAT,payload.to_string(),event_at])?;
        } Ok(())
    }).unwrap();
    assert_eq!(
        crate::background_inbox::pending_turns_for_card(&store, CARD).unwrap(),
        [
            (true, "allowed".to_owned(), 17500),
            (false, "收到".to_owned(), 18000)
        ]
    );
}

#[test]
fn natural_updates_select_old_evidence_beyond_the_recent_window() {
    let fixture = Fixture::new();
    let store = fixture.open();
    append(
        &store,
        CHAT,
        CARD,
        exchange(1, "目前在东京做独立开发。", EARLIER),
        11_000,
    );
    let plan = incremental(&store, CHAT, EARLIER);
    let mut first = fact_entry(1, "工作地点", "目前在东京做独立开发。", 4, 1);
    first["tags"] = json!(["搬家", "住所"]);
    batch(&store, &plan, json!([first]), json!([]));
    let old = &store.vault(CARD, "月", EARLIER).unwrap().entries[0].id;
    for n in 0..36 {
        store
            .save_note(
                CARD,
                None,
                &format!("雨天喜欢看第{n}册画集"),
                3,
                n == 0,
                TODAY,
                now_ms() + n,
            )
            .unwrap();
    }
    append(
        &store,
        CHAT,
        CARD,
        exchange(
            2,
            "也许会买张书桌。东西拆了一半。我搬家去大阪做独立开发了。",
            TODAY,
        ),
        22_000,
    );
    let plan = incremental(&store, CHAT, TODAY);
    assert_eq!(plan.topics.len(), 32);
    assert!(plan.topics.iter().any(|t| t.id == *old));
    let input = plan.input();
    let raw = input.call().unwrap().data.to_string();
    assert!(!raw.contains("买张书桌") && raw.contains("大阪"));
    // Model selected the neighbouring sentence, but quoted the new value correctly.
    let replacement = json!({"kind":"fact","user":"u3.2","text":"搬到大阪做独立开发。","topic":"工作地点","new_value":"大阪","replaces":old,"importance":4});
    batch(&store, &plan, json!([replacement]), json!([]));
    let entries = store.vault(CARD, "月", TODAY).unwrap().entries;
    assert!(entries.iter().any(|n| n.id == *old && !n.active));
    assert!(entries
        .iter()
        .any(|n| n.active && n.editable_content.contains("大阪")));
}

#[test]
fn grounded_events_associations_and_implicit_pairs() {
    let fixture = Fixture::new();
    let store = fixture.open();
    append(
        &store,
        CHAT,
        CARD,
        [
            exchange(1, "美式一喝就心悸。", TODAY),
            transcript(2, "车站东门碰头。", "我在东门等你。", TODAY),
            exchange(3, "明天复查。", TODAY),
            exchange(4, "深烘那款会让我手抖。", TODAY),
        ]
        .concat(),
        45_000,
    );
    let plan = incremental(&store, CHAT, TODAY);
    batch(
        &store,
        &plan,
        json!([
            {"kind":"fact","user":"u1.1","text":"美式一喝就心悸。","topic":"饮品反应","importance":4,"tags":["咖啡因","咖啡"]},
            {"kind":"shared","user":"u3.1","role":"a4.1","topic":"车站见面","importance":4},
            {"kind":"fact","user":"u5.1","text":"明天复查。","topic":"个人行程","importance":4,"event_date":"2026-12-05"},
            {"kind":"fact","user":"u7.1","text":"深烘那款会让我手抖。","topic":"饮品反应","importance":4}
        ]),
        json!([]),
    );
    let recall = || {
        store
            .context(CARD, Some(CHAT), 0, TODAY, "要喝咖啡吗")
            .unwrap()
            .observations
    };
    let first = recall();
    assert!(first
        .iter()
        .any(|v| v.contains("美式") && !v.contains("咖啡因")));
    assert!(first.iter().any(|v| v.contains("手抖")));
    // Moving briefly to a different subject does not re-enable the first one.
    assert!(store.allow_association(CARD, 0, "见面"));
    assert!(!recall().iter().any(|v| v.contains("手抖")));
    let ctx = store
        .role_context_for_proactive(CARD, "2026-12-05", 60_000, 1)
        .unwrap();
    assert!(crate::proactive_engine::has_due_commitment(
        &ctx,
        "2026-12-05"
    ));
    assert!(!crate::proactive_engine::has_due_commitment(
        &ctx,
        "2026-12-07"
    ));
    assert_eq!(
        store
            .reserve_event_checkin(CARD, "2026-12-06", 60_000)
            .unwrap()
            .unwrap()
            .date,
        "2026-12-05"
    );
    store
        .read_with(|c| {
            let (event, expiry): (String, String) = c.query_row(
                "SELECT event_on,expires_on FROM memories WHERE topic='个人行程'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            assert_eq!(
                (event.as_str(), expiry.as_str()),
                ("2026-12-05", "2026-12-07")
            );
            Ok(())
        })
        .unwrap();
    assert!(store
        .vault(CARD, "月", TODAY)
        .unwrap()
        .entries
        .iter()
        .any(|n| n.content.contains("角色回应") && n.content.contains("东门")));
}

#[test]
fn fading_keeps_grounded_portrait_until_reconsidered_and_archiving_hides_it() {
    let fixture = Fixture::new();
    let store = fixture.open();
    store
        .save_note(CARD, None, "每周在海边捡贝壳", 5, false, EARLIER, 1000)
        .unwrap();
    let p = store.portrait(CARD, TODAY, true, true).unwrap().unwrap();
    let id = p.notes[0].id.clone();
    let reflect = |p: &super::portrait::Plan, refs: Value, text: &str| {
        p.validate(&json!({"refs":refs,"impression":text}).to_string())
    };
    for (refs, text) in [
        (json!(["unknown"]), "我总想到海边"),
        (json!([id]), "我记得你捡了999个贝壳"),
        (json!([id]), "根据聊天记录你常去海边"),
        (json!([id]), "我记得你七月十九日去了海边"),
    ] {
        assert!(reflect(&p, refs, text).is_err());
    }
    let text = "我想到你，总会想到潮水退下去以后留在沙子里的贝壳。";
    store
        .commit_portrait(&p, reflect(&p, json!([id]), text).unwrap(), 1100, None)
        .unwrap();
    store
        .write_with(|c| {
            c.execute("UPDATE memories SET strength=0.4", [])?;
            Ok(())
        })
        .unwrap();
    assert_eq!(store.vault(CARD, "月", TODAY).unwrap().summary, text);
    let q = store.portrait(CARD, TODAY, true, false).unwrap().unwrap();
    store
        .commit_portrait(&q, reflect(&q, json!([id]), text).unwrap(), 1200, None)
        .unwrap();
    assert!(store.portrait(CARD, TODAY, true, false).unwrap().is_none());
    let old = store
        .context(CARD, None, 0, "2027-05-10", "海边捡贝壳")
        .unwrap();
    assert!(old.observations[0].contains("几个月前"));
    store
        .set_note_archived(CARD, &id, true, TODAY, 1300)
        .unwrap();
    assert!(store.vault(CARD, "月", TODAY).unwrap().summary.is_empty());
}

#[test]
fn private_search_reads_sleeping_notes_and_speaker_scoped_visible_history() {
    use super::MemorySearch;
    let fixture = Fixture::new();
    let store = fixture.open();
    store
        .save_note(CARD, None, "翠微茶盏", 4, false, EARLIER, 1000)
        .unwrap();
    store
        .write_with(|c| {
            c.execute("UPDATE memories SET strength=0.05", [])?;
            Ok(())
        })
        .unwrap();
    append(
        &store,
        CHAT,
        CARD,
        transcript(1, "木书架刚搬进屋。", "书架就叫小松塔。", TODAY),
        12_000,
    );
    let find = |value: &str| {
        store
            .read_with(|c| {
                MemorySearch::parse(value)
                    .unwrap()
                    .lookup(c, CARD, TODAY, 29_000)
            })
            .unwrap()
            .join(" ")
    };
    assert!(find("翠微").contains("翠微茶盏"));
    assert!(find("书架|2026-12-04|2026-12-04").contains("你说「书架就叫小松塔"));
    assert!(find("|2026-12-04|2026-12-04").contains("对方说「木书架"));
    assert!(find("书架|2026-12-01|2026-12-02").is_empty());
    assert!(MemorySearch::parse("|2026-02-30|2026-12-04").is_none());
    append(
        &store,
        "another",
        "another-card",
        transcript(1, "书架藏着彩虹扇。", "收到彩虹扇。", TODAY),
        12_001,
    );
    assert!(!find("彩虹扇").contains("彩虹扇"));
    append(
        &store,
        CHAT,
        CARD,
        transcript(2, "我有紫铜钥匙。", "紫铜钥匙就在盒子里。", TODAY),
        22_000,
    );
    store
        .write_with(|c| {
            c.execute(
                "INSERT INTO forgotten_chat_sources VALUES(?1,?2)",
                params![CHAT, "m2-0"],
            )?;
            Ok(())
        })
        .unwrap();
    assert!(!find("紫铜钥匙").contains("紫铜钥匙"));
    let c = store.checkpoint(CHAT, CARD).unwrap();
    store
        .sync_retractions(CHAT, CARD, &["m1-1".to_owned()], c.history_version, 30_000)
        .unwrap();
    assert!(!find("书架").contains("小松塔"));
    store.clear_role(CARD, 31_000).unwrap();
    assert!(find("书架").is_empty() && find("翠微").is_empty());
}

#[test]
fn v18_upgrade_adds_photo_desc_idempotently_and_group_remember_isolates_from_dm() {
    let fixture = Fixture::new();
    let store = fixture.open();
    store
        .write_with(|tx| {
            tx.execute_batch(
                "INSERT INTO role_memory(card_id,migrated) VALUES('moon',1);
                 INSERT INTO chat_groups(group_id,name,created_at_ms,updated_at_ms)
                 VALUES('g_v18','旧群',1,1);
                 INSERT INTO chat_group_members(group_id,card_id,nickname,role_summary,joined_at_ms)
                 VALUES('g_v18','moon','月亮','',1);
                 INSERT INTO group_messages(group_id,position,message_id,sender_name,content,mentions_json,
                    photo_count,sent_at_ms,local_date,local_offset_minutes,turn_id,search_terms)
                 VALUES('g_v18',1,'old_photo','用户','给你看照片','{}',1,1,'2026-12-08',540,'t0','照片');
                 ALTER TABLE group_messages DROP COLUMN photo_desc;",
            )?;
            tx.pragma_update(None, "user_version", 18)?;
            Ok(())
        })
        .unwrap();
    drop(store);

    for _ in 0..2 {
        let reopened = fixture.open();
        reopened
            .read_with(|db| {
                assert_eq!(
                    db.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))?,
                    super::SCHEMA_VERSION
                );
                let has_col: bool = db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM pragma_table_info('group_messages') WHERE name='photo_desc')",
                    [],
                    |row| row.get(0),
                )?;
                assert!(has_col);
                let desc: Option<String> = db.query_row(
                    "SELECT photo_desc FROM group_messages WHERE message_id='old_photo'",
                    [],
                    |row| row.get(0),
                )?;
                assert_eq!(desc, None);
                Ok(())
            })
            .unwrap();
    }

    let store = fixture.open();
    let note = super::RememberNote::parse("火锅约定|周五晚上七点在老街吃火锅").unwrap();
    store
        .remember_in_scope(
            CARD,
            vec![note],
            "group:g_v18",
            Some(("g_v18", "old_photo")),
            "我们周五晚上七点在老街吃火锅好不好？",
            TODAY,
            10_000,
            None,
        )
        .unwrap();
    store
        .read_with(|db| {
            let (scope, is_private, content): (String, bool, String) = db.query_row(
                "SELECT source_scope,is_private,content FROM memories WHERE card_id=?1 AND topic='火锅约定'",
                [CARD],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )?;
            assert_eq!(scope, "group:g_v18");
            assert!(!is_private);
            assert!(content.contains("老街吃火锅"));
            let dm_count: i64 = db.query_row(
                "SELECT count(*) FROM memories WHERE card_id=?1 AND source_scope='dm'",
                [CARD],
                |row| row.get(0),
            )?;
            assert_eq!(dm_count, 0);
            let ctx = super::group_dialogue_context(
                db,
                CARD,
                "g_v18",
                TODAY,
                &super::RecallQuery::new(false, [("老街 火锅", None)]),
            )?;
            assert!(ctx.observations.iter().any(|item| item.contains("老街吃火锅")));
            Ok(())
        })
        .unwrap();
}

#[test]
fn expressions_count_across_batches_isolate_scopes_filter_profanity_and_cool_down_10_turns() {
    let fixture = Fixture::new();
    let store = fixture.open();

    // Batch 1 in DM conv1: filters profanity/venting and caps to 2 items.
    append(
        &store,
        CHAT,
        CARD,
        exchange(1, "最近加班好多，周末终于能喝杯咖啡啦。", TODAY),
        1_000,
    );
    let plan1 = incremental(&store, CHAT, TODAY);
    let raw1 = json!({
        "entries": [],
        "threads": [],
        "expressions": [
            {"situation": "对方吐槽加班时", "style": "卧槽太惨了"},
            {"situation": "聊到咖啡时", "style": "句尾爱带个「呀」"},
            {"situation": "平时道别时", "style": "说「早点歇着」"},
            {"situation": "随便聊天时", "style": "第三条应被截断"}
        ]
    })
    .to_string();
    let obs1 = plan1.input().validate(&raw1).unwrap();
    assert_eq!(obs1.expressions.len(), 2);
    assert_eq!(obs1.expressions[0].style, "句尾爱带个「呀」");
    assert_eq!(obs1.expressions[1].style, "说「早点歇着」");
    store.commit_observation(&plan1, obs1, 1_500, None).unwrap();

    // Same expression appearing only once (seen_count = 1) must NOT activate yet.
    let first_draw = store
        .context(CARD, Some(CHAT), 0, TODAY, "喝咖啡")
        .unwrap()
        .learned_expressions;
    assert!(first_draw.is_empty());

    // Repeating within the exact same batch key must not double-count;
    // a different DM conversation (chat_2) increments seen_count to 2 and activates.
    append(
        &store,
        "chat_2",
        CARD,
        exchange(1, "今天也去买了杯冰美式咖啡。", TODAY),
        2_000,
    );
    let plan2 = incremental(&store, "chat_2", TODAY);
    let raw2 = json!({
        "entries": [],
        "threads": [],
        "expressions": [
            {"situation": "聊到喝咖啡时", "style": "句尾爱带个「呀」"}
        ]
    })
    .to_string();
    let obs2 = plan2.input().validate(&raw2).unwrap();
    store.commit_observation(&plan2, obs2, 2_500, None).unwrap();

    // Group scope must stay strictly isolated from DM scope.
    store.read_with(|db| {
        let group_hits = store.select_expressions(db, super::ExpressionScope::Group, "group_a", "喝咖啡")?;
        assert!(group_hits.is_empty());
        Ok(())
    }).unwrap();

    // Turn 1: activated expression is drawn in DM!
    let turn1 = store
        .context(CARD, Some(CHAT), 0, TODAY, "喝咖啡")
        .unwrap()
        .learned_expressions;
    assert_eq!(turn1.len(), 1);
    assert_eq!(turn1[0].style, "句尾爱带个「呀」");

    // Next 10 turns (turns 2..=11): cooled down, must NOT be drawn.
    for t in 2..=11 {
        let cooled = store
            .context(CARD, Some(CHAT), 0, TODAY, "喝咖啡")
            .unwrap()
            .learned_expressions;
        assert!(cooled.is_empty(), "turn {t} should still be cooled down");
    }

    // Turn 12: 10-turn cooldown elapsed, eligible again!
    let turn12 = store
        .context(CARD, Some(CHAT), 0, TODAY, "喝咖啡")
        .unwrap()
        .learned_expressions;
    assert_eq!(turn12.len(), 1);
    assert_eq!(turn12[0].style, "句尾爱带个「呀」");
}

#[test]
fn generic_terms_are_filtered_and_pure_tag_recall_requires_two_words_or_one_entity() {
    for generic in [
        "回家", "吃饭", "睡觉", "今天", "昨天", "明天", "开心", "难过", "累了", "觉得", "感觉", "真的",
    ] {
        assert!(super::terms::terms(generic).is_empty(), "{generic} should be filtered");
    }

    let fixture = Fixture::new();
    let store = fixture.open();
    append(
        &store,
        CHAT,
        CARD,
        exchange(1, "周末在露台用 Switch 打游戏和折腾盆栽。", TODAY),
        1_000,
    );
    let plan = incremental(&store, CHAT, TODAY);
    let raw = json!({
        "entries": [{
            "kind": "fact",
            "user": "u1.1",
            "text": "周末在露台用它打游戏和折腾盆栽。",
            "topic": "周末兴趣",
            "importance": 4,
            "entities": ["Switch"],
            "tags": ["开心", "回家", "磨豆机", "滤纸", "喷壶", "营养土", "陶土盆", "手摇磨", "多余第七词"]
        }],
        "threads": []
    })
    .to_string();
    let observed = plan.input().validate(&raw).unwrap();
    assert_eq!(observed.notes.len(), 1);
    let tags: Vec<&str> = observed.notes[0].tags.split_ascii_whitespace().collect();
    assert_eq!(tags, ["磨豆机", "滤纸", "喷壶", "营养土", "陶土盆", "手摇磨"]);
    store.commit_observation(&plan, observed, 1_500, None).unwrap();

    // Generic filler query or single common tag must NOT pull up the memory.
    assert!(store.context(CARD, Some(CHAT), 0, TODAY, "今天回家吃饭开心").unwrap().observations.is_empty());
    assert!(store.context(CARD, Some(CHAT), 0, TODAY, "买了个磨豆机").unwrap().observations.is_empty());

    // 2 common scene tags DO pull up the memory.
    let two_tags = store.context(CARD, Some(CHAT), 0, TODAY, "买磨豆机和滤纸").unwrap().observations;
    assert_eq!(two_tags.len(), 1);
    assert!(two_tags[0].contains("露台"));

    // 1 high-distinction entity DOES pull up the memory.
    let one_entity = store.context(CARD, Some(CHAT), 0, TODAY, "想借 Switch 玩").unwrap().observations;
    assert_eq!(one_entity.len(), 1);
    assert!(one_entity[0].contains("露台"));
}

#[test]
fn self_event_anchors_assistant_locks_subject_expires_and_stays_isolated() {
    let fixture = Fixture::new();
    let store = fixture.open();
    append(
        &store,
        CHAT,
        CARD,
        [
            exchange(1, "最近有什么新鲜事呀。", TODAY),
            transcript(2, "我昨天刚去巷口书店买了一本旧胶片画册。", "听起来好有意思。", TODAY),
        ]
        .concat(),
        1_000,
    );
    // Add an assistant line directly via transcript helper (role = a2.1).
    let fixture2 = Fixture::new();
    let store2 = fixture2.open();
    append(
        &store2,
        CHAT,
        CARD,
        [
            transcript(1, "今天忙吗。", "我刚把阳台的薄荷换了个陶盆，这两天准备再晒晒太阳。", TODAY),
            transcript(2, "我明天要去医院复查。", "好，复查完告诉我。", TODAY),
        ]
        .concat(),
        2_000,
    );
    let plan = incremental(&store2, CHAT, TODAY);
    let raw = json!({
        "entries": [
            // Invalid: user-subject hijack on self_event must be rejected.
            {"kind": "self_event", "role": "a2.1", "text": "用户把薄荷换了陶盆。", "topic": "植物", "importance": 4},
            // Invalid: anchoring user line instead of assistant line must be rejected.
            {"kind": "self_event", "role": "u3.1", "text": "明天要去医院复查。", "topic": "复查", "importance": 4},
            // Valid self_event anchored to assistant a2.1.
            {"kind": "self_event", "role": "a2.1", "text": "把阳台的薄荷换了个陶盆，这两天准备晒晒太阳。", "topic": "阳台薄荷", "importance": 4, "tags": ["薄荷", "陶盆"]}
        ],
        "threads": []
    })
    .to_string();
    let observed = plan.input().validate(&raw).unwrap();
    assert_eq!(observed.notes.len(), 1);
    assert_eq!(observed.notes[0].subject, "__self__");
    assert!(observed.notes[0].user_id.is_empty());
    assert!(observed.notes[0].role_id.is_some());
    assert_eq!(observed.notes[0].expires_on.as_deref(), Some("2026-12-14")); // TODAY(12-04) + 10 days (7..=14)
    assert!(observed.notes[0].is_private);
    store2.commit_observation(&plan, observed, 2_500, None).unwrap();

    // Must never leak into portrait candidates, proactive memories, or group recall.
    assert!(store2.portrait(CARD, TODAY, true, true).unwrap().is_none());
    let proactive = store2
        .role_context_for_proactive(CARD, TODAY, 25_000, 4)
        .unwrap();
    assert!(proactive.memories.is_empty());
    assert_eq!(proactive.continuity.self_events.len(), 1);
    assert!(proactive.continuity.relationship.is_empty());
    assert!(store2.reserve_event_checkin(CARD, "2026-12-16", 5_000).unwrap().is_none());
    store2.read_with(|db| {
        let group = super::group_dialogue_context(
            db,
            CARD,
            "any_group",
            TODAY,
            &super::RecallQuery::new(false, [("薄荷 陶盆", None)]),
        )?;
        assert!(group.observations.is_empty());
        Ok(())
    }).unwrap();

    // Must be recalled in DM continuity as character self-report, never as user fact.
    let recalled = store2
        .context(CARD, Some(CHAT), 0, TODAY, "你阳台薄荷和陶盆怎么样了")
        .unwrap();
    assert!(recalled.observations.is_empty(), "the same note must not spend a second slot");
    let background = recalled.recent_background.join(" ");
    assert_eq!(background.matches("你近期自述：").count(), 1);
    assert!(background.contains("薄荷") && !background.contains("用户说"));
    drop(store);
}

#[test]
fn v20_to_v21_migration_preserves_memories_and_enables_self_event_and_expressions() {
    let fixture = Fixture::new();
    let db = rusqlite::Connection::open(fixture.0.join("memory.sqlite3")).unwrap();
    db.execute_batch(include_str!("store/history.sql")).unwrap();
    // Simulate a real v20 database without `tags` and with old `CHECK(kind IN (0,1))`.
    let old_records = include_str!("store/records.sql")
        .replace("CHECK(kind IN (0,1,2))", "CHECK(kind IN (0,1))")
        .replace("    tags TEXT NOT NULL DEFAULT '',\n", "")
        .replace("    tags TEXT NOT NULL DEFAULT '',\r\n", "");
    db.execute_batch(&old_records).unwrap();
    db.execute_batch(include_str!("store/schema_v6.sql")).unwrap();
    db.execute_batch(include_str!("store/history_visibility.sql")).unwrap();
    db.execute_batch(
        "ALTER TABLE memories ADD COLUMN event_on TEXT;
         ALTER TABLE portrait_sources ADD COLUMN faded_at_reflection INTEGER NOT NULL DEFAULT 0;
         ALTER TABLE character_live_states ADD COLUMN context_json TEXT;",
    ).unwrap();
    db.execute_batch(include_str!("store/stickers.sql")).unwrap();
    db.execute_batch(include_str!("store/groups.sql")).unwrap();
    db.execute_batch(include_str!("store/group_memory.sql")).unwrap();
    db.execute_batch(include_str!("store/group_social.sql")).unwrap();
    db.execute_batch(include_str!("store/group_proactive.sql")).unwrap();
    db.execute_batch(include_str!("store/sticker_history.sql")).unwrap();
    db.execute_batch(
        "ALTER TABLE memories ADD COLUMN self_contained INTEGER NOT NULL DEFAULT 0;
         ALTER TABLE chat_groups ADD COLUMN retained_position INTEGER NOT NULL DEFAULT 0;
         ALTER TABLE chat_groups ADD COLUMN recent_threads TEXT NOT NULL DEFAULT '[]';
         INSERT INTO role_memory(card_id,migrated) VALUES('moon',1);
         INSERT INTO memories(card_id,note_id,kind,origin,topic,content,normalized,terms,importance,
             pinned,created_at_ms,updated_at_ms,source_at_ms,strength_on,evidence_on)
         VALUES('moon','legacy_1',0,0,'焙茶','我喜欢焙茶。','我喜欢焙茶','焙茶',4,1,1,1,1,'2026-12-04','2026-12-04');
         INSERT INTO portrait_sources(card_id,note_id) VALUES('moon','legacy_1');
         PRAGMA user_version=20;",
    ).unwrap();
    drop(db);

    let store = fixture.open();
    store.read_with(|db| {
        let version: i64 = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
        assert_eq!(version, super::SCHEMA_VERSION);
        let fk_issues: i64 = db.prepare("PRAGMA foreign_key_check")?.query_map([], |_| Ok(())).unwrap().count() as i64;
        assert_eq!(fk_issues, 0);
        let fts_hits: i64 = db.query_row("SELECT count(*) FROM memory_fts WHERE memory_fts MATCH '焙茶'", [], |r| r.get(0))?;
        assert_eq!(fts_hits, 1);
        db.execute(
            "INSERT INTO memories(card_id,note_id,kind,origin,topic,subject,content,normalized,terms,tags,importance,
                created_at_ms,updated_at_ms,source_at_ms,strength_on,evidence_on,expires_on,is_private,self_contained)
             VALUES('moon','se_1',2,0,'薄荷','__self__','给薄荷换盆','给薄荷换盆','薄荷','薄荷 陶盆',4,2,2,2,'2026-12-05','2026-12-05','2026-12-15',1,1)",
            [],
        )?;
        db.execute(
            "INSERT INTO learned_expressions(scope_type,scope_id,normalized,situation,style,seen_count,last_batch_key,updated_at_ms)
             VALUES('dm','moon','呀','闲聊','句尾加呀',2,'b1',1)",
            [],
        )?;
        Ok(())
    }).unwrap();
}

#[test]
fn pinned_correction_requires_activation_not_an_edit_or_pin() {
    use super::RememberNote;
    let fixture = Fixture::new();
    let store = fixture.open();
    let today = "2026-12-12";
    let save = |text, at| {
        store
            .remember(
                CARD,
                vec![RememberNote::parse(text).unwrap()],
                text,
                today,
                at,
                None,
            )
            .unwrap()
    };
    save("tea|用户喜欢乌龙茶。", 100);
    let entries = || store.vault(CARD, "Luna", today).unwrap().entries;
    let old = entries()[0].id.clone();
    store.pin(CARD, &old, today, 110).unwrap();
    save("tea|用户喜欢茉莉茶。", 200);
    save("tea|用户喜欢茉莉茶。", 210);
    let notes = entries();
    assert_eq!(notes.len(), 2);
    let review = notes.iter().find(|n| n.id != old).unwrap();
    assert_eq!(review.activation, MemoryActivation::Archived);
    assert!(review.pending_review);
    assert!(store.pin(CARD, &review.id, today, 230).is_err());
    assert!(store
        .save_note(CARD, Some(&review.id), &review.content, 5, true, today, 240)
        .is_err());
    assert!(entries()
        .iter()
        .any(|n| n.id == old && n.active && n.pinned));
    store
        .set_note_archived(CARD, &review.id, false, today, 250)
        .unwrap();
    assert!(!entries().iter().any(|n| n.id == old && n.active));
    assert!(entries()
        .iter()
        .any(|n| n.id == review.id && n.activation == MemoryActivation::Active));
}

#[test]
fn manual_revision_is_protected_without_changing_source() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let today = "2026-12-12";
    let save = |text, at| {
        store
            .remember(
                CARD,
                vec![super::RememberNote::parse(text).unwrap()],
                text,
                today,
                at,
                None,
            )
            .unwrap()
    };
    save("tea|用户喜欢乌龙茶。", 100);
    let old = store.vault(CARD, "Luna", today).unwrap().entries.remove(0);
    store
        .save_note(
            CARD,
            Some(&old.id),
            "用户喜欢冷泡乌龙茶。",
            4,
            false,
            today,
            110,
        )
        .unwrap();
    save("tea|用户喜欢茉莉茶。", 200);
    let entries = store.vault(CARD, "Luna", today).unwrap().entries;
    assert!(entries
        .iter()
        .any(|n| n.active && n.id == old.id && !n.pinned));
    let pending = entries
        .iter()
        .find(|n| n.pending_review && n.activation == MemoryActivation::Archived)
        .unwrap();
    store
        .save_note(
            CARD,
            Some(&old.id),
            "用户喜欢热乌龙茶。",
            4,
            false,
            today,
            210,
        )
        .unwrap();
    assert!(store
        .set_note_archived(CARD, &pending.id, false, today, 220)
        .is_err());
    assert!(!store
        .vault(CARD, "Luna", today)
        .unwrap()
        .entries
        .iter()
        .any(|n| n.active && n.pending_review));
}

#[test]
fn prior_values_are_private_explicit_and_forgettable() {
    use super::{ForgetTarget, RememberNote};
    let fixture = Fixture::new();
    let store = fixture.open();
    let today = "2026-12-12";
    for (at, raw) in [
        (100, "住址|我住在杭州。"),
        (200, "住址|我住在成都。"),
        (300, "住址|我住在南京。"),
    ] {
        store
            .remember(
                CARD,
                vec![RememberNote::parse(raw).unwrap()],
                raw,
                today,
                at,
                None,
            )
            .unwrap();
    }
    let history = |q| {
        store
            .context(CARD, None, 0, today, q)
            .unwrap()
            .recent_background
            .join(" ")
    };
    assert!(!history("我住在哪里？").contains("杭州"));
    assert!(!history("以前喜欢的饮料是什么？").contains("杭州"));
    let raw = history("我以前住在哪些城市？");
    assert!(
        raw.contains("杭州") && raw.contains("成都") && raw.contains("当前：我住在南京"),
        "{raw}"
    );
    assert!(store
        .forget(
            CARD,
            &ForgetTarget::from_request("请忘记杭州").unwrap(),
            today,
            400,
            None
        )
        .unwrap());
    assert!(!history("我以前住在哪里？").contains("杭州"));
}

#[test]
fn long_chat_keeps_short_raw_exchanges_and_finds_the_first_fact() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let day = "2026-12-12";
    for n in 0..10 {
        let messages = (1 + 50 * n..=50 * (n + 1))
            .flat_map(|turn| {
                exchange(
                    turn,
                    if turn == 1 {
                        "我的猫叫焦糖布丁。"
                    } else {
                        "刚吃完饭。"
                    },
                    day,
                )
            })
            .collect();
        append(&store, CHAT, CARD, messages, now_ms());
    }
    assert!(store
        .observation(
            CHAT,
            CARD,
            day,
            now_ms() + 2_000,
            super::observer::Mode::Archive { threshold: 200_000 }
        )
        .unwrap()
        .is_none());
    let recall = store
        .context(CARD, Some(CHAT), 1000, day, "你还记得焦糖布丁吗？")
        .unwrap();
    assert!(
        recall
            .earlier_user_words
            .iter()
            .any(|line| line.contains("焦糖布丁")),
        "{recall:?}"
    );
}

#[test]
fn dated_open_items_and_boundaries_survive_noise_but_closed_items_never_prompt_checkins() {
    let fixture = Fixture::new();
    let store = fixture.open();
    store.ensure_role(CARD).unwrap();
    store.write_with(|tx| {
        tx.execute_batch("WITH RECURSIVE ids(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM ids WHERE i<10000)
            INSERT INTO memories(card_id,note_id,kind,origin,topic,content,normalized,terms,importance,created_at_ms,updated_at_ms,source_at_ms,strength_on,evidence_on,expires_on,event_on)
            SELECT 'moon','n'||i,0,0,'t'||i,CASE i WHEN 1 THEN '周五面试' WHEN 2 THEN '不要叫小名' ELSE '生活'||i END,'key'||i,'',4,i,i,i,'2026-12-01','2026-12-01',
                CASE WHEN i=1 THEN '2026-12-06' END, CASE WHEN i=1 THEN '2026-12-04' END FROM ids;
            INSERT INTO note_context(card_id,note_id,phase) SELECT card_id,note_id,CASE note_id WHEN 'n1' THEN 'open' WHEN 'n2' THEN 'boundary' ELSE 'bond' END FROM memories;")?;
        Ok(())
    }).unwrap();
    let mut times=Vec::new();
    for _ in 0..20 {
        let started=std::time::Instant::now();
        let result=store.context(CARD,None,0,"2026-12-04","今天呢").unwrap();
        times.push(started.elapsed());
        let text=result.recent_background.join(" ");
        assert!(text.contains("周五面试") && text.contains("不要叫小名"),"{text}");
        assert!(result.recent_background.len()<=8);
    }
    times.sort();
    eprintln!("10k DM recall: median {:?}, p95 {:?}",times[9],times[18]);
    store.write_with(|tx| {
        tx.execute_batch("UPDATE note_context SET phase='boundary' WHERE note_id IN ('n3','n4','n5','n6','n7','n8','n9','n10');
            UPDATE note_context SET phase='open' WHERE note_id='n9998';
            UPDATE memories SET followed_up_at_ms=25000 WHERE note_id='n9998';")?;
        Ok(())
    }).unwrap();
    let text = store.context(CARD,None,0,"2026-12-04","今天呢").unwrap().recent_background.join(" ");
    assert!(text.contains("周五面试") && !text.contains("生活9998"),"{text}");
    store.write_with(|tx| {
        tx.execute_batch("UPDATE memories SET topic='t1',content='面试结束' WHERE note_id='n9999';
            UPDATE note_context SET phase='closed' WHERE note_id='n9999';
            UPDATE memories SET topic='t1',pinned=1,content='面试常用英文名' WHERE note_id='n11';
            DELETE FROM note_context WHERE note_id='n11';")?;
        Ok(())
    }).unwrap();
    let result=store.context(CARD,None,0,"2026-12-04","今天呢").unwrap();
    let text=result.recent_background.join(" ");
    assert!(text.contains("面试结束") && !text.contains("周五面试"));
    assert!(result
        .observations
        .iter()
        .any(|line| line.contains("面试常用英文名")));
    assert!(store
        .reserve_event_checkin(CARD, "2026-12-05", 30000)
        .unwrap()
        .is_none());
}

#[test]
fn compact_context_preserves_attribution_and_explicit_evidence() {
    let mut ctx = super::DialogueContext {
        impression: "不吃香菜".into(),
        recent_background: vec!["2026-12-05 · 已结束，勿追问：周五面试".into(); 2],
        observations: vec!["不吃香菜".into(),"周五面试".into(),"她不吃香菜".into(),"你近期自述：周五面试".into(),"她不吃香菜".into()],
        earlier_user_words: vec!["周五面试".into()],..Default::default()
    };
    ctx.compact();
    assert_eq!(ctx.recent_background.len(),1);
    assert_eq!(ctx.observations,["她不吃香菜","你近期自述：周五面试"]);
    assert_eq!(ctx.earlier_user_words,["周五面试"]);
    for text in ["我最爱香菜，逗你玩的", "我搬到巴黎了，说着玩的", "我喜欢咖啡，开玩笑的"] {
        assert!(super::input::signal(text).is_none());
    }
}

#[test]
fn moments_require_visible_participation_at_turn_time_and_rank_before_limiting() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let write = |sql: &str| {
        store
            .write_with(|db| {
                db.execute_batch(sql)?;
                Ok(())
            })
            .unwrap()
    };
    write(
        "INSERT INTO moments(author,body,created_ms) VALUES
        ('moon','海边捡到蓝色贝壳',10),('moon','咖啡店',20),('moon','山路',30),
        ('','用户的合唱排练',40),('','未邀请的秘密',50),('sun','其他角色',60),('moon','',70);
        INSERT INTO moment_comments(post,author,body,created_ms) VALUES(4,'moon','加油',90);",
    );
    let read = |role: &str, text: &str, at| {
        store
            .context_for_query(
                role,
                None,
                0,
                "2026-12-13",
                &RecallQuery::new(false, [(text, None)]).with_current_text(text, None, at),
                None,
            )
            .unwrap()
            .recent_background
            .join("|")
    };
    let earlier = read(CARD, "朋友圈", 80);
    assert!(!earlier.contains("合唱"), "{earlier}");
    assert!(read(CARD, "蓝色贝壳", 100).contains("海边"));
    let later = read(CARD, "朋友圈", 100);
    assert!(later.contains("用户发的朋友圈：用户的合唱排练"));
    assert!(!later.contains("秘密") && !later.contains("其他角色"));
    assert!(!read("sun", "朋友圈", 100).contains("合唱"));
    write("INSERT INTO muted_authors VALUES('moon')");
    assert!(read(CARD, "朋友圈", 100).is_empty());
    write("DELETE FROM muted_authors; DELETE FROM moment_comments; DELETE FROM moments WHERE author='moon';");
    assert!(read(CARD, "朋友圈", 100).is_empty());
}

#[test]
fn archive_replaces_only_grounded_continuations_and_keeps_questions_out_of_facts() {
    let fixture = Fixture::new();
    let store = fixture.open();
    append(
        &store,
        CHAT,
        CARD,
        transcript(
            1,
            "乐团面试已经取消了。新乐谱放在哪里？",
            "我去问一下。",
            TODAY,
        ),
        10000,
    );
    let mut plan = incremental(&store, CHAT, TODAY);
    plan.mode = Mode::Archive { threshold: 100 };
    plan.previous = ["乐团面试还在准备中", "周末一起去看海"]
        .map(|text| super::observer::Thread {
            text: text.to_owned(),
            message_ids: [text.to_owned()].into(),
            expires_on: None,
            narrative: false,
        })
        .to_vec();
    let input = plan.input();
    let data = input.call().unwrap().data;
    let question = data["transcript"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["text"].as_str().unwrap().contains("新乐谱"))
        .unwrap();
    assert_eq!(question["eligible"], false);
    let observed = input
        .validate(
            &json!({"threads":[
                {"text":"乐团面试已经取消了。","refs":["p1","u1.1"]},
                {"text":"用户想知道新乐谱存放地点。","refs":[question["id"]]},
                {"text":"新乐谱放在这里。","refs":[question["id"]]},
                {"text":"周末一起去看海变成2038年","refs":["p2","u1.1"]}
            ]})
            .to_string(),
        )
        .unwrap();
    let lines = observed
        .threads
        .iter()
        .map(|t| t.text.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        lines,
        [
            "乐团面试已经取消了。",
            "用户想知道新乐谱存放地点。",
            "周末一起去看海"
        ]
    );
    assert_eq!(observed.threads[0].message_ids.len(), 2);
}

#[test]
fn later_feedback_and_self_updates_supersede_only_their_own_topic() {
    let fixture = Fixture::new();
    let store = fixture.open();
    store.ensure_role(CARD).unwrap();
    store.write_with(|db| {
        db.execute_batch("INSERT INTO memories(card_id,note_id,kind,origin,topic,subject,content,normalized,terms,importance,created_at_ms,updated_at_ms,source_at_ms,strength_on,evidence_on)
            VALUES ('moon','nickname',1,0,'称呼','','都叫小月','a','',4,1,1,1,'2026-12-02','2026-12-02'),
            ('moon','limit',0,0,'称呼','','当着同事别叫小月','b','',4,2,2,2,'2026-12-02','2026-12-02'),
            ('moon','start',2,0,'围巾','__self__','在织围巾','c','',4,3,3,3,'2026-12-02','2026-12-02'),
            ('moon','done',2,0,'围巾','__self__','织完围巾了','d','',4,4,4,4,'2026-12-02','2026-12-02');
            INSERT INTO note_context(card_id,note_id,phase) VALUES ('moon','nickname','bond'),('moon','limit','boundary'),('moon','start','open'),('moon','done','closed');")?;
        Ok(())
    }).unwrap();
    let lines = store.context(CARD,None,0,"2026-12-03","今天呢").unwrap().recent_background.join(" ");
    assert!(lines.contains("当着同事别叫小月") && !lines.contains("都叫小月"), "{lines}");
    assert!(lines.contains("你的近况，已结束") && lines.contains("织完围巾了") && !lines.contains("在织围巾"), "{lines}");
}

#[test]
fn old_shared_experience_survives_chatter_but_not_a_correction_or_archive() {
    let fixture = Fixture::new();
    let store = fixture.open();
    store.ensure_role(CARD).unwrap();
    store.write_with(|db| {
        db.execute_batch("WITH RECURSIVE ids(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM ids WHERE i<48)
            INSERT INTO memories(card_id,note_id,kind,origin,topic,content,normalized,terms,importance,created_at_ms,updated_at_ms,source_at_ms,strength_on,evidence_on)
            SELECT 'moon','n'||i,1,0,'t'||i,CASE i WHEN 1 THEN '一起画了纸灯' ELSE '晚饭'||i END,'note'||i,'',CASE i WHEN 1 THEN 5 ELSE 3 END,i,i,i,'2026-12-02','2026-12-02' FROM ids;
            INSERT INTO note_context(card_id,note_id,phase) SELECT card_id,note_id,'bond' FROM memories;")?;
        Ok(())
    }).unwrap();
    let lines=||store.context(CARD,None,0,"2026-12-03","今天呢").unwrap().recent_background.join(" ");
    let before=lines();
    assert!(before.contains("一起画了纸灯") && before.contains("晚饭48"),"{before}");
    store.write_with(|tx| {tx.execute("UPDATE memories SET topic='t1' WHERE note_id='n48'",[])?;Ok(())}).unwrap();
    assert!(!lines().contains("一起画了纸灯"));
    store.write_with(|tx| {tx.execute_batch("UPDATE memories SET topic='t48' WHERE note_id='n48'; UPDATE memories SET archived=1 WHERE note_id='n1';")?;Ok(())}).unwrap();
    assert!(!lines().contains("一起画了纸灯"));
}

#[tokio::test]
async fn transfer_round_trip_is_scoped_reversible_and_atomic() {
    use super::transfer::parse;
    let f = Fixture::new();
    let store = f.open();
    let today = "2026-12-15";
    let entries = parse(
        CARD,
        "月",
        "# 记忆\n- 我们相识于 2020-01-01。\n1. 用户爱喝乌龙茶。\n用户爱喝乌龙茶。",
        false,
    )
    .await
    .unwrap();
    let preview = store.preview_notes(CARD, entries.clone()).unwrap();
    assert_eq!(preview.skipped, 1);
    let mut invalid = entries.clone();
    invalid[1].importance = 0;
    assert!(store.import_notes(CARD, invalid, today, 1).is_err());
    assert_eq!(store.count_entries(CARD).unwrap(), 0);
    assert_eq!(
        store.import_notes(CARD, entries.clone(), today, 2).unwrap(),
        2
    );
    assert_eq!(store.import_notes(CARD, entries, today, 3).unwrap(), 0);
    let ctx = store.context(CARD, None, 0, today, "在吗").unwrap();
    assert!(ctx.recent_background.join("").contains("我们相识"));
    assert!(!store
        .context("other", None, 0, today, "在吗")
        .unwrap()
        .recent_background
        .join("")
        .contains("我们相识"));
    let data = store.export_notes(CARD, false, today).unwrap();
    let notes = parse(CARD, "月", &data, false).await.unwrap();
    assert_eq!(notes.len(), 2);
    assert!(notes.iter().any(|n| n.date.is_none()));
    let b = store.batches(CARD).unwrap().remove(0);
    let vault = store.vault(CARD, "月", today).unwrap();
    let tea = vault
        .entries
        .iter()
        .find(|n| n.content.contains("乌龙茶"))
        .unwrap();
    store
        .save_note(CARD, Some(&tea.id), "改喝白茶", 3, false, today, 4)
        .unwrap();
    assert_eq!(store.undo_notes("other", &b.id, 5).unwrap(), 0);
    assert_eq!(store.undo_notes(CARD, &b.id, 6).unwrap(), 1);
    assert_eq!(store.export_notes(CARD, true, today).unwrap(), "改喝白茶");
    assert!(store.batches(CARD).unwrap().is_empty());
}

#[tokio::test]
async fn transfer_accepts_lore_not_transcripts_or_directives() {
    use super::transfer::parse;
    for text in [
        r#"[{"role":"user","content":"hi"}]"#,
        r#"{"messages":[]}"#,
        "[[STATE:hello]]",
        "<system>hello",
    ] {
        assert!(parse(CARD, "月", text, false).await.is_err());
    }
    let notes = parse(
        CARD,
        "月",
        r#"{"entries":{"0":{"key":["茶"],"content":"喜欢红茶","disable":true}}}"#,
        false,
    )
    .await
    .unwrap();
    assert!(notes[0].archived);
}

#[tokio::test]
async fn transfer_yields_to_later_grounded_updates() {
    let f = Fixture::new();
    let store = f.open();
    let raw = r#"[{"content":"目前在东京做独立开发。","topic":"工作地点"}]"#;
    let notes = super::transfer::parse(CARD, "月", raw, false)
        .await
        .unwrap();
    store.import_notes(CARD, notes, TODAY, 1).unwrap();
    append(
        &store,
        CHAT,
        CARD,
        exchange(1, "我搬家去大阪做独立开发了。", TODAY),
        11_000,
    );
    let plan = incremental(&store, CHAT, TODAY);
    let old = &plan.topics[0].id;
    let replacement = json!({"kind":"fact","user":"u1.1","text":"搬到大阪做独立开发。","topic":"工作地点","new_value":"大阪","replaces":old,"importance":4});
    batch(&store, &plan, json!([replacement]), json!([]));
    let export = store.export_notes(CARD, true, TODAY).unwrap();
    assert!(
        export.contains("大阪") && !export.contains("东京"),
        "{export}"
    );
}

#[tokio::test]
async fn transfer_large_batch_keeps_context_bounded() {
    let f = Fixture::new();
    let store = f.open();
    let source = (0..10_000)
        .map(|i| format!("用户喜欢看第{i}册风景画册"))
        .collect::<Vec<_>>()
        .join("\n");
    let notes = super::transfer::parse(CARD, "月", &source, false)
        .await
        .unwrap();
    assert_eq!(store.import_notes(CARD, notes, TODAY, 5).unwrap(), 10_000);
    let context = store
        .context(CARD, None, 0, TODAY, "还记得我喜欢的风景画册吗")
        .unwrap();
    assert!(!context.observations.is_empty());
    assert!(context.observations.len() <= MAX_RECALL);
    assert!(context.recent_background.is_empty());
    let batch = &store.batches(CARD).unwrap()[0];
    assert_eq!(store.undo_notes(CARD, &batch.id, 8).unwrap(), 10_000);
    assert_eq!(store.count_entries(CARD).unwrap(), 0);
}

#[test]
fn role_embellishment_is_not_evidence_about_the_user() {
    let f = Fixture::new();
    let store = f.open();
    let mut messages = transcript(1, "我们在白沙湾一起捡过贝壳。", "贝壳都堆在蓝鲸号柜台后面。", TODAY);
    messages.extend(transcript(2, "我爱看海。", "我们一起在蓝鲸号听过海浪。", TODAY));
    messages.extend(exchange(3, "蓝鲸号的海浪很轻。", TODAY));
    append(&store, CHAT, CARD, messages, 100_000);
    let plan = incremental(&store, CHAT, TODAY);
    let result = plan.input().validate(&json!({"entries":[
        {"kind":"shared","user":"u1.1","role":"a2.1","topic":"白沙湾捡贝壳","importance":5,"phase":"bond","entities":["白沙湾","蓝鲸号"]},
        {"kind":"fact","user":"u1.1","topic":"贝壳","text":"贝壳放在蓝鲸号柜台。","importance":4},
        {"kind":"shared","user":"u5.1","role":"a4.1","topic":"听海浪","importance":5},
        {"kind":"self_event","role":"a4.1","topic":"听海浪","text":"在蓝鲸号听过海浪。","importance":4}
    ]}).to_string()).unwrap();
    assert_eq!(result.notes.len(), 1, "{:?}", result.notes);
    assert_eq!(result.notes[0].entities, ["白沙湾"]);
    store.commit_observation(&plan, result, now_ms(), None).unwrap();
    let portrait = store.portrait(CARD, TODAY, false, true).unwrap().unwrap();
    let call = portrait.call().data.to_string();
    assert!(call.contains("贝壳") && !call.contains("柜台"));
    let check = |text| portrait.validate(&json!({"refs":[portrait.notes[0].id],"impression":text}).to_string());
    assert!(check("想到白沙湾的贝壳就开心。").is_ok());
    assert!(check("想起我们把贝壳堆在蓝鲸号的柜台。").is_err());
    let ctx = store.context(CARD, Some(CHAT), 0, TODAY, "捡过贝壳吗").unwrap();
    assert!(!ctx.recent_background.join("").contains("柜台"));
    assert!(!ctx.observations.join("").contains("柜台"));
}

#[tokio::test]
async fn mentions_are_not_relationships() {
    let raw = "我们公司今天搬家了。\n他们两人是恋人。\n如果我们在一起就好了。\n我们不是夫妻。";
    let notes = super::transfer::parse(CARD, "月", raw, false).await.unwrap();
    assert!(notes.iter().all(|n| n.phase.is_empty() && n.importance == 3));
    let shared = super::transfer::parse(CARD, "月", "我们一起看了部不太好看的电影。", false).await.unwrap();
    assert_eq!(shared[0].phase, "bond");
}
