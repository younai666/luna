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

mod benchmark_suite;
mod consolidation;
mod dream;
mod ecosystem;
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
            reply_to_message_id: None,
            call_id: None,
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
use crate::chat_time::SignedDuration as TimeDelta;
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
                bubbles: None,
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

mod context;
mod continuity;
mod evidence;
mod history;
mod lifecycle;
mod observation;
mod retrieval;
mod transfer;
mod v27;
