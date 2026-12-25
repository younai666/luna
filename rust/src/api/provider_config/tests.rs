use std::fs;
use std::time::Duration;
use serde_json::Value;
use zeroize::Zeroizing;
use crate::atomic_file;

use super::*;
use super::storage::{CONFIG_SUBDIR, CardModels, PersistedState, STATE_FILE_NAME, STATE_TEST_LOCK, STORAGE_DIR, sanitize_persisted_state, state_mutex, storage_dir_clone};
use super::http::{MAX_RESPONSE_BYTES, apply_reqwest_auth_headers, block_on_http, provider_http_client, redact_secret, send_json_request, send_status_only, upstream_status_message};
use super::models::{memory_context_threshold, merge_and_persist_fetched_models, parse_models_response, text_request_config};
use super::vault::{image_secret_for, key_pool, mask_secret_preview_internal, text_probe_secret};
use super::character::{
    PERSONA_WRITER_SYSTEM_PROMPT, QUICK_CARD_WRITER_SYSTEM_PROMPT, SCENE_WRITER_SYSTEM_PROMPT,
    active_card_ref, active_character_card_snapshot, character_reply_context,
    compile_character_system_prompt, compose_role_system_prompt_with,
    persona_writer_user_prompt, quick_card_writer_user_prompt, parse_quick_persona_json,
    sanitize_character_card, scene_writer_user_prompt,
};
use super::image::image_request_config;

#[test]
fn older_profile_json_leaves_gender_unset() {
    let mut state: PersistedState = serde_json::from_str(r#"{"user_nickname":"白茶"}"#).unwrap();
    assert_eq!(state.user_nickname, "白茶");
    assert!(state.user_gender.is_empty());
    assert!(serde_json::to_value(&state).unwrap().get("user_gender").is_none());

    state.user_gender = "其他".into();
    sanitize_persisted_state(&mut state);
    assert!(state.user_gender.is_empty());
}

#[test]
fn identity_prompt_includes_only_the_configured_fields() {
    for (nickname, gender, expected) in [
        ("", "", ""),
        ("", "男", "\n\n<user_identity>用户性别：男</user_identity>"),
        ("", "女", "\n\n<user_identity>用户性别：女</user_identity>"),
        (
            "白茶",
            "",
            "\n\n<user_identity>用户昵称（资料）：\"白茶\"</user_identity>",
        ),
        (
            "白茶",
            "女",
            "\n\n<user_identity>用户昵称（资料）：\"白茶\"\n用户性别：女</user_identity>",
        ),
        (
            "<资料>",
            "",
            "\n\n<user_identity>用户昵称（资料）：\"\\u003c资料\\u003e\"</user_identity>",
        ),
    ] {
        let mut system = "原始前缀".to_owned();
        append_user_identity_fields(&mut system, nickname, gender);
        assert_eq!(system, format!("原始前缀{expected}"));
    }
}

#[test]
fn group_api_commits_in_plan_order_and_cancels_an_in_flight_old_reply() {
    let _lock = STATE_TEST_LOCK.lock().unwrap();
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(assert_group_api_commit_order());
}

async fn assert_group_api_commit_order() {
    use crate::api::group_chat::*;
    use crate::memory::Store;
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;

    let old_dir = storage_dir_clone();
    let old_state = state_mutex().lock().unwrap().clone();
    let old_keys = std::mem::take(&mut *key_pool(false).lock().unwrap());
    let root = std::env::temp_dir().join(crate::background_inbox::unique_id("group_provider_test"));
    init_storage(root.to_string_lossy().into_owned()).unwrap();
    assert!(get_user_nickname().is_empty());
    assert!(get_user_gender().is_empty());
    assert_eq!(set_user_nickname(" 白茶 ".into()).unwrap(), "白茶");
    assert_eq!(set_user_gender("男".into()).unwrap(), "男");
    assert_eq!(set_user_gender(String::new()).unwrap(), "");
    assert_eq!(set_user_gender("女".into()).unwrap(), "女");
    assert!(set_user_gender("其他".into()).is_err());
    let stored: Value = serde_json::from_slice(&fs::read(root.join(CONFIG_SUBDIR).join(STATE_FILE_NAME)).unwrap()).unwrap();
    assert_eq!(stored["user_nickname"], "白茶");
    assert_eq!(stored["user_gender"], "女");
    init_storage(root.to_string_lossy().into_owned()).unwrap();
    assert_eq!(get_user_gender(), "女");

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let (pending, pending_call) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        let mut payloads: Vec<Value> = Vec::new();
        let responses = [
            r#"{"mode":"respond","speakers":[{"n":1},{"n":2,"after":1}]}"#,
            "前一位先回了",
            "[[QREF:1]]后一位接梗",
            "",
        ];
        for (index, content) in responses.into_iter().enumerate() {
            let (socket, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(socket);
            let mut length = 0;
            loop {
                let mut line = String::new();
                assert_ne!(reader.read_line(&mut line).await.unwrap(), 0);
                if line == "\r\n" { break; }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
            }
            let mut bytes = vec![0; length];
            reader.read_exact(&mut bytes).await.unwrap();
            payloads.push(serde_json::from_slice(&bytes).unwrap());
            if index == 3 {
                pending.send(()).unwrap();
                // The client drops the connection when the next user turn wins.
                let mut extra = Vec::new();
                reader.read_to_end(&mut extra).await.unwrap();
                return payloads;
            }
            let body = serde_json::json!({"choices":[{"message":{"content":content}}]}).to_string();
            let wire = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            reader.get_mut().write_all(wire.as_bytes()).await.unwrap();
        }
        payloads
    });
    let primary = default_character_card_id();
    let second = "card_group_runner".to_owned();
    let no_key = "card_group_no_key".to_owned();
    set_runtime_model_keys(false, vec!["local-only".into()], vec!["synthetic-local-key".into()], None);
    for (id, name) in [(&second, "小楼"), (&no_key, "没有模型的角色")] {
        save_character_card(CharacterCardDto {
            id: id.clone(), name: name.into(), is_default: false, ..CharacterCardDto::default()
        }, false).unwrap();
    }
    for card in [&primary, &second, &no_key] {
        save_provider_config(ApiProtocol::OpenAiCompatible, base.clone(), "fixture-text".into(), vec![],
            16_384, 8_000, ReasoningEffort::Low, Some(card.clone()),
            if card == &no_key { None } else { Some("local-only".into()) },
        ).unwrap();
    }
    let member = |id: &String| GroupMemberInput {
        card_id: id.clone(), nickname: format!("群内{id}"), role_summary: String::new(),
    };
    assert!(create_chat_group("只有一人".into(), String::new(), vec![member(&primary)]).is_err());
    let group = create_chat_group("群聊验收".into(), "周五出发".into(), vec![member(&primary), member(&second)]).unwrap().group.group_id;
    assert_eq!(load_chat_group(group.clone()).unwrap().effective_user_name, "白茶");
    assert_eq!(set_group_user_nickname(group.clone(), "小茶".into()).unwrap().effective_user_name, "小茶");
    assert_eq!(add_chat_group_member(group.clone(), member(&no_key)).unwrap().group.member_count, 3);
    assert!(add_chat_group_member(group.clone(), member(&no_key)).is_err());
    assert!(remove_chat_group_member(group.clone(), no_key.clone()).unwrap().members.iter().all(|member| member.card_id != no_key));
    add_chat_group_member(group.clone(), member(&no_key)).unwrap();
    assert_eq!(update_chat_group(group.clone(), "群聊 A".into(), "周五出发".into()).unwrap().group.name, "群聊 A");
    assert_eq!(list_chat_groups().unwrap().len(), 1);

    let utc_hour = (crate::memory::now_ms().div_euclid(3_600_000).rem_euclid(24)) as i32;
    // Noon starts the weekday busy slot; this fixture needs two available speakers.
    let daytime_offset = (11 - utc_hour) * 60;
    let input = |id: &str, content: &str, mentions: Vec<String>| GroupUserMessageInput {
        message_id: id.into(), sender_name: "我".into(), content: content.into(), mentioned_card_ids: mentions,
        is_mention_all: false, sticker: None, photo_count: 0, reply_to_message_id: None, local_offset_minutes: daytime_offset,
    };
    let first = plan_group_turn(group.clone(), input("hello", "救命这也太离谱了！", vec![])).await.unwrap();
    assert_eq!(load_active_group_plan(group.clone()).unwrap().as_ref(), Some(&first));
    assert_eq!(first.speakers.len(), 2);
    assert!(first.speakers.iter().all(|member| member.card_id != no_key));
    assert_eq!(first.speakers[1].after_card_id.as_ref(), Some(&first.speakers[0].card_id));
    let earlier = first.speakers[0].card_id.clone();
    let later = first.speakers[1].card_id.clone();
    async fn run_group_reply(
        group_id: String,
        turn_id: String,
        card_id: String,
    ) -> GroupReplyResultDto {
        let prepared = prepare_group_reply(
            group_id.clone(),
            turn_id.clone(),
            card_id.clone(),
            vec![],
            crate::request_tasks::start(),
        )
        .await
        .unwrap();
        let mut result = GroupReplyResultDto {
            status: prepared.status,
            messages: Vec::new(),
            reaction_message: None,
            observer_reactions: Vec::new(),
        };
        if prepared.completed {
            result.messages = prepared.messages;
            return result;
        }
        if matches!(
            prepared.status,
            GroupReplyStatus::Superseded | GroupReplyStatus::Waiting | GroupReplyStatus::Failed
        ) {
            return result;
        }
        for index in prepared.next_message_index..prepared.messages.len().max(1) as u32 {
            let item = deliver_group_reply(
                group_id.clone(),
                turn_id.clone(),
                card_id.clone(),
                index,
                false,
                false,
                crate::request_tasks::start(),
            )
            .await
            .unwrap();
            result.status = item.status;
            result.messages.extend(item.messages);
            result.reaction_message = item.reaction_message.or(result.reaction_message);
            result.observer_reactions.extend(item.observer_reactions);
            if matches!(
                item.status,
                GroupReplyStatus::Superseded | GroupReplyStatus::Waiting
            ) {
                break;
            }
        }
        if result.status == GroupReplyStatus::Sent {
            if let Some(reaction) = prepared.pending_reaction {
                result.reaction_message = apply_group_reaction(
                    group_id,
                    turn_id,
                    reaction,
                    crate::request_tasks::start(),
                )
                .unwrap();
            }
        }
        result
    }
    assert_eq!(run_group_reply(group.clone(), first.turn_id.clone(), later.clone())
        .await.status, GroupReplyStatus::Waiting);
    let one = run_group_reply(group.clone(), first.turn_id.clone(), earlier.clone()).await;
    assert_eq!(one.status, GroupReplyStatus::Sent);
    assert_eq!(plan_group_turn(group.clone(), input("hello", "重试", vec![])).await.unwrap(), first);
    let replay = run_group_reply(group.clone(), first.turn_id.clone(), earlier).await;
    assert_eq!(replay, one);
    let two = run_group_reply(group.clone(), first.turn_id.clone(), later).await;
    assert_eq!(two.messages[0].reply_to_message_id.as_deref(), Some(one.messages[0].message_id.as_str()));
    let history = list_group_messages(group.clone(), None, 80).unwrap();
    assert_eq!(history.len(), 3);

    let waiting = plan_group_turn(group.clone(), input("in_flight", "这句话问你", vec![primary.clone()])).await.unwrap();
    let old = tokio::spawn(run_group_reply(group.clone(), waiting.turn_id, primary.clone()));
    tokio::time::timeout(Duration::from_secs(2), pending_call).await.unwrap().unwrap();
    let next = plan_group_turn(group.clone(), input("new", "这句才是问题", vec![primary])).await.unwrap();
    assert_eq!(next.speakers.len(), 1);
    assert_eq!(tokio::time::timeout(Duration::from_secs(2), old).await.unwrap().unwrap().status, GroupReplyStatus::Superseded);
    let wires = tokio::time::timeout(Duration::from_secs(2), server).await.unwrap().unwrap();
    assert_eq!(wires[0]["max_tokens"], 1024);
    assert_eq!(wires[0]["reasoning_effort"], "none");
    assert_eq!(wires[0]["enable_thinking"], false);
    assert_eq!(wires[1]["reasoning_effort"], "low");
    let system = wires[1]["messages"][0]["content"].as_str().unwrap();
    assert!(system.contains("<user_identity>用户昵称（资料）：\"白茶\"\n用户性别：女</user_identity>"));
    assert!(!system.contains("小茶"));
    let linked = wires[2]["messages"].as_array().unwrap().last().unwrap()["content"].to_string();
    assert!(linked.contains("前一位先回了") && linked.contains("LUNA_CONTEXT"));
    assert!(linked.contains("小茶"));
    assert_eq!(list_group_messages(group.clone(), None, 80).unwrap().len(), 5);
    let sqlite = Store::current().unwrap();
    sqlite.read_with(|db| {
        let counts: (u32, u32, u32) = db.query_row(
            "SELECT (SELECT count(*) FROM character_live_states),
                    (SELECT count(*) FROM character_daily_plans),
                    (SELECT count(*) FROM conversations)", [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        )?;
        assert_eq!(counts, (0, 0, 0));
        Ok(())
    }).unwrap();
    delete_character_card(second.clone()).unwrap();
    assert_eq!(load_chat_group(group.clone()).unwrap().members.len(), 2);
    assert!(list_group_messages(group.clone(), None, 80).unwrap().iter()
        .any(|message| message.sender_card_id.as_ref() == Some(&second)));
    let mut additions = vec![];
    for (id, name) in [("join_a", "阿泽"), ("join_b", "墨墨")] {
        let library = save_character_card(CharacterCardDto { id: id.into(), name: name.into(), ..CharacterCardDto::default() }, false).unwrap();
        let card = library.cards.iter().find(|card| card.id == id).unwrap();
        additions.push(GroupMemberInput { card_id: card.id.clone(), nickname: String::new(), role_summary: String::new() });
    }
    let invitation = add_chat_group_members_with_event(group.clone(), additions, 540).unwrap();
    let event = invitation.event.unwrap();
    assert_eq!(event.content, "小茶邀请“阿泽”、“墨墨”加入了群聊");
    assert_eq!(load_pending_group_trigger(group.clone()).unwrap().unwrap().message_id, event.message_id);
    let left = remove_chat_group_members_with_event(group.clone(), vec!["join_a".into(), "join_b".into()], 540).unwrap();
    assert_eq!(left.details.members.len(), 2);
    assert_eq!(left.event.unwrap().content, "“阿泽”、“墨墨”离开了群聊");
    delete_chat_group(group).unwrap();

    *state_mutex().lock().unwrap() = old_state;
    *STORAGE_DIR.lock().unwrap() = old_dir;
    *key_pool(false).lock().unwrap() = old_keys;
    let _ = fs::remove_dir_all(root);
}

#[test]
fn scene_writer_distinguishes_a_draft_from_an_alternative() {
    let mut request = SceneDraftRequestDto {
        card_id: None,
        name: String::new(),
        description: String::new(),
        character_setting: String::new(),
        relationship_baseline: String::new(),
        chat_style: String::new(),
        current_scene: String::new(),
        user_hint: String::new(),
        previous_scene: None,
    };
    let fresh = scene_writer_user_prompt(&request);
    assert!(fresh.contains("从零构思"));
    for preset in ["伴侣", "深夜陪伴", "咖啡馆", "便利店", "工作室", "散步路线"] {
        assert!(!fresh.contains(preset) && !SCENE_WRITER_SYSTEM_PROMPT.contains(preset));
    }
    assert!(SCENE_WRITER_SYSTEM_PROMPT.contains("单一瞬间"));
    assert!(SCENE_WRITER_SYSTEM_PROMPT.contains("仅输出可直接保存的场景正文"));
    assert!(SCENE_WRITER_SYSTEM_PROMPT.contains("2～3 个具体的生活切面"));
    assert!(!SCENE_WRITER_SYSTEM_PROMPT.contains("用户"));
    assert!(!SCENE_WRITER_SYSTEM_PROMPT.contains("小标题或要点清晰分块"));

    request.character_setting = "海图修复师".into();
    request.relationship_baseline = "刚开始通信，彼此还在摸索节奏".into();
    request.current_scene = "釜山港的阁楼".into();
    let revision = scene_writer_user_prompt(&request);
    assert!(revision.contains("在这份底稿上") && revision.contains("釜山港的阁楼"));
    assert!(revision.contains("私聊关系起点（仅供核对设定，避免冲突）\n刚开始通信，彼此还在摸索节奏"));

    request.current_scene.clear();
    request.previous_scene = Some("旧船坞的吊床".into());
    let alternative = scene_writer_user_prompt(&request);
    assert!(alternative.contains("重新构思") && alternative.contains("旧船坞的吊床"));
    assert!(alternative.contains("海图修复师") && !alternative.contains("釜山港"));

    request.current_scene = "在山里校准仪器".into();
    request.user_hint = "保留铜罗盘".into();
    let edited = scene_writer_user_prompt(&request);
    assert!(edited.contains("在山里校准仪器") && edited.contains("保留铜罗盘"));
    assert!(edited.contains("补充要求：保留铜罗盘"));
    assert!(!edited.contains("旧船坞"));
}

fn persona_draft_request() -> PersonaDraftRequestDto {
    PersonaDraftRequestDto {
        card_id: None,
        name: "闻溪".into(),
        description: "海图修复师".into(),
        current_persona: String::new(),
        relationship_baseline: String::new(),
        scene: "住在旧船坞旁".into(),
        chat_style: "说话很轻，喜欢把话说完".into(),
        user_hint: "加上修图时的习惯".into(),
        previous_persona: None,
    }
}

#[test]
fn persona_writer_places_a_long_scene_after_the_draft_as_reference() {
    let mut request = persona_draft_request();
    request.current_persona = "你叫闻溪，替旧友修复破损的海图。".into();
    request.relationship_baseline = "偶尔寄信来往，熟了才爱互相打趣。".into();
    request.scene = "傍晚回到蓝窗阁楼，沿石阶走到东堤，听见六码头的汽笛后才吃晚饭。\n".repeat(36);

    let prompt = persona_writer_user_prompt(&request);
    let (primary, reference) = prompt
        .split_once("\n\n角色卡场景（仅供核对设定，避免冲突）\n")
        .unwrap();
    assert!(primary.starts_with("以核心人设底稿为主干"));
    assert!(primary.contains(&request.current_persona));
    assert!(primary.contains("私聊关系起点（仅供核对设定，避免冲突）\n偶尔寄信来往，熟了才爱互相打趣。"));
    assert!(!primary.contains("蓝窗阁楼"));
    assert_eq!(reference, request.scene.trim());
    assert!(PERSONA_WRITER_SYSTEM_PROMPT.contains("关系起点与生活场景已单独存放"));
    assert!(PERSONA_WRITER_SYSTEM_PROMPT.contains("核心人设不复述或扩写居住环境、地点细节、作息安排或详细关系条规"));
}

#[test]
fn persona_writer_polishes_the_second_person_draft_in_its_original_voice() {
    let mut request = persona_draft_request();
    request.current_persona = "你叫闻溪，是旧友。只有对方先开口，你才会过问私事。".into();

    let prompt = persona_writer_user_prompt(&request);
    assert!(prompt.contains(&format!("核心人设底稿\n{}", request.current_persona)));
    assert!(prompt.contains("逐条保留原有核心设定、关系与边界，全文沿用底稿人称"));
    assert!(prompt.contains("打磨语言并充实细节"));
    assert!(!prompt.contains("从零构思"));
    assert!(PERSONA_WRITER_SYSTEM_PROMPT.contains("沿用底稿人称"));
    assert!(PERSONA_WRITER_SYSTEM_PROMPT.contains("沿用填写的角色名称"));
    assert!(PERSONA_WRITER_SYSTEM_PROMPT.contains("150～350 字"));
    assert!(PERSONA_WRITER_SYSTEM_PROMPT.contains("2～3 个具体的生活切面"));
    assert!(PERSONA_WRITER_SYSTEM_PROMPT.contains("不要堆砌性格形容词"));
    assert!(PERSONA_WRITER_SYSTEM_PROMPT.contains("不要分条凑清单"));
    assert!(!PERSONA_WRITER_SYSTEM_PROMPT.contains("用户"));
    assert!(PERSONA_WRITER_SYSTEM_PROMPT.contains("仅输出可直接保存的核心人设内容"));
}

#[test]
fn persona_writer_alternative_with_a_draft_only_changes_the_expression() {
    let mut request = persona_draft_request();
    request.current_persona = "你叫闻溪，是旧友。只有对方先开口，你才会过问私事。".into();
    let previous_opening = "我是闻溪，对对方的事总想问个明白。";
    let previous_body = "我在故事里还有一只银铃。".repeat(16);
    request.previous_persona = Some(format!("{previous_opening}{previous_body}"));

    let alternative = persona_writer_user_prompt(&request);
    assert!(alternative.starts_with("以核心人设底稿为主干"));
    assert!(alternative.contains("逐条保留原有核心设定、关系与边界，全文沿用底稿人称"));
    assert!(alternative.contains("用不同于上一版的开头、行文顺序和句式来润色原稿"));
    assert!(alternative.contains(&format!(
        "核心人设底稿\n{}\n\n上一版开头（仅供对照行文）\n{previous_opening}",
        request.current_persona
    )));
    assert!(!alternative.contains(&previous_body));
    assert!(alternative.contains(&request.user_hint));
    for conflicting in ["从零构思", "换一个切入点", "重新构思"] {
        assert!(!alternative.contains(conflicting));
    }
}

#[test]
fn persona_writer_starts_from_scratch_without_a_draft() {
    let mut request = persona_draft_request();
    let fresh = persona_writer_user_prompt(&request);
    assert!(fresh.starts_with("从零构思一份精炼且留白充足的核心人设素描。"));
    for section in [
        "角色名称：闻溪",
        "角色简介：海图修复师",
        "角色卡场景（仅供核对设定，避免冲突）\n住在旧船坞旁",
        "对话风格：说话很轻，喜欢把话说完",
        "补充要求：加上修图时的习惯",
    ] {
        assert!(fresh.contains(section));
    }
    assert!(fresh.contains("全文用第二人称“你”描述角色，提到互动对象时用“对方”"));
    assert!(!fresh.contains("用户"));
    assert!(PERSONA_WRITER_SYSTEM_PROMPT.contains("全程用第二人称“你”直接描述角色"));
    assert!(PERSONA_WRITER_SYSTEM_PROMPT.contains("提到互动对象时用“对方”"));
    request.previous_persona = Some("闻溪的上一版以职业开篇。".into());
    let alternative = persona_writer_user_prompt(&request);
    assert!(alternative.starts_with("从零构思一份精炼且留白充足的核心人设素描，全文用第二人称“你”描述角色、提到互动对象时用“对方”，换一个切入点"));
    assert!(alternative.contains("上一版人设\n闻溪的上一版以职业开篇。"));
    assert!(!alternative.contains("核心人设底稿"));
}

#[test]
fn quick_card_writer_prompt_and_json_parsing_work_cleanly() {
    assert!(!QUICK_CARD_WRITER_SYSTEM_PROMPT.contains("用户"));
    assert!(QUICK_CARD_WRITER_SYSTEM_PROMPT.contains("2～3 句角色平时随口会说的自然短句"));
    let req = QuickPersonaDraftRequestDto {
        card_id: None,
        name: "南风".into(),
        idea_hint: "喜欢修旧磁带的夜市摊主".into(),
        previous_summary: Some("上一版是个怕冷的旧书店老板".into()),
    };
    let prompt = quick_card_writer_user_prompt(&req);
    assert!(prompt.contains("角色名称：南风"));
    assert!(prompt.contains("灵感方向：喜欢修旧磁带的夜市摊主"));
    assert!(prompt.contains("上一版是个怕冷的旧书店老板"));

    let raw = format!(
        "<think>草稿思考</think>\n```json\n{}\n```",
        serde_json::json!({
            "description": "夜市里边听歌边修旧磁带的老板",
            "character_setting": "你是南风，白天爱去二手市场淘坏掉的随身听，晚上守着小摊。",
            "relationship_baseline": "刚熟起来，聊天松弛不客套，会随相处慢慢变熟。",
            "scene": "雨天常提早收摊，晴天会坐到十一点。",
            "chat_style": "短句随性。\n“这盘带子有点走音，听着倒挺舒服。”"
        })
    );
    let parsed = parse_quick_persona_json(&raw).unwrap();
    assert!(parsed.ok);
    assert_eq!(parsed.description, "夜市里边听歌边修旧磁带的老板");
    assert!(parsed.character_setting.contains("南风"));
    assert!(parsed.relationship_baseline.contains("刚熟起来"));
    assert!(parsed.scene.contains("雨天"));
    assert!(parsed.chat_style.contains("走音"));

    assert!(parse_quick_persona_json("not json").is_none());
    assert!(parse_quick_persona_json(r#"{"description":"","character_setting":""}"#).is_none());

    let huge = format!(
        r#"{{"description":"简介","character_setting":"人设","relationship_baseline":"{}"}}"#,
        "长".repeat(9_000)
    );
    let truncated_rel = parse_quick_persona_json(&huge)
        .unwrap()
        .relationship_baseline;
    assert_eq!(truncated_rel.chars().count(), 8 * 1024 + 1);
    assert!(truncated_rel.ends_with('…'));
}

#[tokio::test]
async fn cancelled_quick_writer_never_starts_provider_request() {
    let id = crate::request_tasks::start();
    crate::request_tasks::cancel(id);
    let req = QuickPersonaDraftRequestDto {
        card_id: None,
        name: "闻溪".into(),
        idea_hint: "爱听雨声的木工".into(),
        previous_summary: None,
    };
    let result = generate_quick_character_draft(req, None, Some(id)).await;
    assert!(!result.ok);
    assert!(result.character_setting.is_empty());
    assert_eq!(result.error_message, "请求已取消");
}

#[tokio::test]
async fn cancelled_persona_writer_never_starts_provider_request() {
    let id = crate::request_tasks::start();
    crate::request_tasks::cancel(id);
    let result = generate_character_persona_draft(persona_draft_request(), None, Some(id)).await;
    assert!(!result.ok);
    assert!(result.persona_text.is_empty());
    assert_eq!(result.error_message, "请求已取消");
}

#[test]
fn role_prompt_options_isolate_private_relationship_by_scene() {
    let mut card = CharacterCardDto::default();
    card.name = "林屿".into();
    card.description = "修旧相机的人".into();
    card.character_setting = "你是林屿，习惯随身带胶片机。".into();
    card.relationship_baseline = "刚认识，熟了才互开玩笑；私密约定只限二人。".into();
    card.scene = "白天在暗房，傍晚去河堤散步。".into();
    card.chat_style = "语气温和简短。".into();
    card.advanced_prompt = "保持口语化。".into();

    // Private contexts: DM, Call, Proactive.
    let dm = compose_role_system_prompt_with(
        &card,
        RolePromptOptions {
            include_user_identity: false,
            include_private_relationship: true,
        },
        "私聊协议",
    );
    let name_pos = dm.find("<name>林屿</name>").unwrap();
    let profile_pos = dm.find("<profile>修旧相机的人</profile>").unwrap();
    let persona_pos = dm.find("<persona>你是林屿，习惯随身带胶片机。</persona>").unwrap();
    let rel_pos = dm
        .find("<relationship_start>刚认识，熟了才互开玩笑；私密约定只限二人。</relationship_start>")
        .unwrap();
    let scene_pos = dm.find("<scene>白天在暗房，傍晚去河堤散步。</scene>").unwrap();
    let style_pos = dm.find("<chat_style>语气温和简短。</chat_style>").unwrap();
    let rules_pos = dm.find("<custom_rules>").unwrap();
    assert!(name_pos < profile_pos);
    assert!(profile_pos < persona_pos);
    assert!(persona_pos < rel_pos);
    assert!(rel_pos < scene_pos);
    assert!(scene_pos < style_pos);
    assert!(style_pos < rules_pos);

    // Public/shared contexts: Group, Moments, and backward-compatible wrapper.
    let public_prompt = compose_role_system_prompt_with(
        &card,
        RolePromptOptions {
            include_user_identity: false,
            include_private_relationship: false,
        },
        "群聊或朋友圈协议",
    );
    let compat = compose_role_system_prompt(&card, false, "兼容协议");
    for prompt in [public_prompt, compat] {
        assert!(!prompt.contains("<relationship_start>"));
        assert!(!prompt.contains("私密约定只限二人"));
        assert!(prompt.contains("<persona>你是林屿，习惯随身带胶片机。</persona>"));
        assert!(prompt.contains("<scene>白天在暗房，傍晚去河堤散步。</scene>"));
    }

    // Empty/whitespace baseline omits tag even when enabled.
    card.relationship_baseline = "   ".into();
    let empty_rel = compose_role_system_prompt_with(
        &card,
        RolePromptOptions {
            include_user_identity: false,
            include_private_relationship: true,
        },
        "",
    );
    assert!(!empty_rel.contains("<relationship_start>"));

    // Sanitization trims and truncates relationship_baseline at 8192 chars (+ ellipsis).
    card.relationship_baseline = format!("  {}  ", "界".repeat(9_000));
    let sanitized = sanitize_character_card(card);
    assert_eq!(sanitized.relationship_baseline.chars().count(), 8 * 1024 + 1);
    assert!(sanitized.relationship_baseline.ends_with('…'));
}

#[test]
fn legacy_state_json_without_relationship_baseline_deserializes_cleanly() {
    let legacy = r#"{
        "protocol": "OpenAiCompatible",
        "base_url": "https://api.openai.com/v1",
        "primary_model": "gpt-4o",
        "active_character_id": "legacy_luna",
        "character_cards": [
            {
                "id": "legacy_luna",
                "name": "Luna",
                "description": "旧版简介",
                "character_setting": "旧版人设",
                "opening_statement": "旧版开场白",
                "chat_style": "旧版口吻",
                "advanced_prompt": "",
                "marks": "",
                "avatar_path": "",
                "is_default": true,
                "scene": "旧版场景"
            }
        ]
    }"#;
    let mut state: PersistedState = serde_json::from_str(legacy).unwrap();
    sanitize_persisted_state(&mut state);
    assert_eq!(state.character_cards.len(), 1);
    assert_eq!(state.character_cards[0].relationship_baseline, "");
    assert_eq!(state.character_cards[0].opening_statement, "旧版开场白");

    let fresh = PersistedState::default();
    let default_card = active_card_ref(&fresh);
    assert!(!default_card.relationship_baseline.is_empty());
    assert!(!default_card.character_setting.contains("用户"));
    assert!(!default_card.relationship_baseline.contains("用户"));
}

#[test]
fn character_prompt_anchors_speakers_in_both_formats() {
    let state = PersistedState::default();
    let mut card = active_card_ref(&state).clone();
    card.description = "  <char> 对 <user> 说 <3 & 晚安\n第二行  ".into();
    card.scene = "  ".into();
    card.advanced_prompt = "兜底规则：永远用轻松语气。".into();
    for chat_format in [true, false] {
        let prompt = compile_character_system_prompt(&card, chat_format);
        assert!(prompt.starts_with("<character_card>\n<name>"));
        assert!(prompt.contains(&format!("<profile>{}</profile>", card.description)));
        assert!(!prompt.contains("<scene>"));
        assert!(!prompt.contains("<chat_guidelines>"));
        assert_eq!(prompt.contains(DEFAULT_IMMERSIVE_PROMPT), chat_format);
        assert!(prompt.ends_with("</custom_rules>"));
        let card_end = prompt.find("</character_card>").unwrap();
        let rules_start = prompt.find("<custom_rules>").unwrap();
        assert!(rules_start > card_end);
        if chat_format {
            assert!(prompt.find(DEFAULT_IMMERSIVE_PROMPT).unwrap() < rules_start);
        }
    }
}

#[test]
fn appearance_swatches_migrate_from_saved_colors() {
    let fresh: PersistedState = serde_json::from_str(r#"{"appearance":{}}"#).unwrap();
    assert_eq!(fresh.appearance, AppearanceConfigDto::default());
    assert_eq!(fresh.appearance.preset_id, APPEARANCE_COLOR_CONFIG_ID);
    assert_eq!(fresh.appearance.chat_bg_color, 0xFFF4EBDD);
    assert_eq!(fresh.appearance.settings_bg_color, 0xFFF4EBDD);
    assert_eq!(fresh.appearance.user_bubble_color, 0xFF57388B);
    assert_eq!(fresh.appearance.ai_bubble_color, 0xFF2C2C30);

    let cases: &[(&str, [u32; 4], [u32; 4])] = &[
        (
            "oled_sakura",
            [0xFF000000, 0xFF000000, 0xFF470125, 0xFF381D1A],
            [0xFF000000, 0xFF000000, 0xFF652553, 0xFF353F54],
        ),
        (
            "oled_sakura",
            [0xFF000000, 0xFF000000, 0xFF470125, 0xFF23262E],
            [0xFF000000, 0xFF000000, 0xFF652553, 0xFF353F54],
        ),
        (
            "graphite_silver",
            [0xFF000000, 0xFF000000, 0xFF2F333C, 0xFF23262E],
            [0xFF000000, 0xFF000000, 0xFF3B506E, 0xFF353F54],
        ),
        (
            "midnight_ocean",
            [0xFF0C182B, 0xFF0C182B, 0xFF1D5696, 0xFF1A2B42],
            [0xFF070F1E, 0xFF070F1E, 0xFF22518D, 0xFF263B5A],
        ),
        (
            "violet_dusk",
            [0xFF16102B, 0xFF16102B, 0xFF553294, 0xFF28203B],
            [0xFF110C20, 0xFF110C20, 0xFF57388B, 0xFF3A3058],
        ),
        (
            "warm_cocoa",
            [0xFF1E0F18, 0xFF1E0F18, 0xFF8E2058, 0xFF332724],
            [0xFF170D18, 0xFF170D18, 0xFF793043, 0xFF49324D],
        ),
        (
            "custom",
            [0xFF0C182B, 0xFF0D1F1D, 0xFF1D5696, 0xFF381D1A],
            [0xFF070F1E, 0xFF071714, 0xFF22518D, 0xFF254452],
        ),
        (
            "custom",
            [0xFF12141A, 0xFF12141A, 0xFF14665B, 0xFF1A2F2C],
            [0xFFF4EBDD, 0xFFF4EBDD, 0xFF185C54, 0xFF264239],
        ),
        (
            "custom",
            [0xFF0C1018, 0xFF070F1E, 0xFF652553, 0xFF353F54],
            [0xFFF4EBDD, 0xFF070F1E, 0xFF652553, 0xFF353F54],
        ),
        (
            "custom",
            [0x800C182B, 0xFF081523, 0xFF381D1A, 0xFF23262F],
            [0x800C182B, 0xFF081523, 0xFF381D1A, 0xFF23262F],
        ),
        (
            "midnight_ocean",
            [0xFF070F1E, 0xFF071714, 0xFF22518D, 0xFF263B5A],
            [0xFF070F1E, 0xFF071714, 0xFF22518D, 0xFF263B5A],
        ),
        (
            APPEARANCE_COLOR_CONFIG_ID,
            [0xFF12141A, 0xFF0D1F1D, 0xFF553294, 0xFF28203B],
            [0xFF12141A, 0xFF0D1F1D, 0xFF553294, 0xFF28203B],
        ),
    ];
    for &(preset_id, [chat, settings, user, ai], expected) in cases {
        let mut state: PersistedState = serde_json::from_value(serde_json::json!({
            "appearance": {
                "preset_id": preset_id,
                "accent_color": 0xFFC1B3DEu32,
                "chat_bg_color": chat,
                "chat_bg_image_path": "wallpapers/chat.png",
                "settings_bg_color": settings,
                "settings_bg_image_path": "wallpapers/settings.png",
                "user_bubble_color": user,
                "ai_bubble_color": ai,
            }
        }))
        .unwrap();
        let expected = AppearanceConfigDto {
            preset_id: default_preset_id(),
            chat_bg_color: expected[0],
            settings_bg_color: expected[1],
            user_bubble_color: expected[2],
            ai_bubble_color: expected[3],
            ..state.appearance.clone()
        };

        sanitize_persisted_state(&mut state);
        assert_eq!(state.appearance, expected, "{preset_id}: {ai:#010X}");

        let saved = serde_json::to_vec(&state).unwrap();
        let mut reloaded: PersistedState = serde_json::from_slice(&saved).unwrap();
        sanitize_persisted_state(&mut reloaded);
        assert_eq!(reloaded.appearance, expected, "{preset_id}: {ai:#010X}");
    }
}

#[test]
fn retired_immersive_settings_round_trip_without_overriding_the_chat_format() {
    let legacy = serde_json::json!({
        "primary_model": "fixture-main",
        "immersive_by_card": {
            "luna_default": {"enabled":false, "merge_send_enabled":false,
                "char_delay_ms":500, "custom_prompt":"保留旧设置文字", "older_flag":true}
        }
    });
    let mut state: PersistedState = serde_json::from_value(legacy.clone()).unwrap();
    sanitize_persisted_state(&mut state);
    let saved = serde_json::to_value(&state).unwrap();
    assert_eq!(saved["immersive_by_card"], legacy["immersive_by_card"]);
    assert_eq!(saved["primary_model"], "fixture-main");
    let card = active_card_ref(&state);
    let compiled = compile_character_system_prompt(card, true);
    assert!(compiled.contains(DEFAULT_IMMERSIVE_PROMPT));
    assert!(!compiled.contains("保留旧设置文字"));
    assert!(serde_json::from_str::<PersistedState>("{}").is_ok());
    assert!(serde_json::from_str::<PersistedState>(r#"{"immersive_by_card":null}"#).is_ok());
}

#[test]
fn keyless_provider_requests_omit_authentication_but_keep_protocol_headers() {
    let client = provider_http_client().unwrap();
    for protocol in [ApiProtocol::OpenAiCompatible, ApiProtocol::Anthropic, ApiProtocol::Gemini] {
        let endpoint = normalize_and_validate_endpoint(protocol, "http://192.168.1.114:3425/v1".into());
        let request = apply_reqwest_auth_headers(client.get(endpoint.models_endpoint), protocol, "").build().unwrap();
        for header in ["authorization", "x-api-key", "x-goog-api-key"] {
            assert!(!request.headers().contains_key(header));
        }
        assert_eq!(request.headers().contains_key("anthropic-version"), protocol == ApiProtocol::Anthropic);
    }
}

#[test]
fn configured_endpoints_accept_private_http_without_mislabeling_loopback() {
    let protocol = ApiProtocol::OpenAiCompatible;
    for url in ["http://192.168.1.114:3425/v1", "http://10.0.0.2", "http://172.16.1.1",
        "http://100.64.0.1", "http://[fc00::1]", "http://model.lan", "http://mac.local", "http://ollama"] {
        let check = normalize_and_validate_endpoint(protocol, url.into());
        assert!(check.is_valid && !check.is_loopback, "{url}");
        assert!(normalize_and_validate_image_endpoint(ImageApiProtocol::OpenAiImages, url.into()).is_valid);
    }
    for url in ["", "http:ollama", "http:///no-host", "file://host", "http://lan/#frag", "http://a b", "http://host\n"] {
        assert!(!normalize_and_validate_endpoint(protocol, url.into()).is_valid, "{url}");
        assert!(!normalize_and_validate_image_endpoint(ImageApiProtocol::OpenAiImages, url.into()).is_valid);
    }
    for url in ["http://127.0.0.1:8080/v1", "http://[::1]:8080/v1", "http://localhost:8080/v1"] {
        assert!(normalize_and_validate_endpoint(protocol, url.into()).is_loopback, "{url}");
    }
}

#[test]
fn failed_config_commit_leaves_the_previous_state_readable() {
    let _test = STATE_TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let root = std::env::temp_dir().join(format!("luna-failed-config-{}", std::process::id()));
    let folder = root.join(CONFIG_SUBDIR);
    fs::create_dir_all(&folder).unwrap();
    let previous_dir = storage_dir_clone();
    let before = state_mutex().lock().unwrap().clone();
    init_storage(root.to_string_lossy().into_owned()).unwrap();
    let target = folder.join(STATE_FILE_NAME);
    fs::create_dir(&target).unwrap();
    let visible = load_app_settings();
    let edited = AppSettingsDto { haptics_enabled: !visible.haptics_enabled, ..visible.clone() };
    assert!(save_app_settings(edited).is_err());
    assert_eq!(load_app_settings(), visible);
    *STORAGE_DIR.lock().unwrap() = previous_dir;
    *state_mutex().lock().unwrap() = before;
    fs::remove_dir(target).unwrap();
    fs::remove_dir(folder).unwrap();
    fs::remove_dir(root).unwrap();
}

#[test]
fn endpoint_validation_accepts_http_and_rejects_embedded_credentials() {
    let insecure = normalize_and_validate_endpoint(
        ApiProtocol::OpenAiCompatible,
        "http://api.example.com/v1".to_string(),
    );
    assert!(insecure.is_valid);

    let embedded = normalize_and_validate_endpoint(
        ApiProtocol::OpenAiCompatible,
        "https://user:secret@api.example.com/v1".to_string(),
    );
    assert!(!embedded.is_valid);

    let query = normalize_and_validate_endpoint(
        ApiProtocol::Gemini,
        "https://generativelanguage.googleapis.com/v1beta?key=abc".to_string(),
    );
    assert!(!query.is_valid);

    let loopback = normalize_and_validate_endpoint(
        ApiProtocol::OpenAiCompatible,
        "http://127.0.0.1:11434/v1/".to_string(),
    );
    assert!(loopback.is_valid);
    assert!(loopback.is_loopback);
    assert_eq!(loopback.normalized_base_url, "http://127.0.0.1:11434/v1");
    assert_eq!(loopback.models_endpoint, "http://127.0.0.1:11434/v1/models");
    assert_eq!(
        loopback.chat_endpoint,
        "http://127.0.0.1:11434/v1/chat/completions"
    );
}

#[test]
fn endpoint_normalization_strips_leaf_paths_across_protocols() {
    let oai = normalize_and_validate_endpoint(
        ApiProtocol::OpenAiCompatible,
        "https://openrouter.ai/api/v1/chat/completions".to_string(),
    );
    assert!(oai.is_valid);
    assert_eq!(oai.normalized_base_url, "https://openrouter.ai/api/v1");
    assert_eq!(oai.models_endpoint, "https://openrouter.ai/api/v1/models");

    let ant = normalize_and_validate_endpoint(
        ApiProtocol::Anthropic,
        "https://api.anthropic.com".to_string(),
    );
    assert!(ant.is_valid);
    assert_eq!(ant.models_endpoint, "https://api.anthropic.com/v1/models");
    assert_eq!(ant.chat_endpoint, "https://api.anthropic.com/v1/messages");

    let gem = normalize_and_validate_endpoint(
        ApiProtocol::Gemini,
        "https://generativelanguage.googleapis.com/v1beta/models".to_string(),
    );
    assert!(gem.is_valid);
    assert_eq!(
        gem.models_endpoint,
        "https://generativelanguage.googleapis.com/v1beta/models"
    );
}

#[test]
fn migrates_and_isolates_card_models_and_key_bindings() {
    let _lock = STATE_TEST_LOCK.lock().unwrap();
    let previous_state = state_mutex().lock().unwrap().clone();
    let previous_dir = storage_dir_clone();
    let previous_text = std::mem::take(&mut *key_pool(false).lock().unwrap());
    let previous_image = std::mem::take(&mut *key_pool(true).lock().unwrap());
    let root = std::env::temp_dir().join(format!("luna_card_models_{}", std::process::id()));
    let state_path = root.join(CONFIG_SUBDIR).join(STATE_FILE_NAME);
    let default = CharacterCardDto::default();
    let existing = CharacterCardDto {
        id: "old-secondary".into(),
        is_default: false,
        ..default.clone()
    };
    let legacy = serde_json::json!({
        "base_url": "http://127.0.0.1:18101/v1",
        "primary_model": "legacy-text",
        "context_threshold": 12345,
        "image_provider": {
            "base_url": "http://127.0.0.1:18101/v1",
            "primary_model": "legacy-image"
        },
        "character_cards": [default, existing],
        "active_character_id": "old-secondary",
        "immersive_by_card": {"luna_default": {"local": "keep me"}}
    });
    atomic_file::replace(&state_path, &serde_json::to_vec(&legacy).unwrap()).unwrap();
    let storage = root.to_string_lossy().into_owned();
    init_storage(storage.clone()).unwrap();
    let default_id = default_character_card_id();
    let default_scope = Some(default_id.clone());
    set_runtime_model_keys(
        false,
        vec!["legacy-0".into(), "custom-text".into()],
        vec!["synthetic-legacy-text".into(), "synthetic-new-text".into()],
        Some("legacy-0".into()),
    );
    set_runtime_model_keys(
        true,
        vec!["legacy-1".into(), "custom-image".into()],
        vec!["synthetic-legacy-image".into(), "synthetic-new-image".into()],
        Some("legacy-1".into()),
    );
    assert_eq!(load_provider_config(default_scope.clone()).primary_model, "legacy-text");
    assert_eq!(load_image_provider_config(default_scope.clone()).primary_model, "legacy-image");
    assert_eq!(load_model_key_slot(default_id.clone(), false).as_deref(), Some("legacy-0"));
    assert_eq!(load_model_key_slot(default_id.clone(), true).as_deref(), Some("legacy-1"));

    let library = save_character_card(CharacterCardDto {
        id: String::new(),
        ..existing
    }, true).unwrap();
    let card_id = library.active_card_id;
    let scope = Some(card_id.clone());
    assert_eq!(load_provider_config(scope.clone()).primary_model, "legacy-text");
    assert_eq!(load_image_provider_config(scope.clone()).primary_model, "legacy-image");
    assert_eq!(load_model_key_slot(card_id.clone(), true).as_deref(), Some("legacy-1"));
    save_provider_config(ApiProtocol::OpenAiCompatible, "http://127.0.0.1:18102/v1".into(),
        "card-text".into(), vec![], 65536, 40000, ReasoningEffort::Medium, scope.clone(), Some("custom-text".into())).unwrap();
    save_image_provider_config(ImageApiProtocol::OpenAiImages,
        "http://127.0.0.1:18102/v1".into(), "card-image".into(),
        vec![], ImageQuality::Low, scope.clone(), Some("custom-image".into())).unwrap();
    init_storage(storage).unwrap();

    let (text, key) = text_request_config(Some(&card_id), None).unwrap();
    assert_eq!(text.primary_model, "card-text");
    assert_eq!(key.as_str(), "synthetic-new-text");
    let (image, key) = image_request_config(Some(&card_id), None).unwrap();
    assert_eq!(image.primary_model, "card-image");
    assert_eq!(key.as_str(), "synthetic-new-image");
    assert_eq!(memory_context_threshold(&card_id).unwrap(), 40000);
    assert_eq!(memory_context_threshold(&default_id).unwrap(), 12345);
    assert_eq!(text_request_config(Some(&default_id), None).unwrap().1.as_str(), "synthetic-legacy-text");
    assert_eq!(image_request_config(Some(&default_id), None).unwrap().1.as_str(), "synthetic-legacy-image");
    let memory = crate::memory::Store::current().unwrap();
    memory.save_note(&card_id, None, "角色专属记忆", 5, true, "2026-12-04", 1).unwrap();
    memory.save_note(&default_id, None, "默认角色记忆", 5, true, "2026-12-04", 1).unwrap();
    let deleted = delete_character_card(card_id.clone()).unwrap();
    assert_eq!(deleted.active_card_id, default_id);
    assert!(text_request_config(Some(&card_id), None).is_none());
    assert!(image_request_config(Some(&card_id), None).is_none());
    assert_eq!(memory.count_entries(&card_id).unwrap(), 0);
    assert_eq!(memory.count_entries(&default_id).unwrap(), 1);
    assert!(delete_character_card(default_id).is_err());
    let json = fs::read_to_string(&state_path).unwrap();
    assert!(!json.contains("synthetic-"));
    assert!(!json.contains(&card_id));
    assert_eq!(serde_json::from_str::<Value>(&json).unwrap()["immersive_by_card"], legacy["immersive_by_card"]);

    *state_mutex().lock().unwrap() = previous_state;
    *STORAGE_DIR.lock().unwrap() = previous_dir;
    *key_pool(false).lock().unwrap() = previous_text;
    *key_pool(true).lock().unwrap() = previous_image;
    let _ = fs::remove_dir_all(root);
}

#[test]
fn stored_credentials_are_limited_to_their_origin() {
    let _lock = STATE_TEST_LOCK.lock().unwrap();
    let mut state = CardModels {
        base_url: "https://text.example/v1".into(),
        ..CardModels::default()
    };
    state.image_provider.base_url = "https://image.example/v1".into();
    let previous_text = std::mem::take(&mut *key_pool(false).lock().unwrap());
    let previous_image = std::mem::take(&mut *key_pool(true).lock().unwrap());
    set_runtime_model_keys(false, vec!["slot".into()], vec!["text-fixture-key".into()], Some("slot".into()));

    assert!(image_secret_for(&state, &state.image_provider.base_url, None).is_empty());
    assert!(image_secret_for(&state, "https://text.example:8443/v1", None).is_empty());
    assert_eq!(*image_secret_for(&state, "https://text.example:443/images", None), "text-fixture-key");
    let draft = normalize_and_validate_endpoint(ApiProtocol::OpenAiCompatible, "https://image.example/v1".into());
    assert!(text_probe_secret(&state, &draft, None).is_empty());
    assert_eq!(*text_probe_secret(&state, &draft, Some(Zeroizing::new(" draft-fixture-key ".into()))), "draft-fixture-key");

    set_runtime_model_keys(true, vec!["slot".into()], vec!["image-fixture-key".into()], Some("slot".into()));
    assert!(image_secret_for(&state, "https://other.example/v1", None).is_empty());
    assert_eq!(*image_secret_for(&state, &state.image_provider.base_url, None), "image-fixture-key");
    *key_pool(false).lock().unwrap() = previous_text;
    *key_pool(true).lock().unwrap() = previous_image;
}

#[test]
fn an_old_catalog_cannot_restore_an_old_endpoint() {
    let _lock = STATE_TEST_LOCK.lock().unwrap();
    let before = load_provider_config(None);
    let attempted = merge_and_persist_fetched_models(
        None, before.protocol, "https://stale.example/v1", Vec::new(),
    );
    assert!(attempted.is_err());
    assert_eq!(load_provider_config(None), before);
}

#[test]
fn mixed_text_catalog_requires_explicit_selection_and_keeps_it_on_refresh() {
    let _lock = STATE_TEST_LOCK.lock().unwrap();
    let previous = std::mem::take(&mut *state_mutex().lock().unwrap());
    let dir = STORAGE_DIR.lock().unwrap().take();
    let protocol = ApiProtocol::OpenAiCompatible;
    let body = r#"{"data":[{"id":"a-image-only"},{"id":"b-chat"}]}"#;
    let url = serve_once_raw(
        format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes(),
    );
    let draft = fetch_remote_models(protocol, format!("{url}v1"), None, None);
    assert!(draft.ok, "{}", draft.message);
    assert!(draft.primary_model.is_empty());
    assert_eq!(draft.models.len(), 2);

    let saved = load_provider_config(None);
    let refresh = || merge_and_persist_fetched_models(
        None, saved.protocol, &saved.base_url, draft.models.clone(),
    ).unwrap().1;
    assert!(refresh().is_empty());
    assert!(load_provider_config(None).primary_model.is_empty());
    state_mutex().lock().unwrap().default_models.primary_model = "b-chat".into();
    assert_eq!(refresh(), "b-chat");
    assert_eq!(load_provider_config(None).primary_model, "b-chat");
    *state_mutex().lock().unwrap() = previous;
    *STORAGE_DIR.lock().unwrap() = dir;
}

#[test]
fn image_model_lookup_keeps_text_provider_settings() {
    use std::io::{BufRead, Write};
    use std::net::TcpListener;

    let _lock = STATE_TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let before = load_provider_config(None);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        let mut request = std::io::BufReader::new(&stream);
        let mut line = String::new();
        request.read_line(&mut line).unwrap();
        assert!(line.starts_with("GET /v1/models HTTP/"));
        let mut used_image_key = false;
        loop {
            line.clear();
            if request.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                break;
            }
            used_image_key |= line.eq_ignore_ascii_case("Authorization: Bearer image-provider-test\r\n");
        }
        assert!(used_image_key);
        let body = r#"{"data":[{"id":"chat-only"},{"id":"image-model"}]}"#;
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len(),
        )
        .unwrap();
    });

    let result = fetch_image_models(
        ImageApiProtocol::OpenAiImages,
        format!("http://{address}/v1/images/generations"),
        Some("image-provider-test".to_string()),
        None,
    );
    assert!(result.ok, "{}", result.message);
    server.join().unwrap();
    assert!(result.primary_model.is_empty());
    assert_eq!(result.models.len(), 2);
    assert!(result.models.iter().any(|m| m.id == "image-model"));
    let after = load_provider_config(None);
    assert_eq!(after.base_url, before.base_url);
    assert_eq!(after.protocol, before.protocol);
    assert_eq!(after.models, before.models);
}

fn serve_once_raw(response_head_and_body: Vec<u8>) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        use std::io::{Read, Write};
        if let Ok((mut stream, _)) = listener.accept() {
            let mut req = [0u8; 1024];
            let _ = stream.read(&mut req);
            let _ = stream.write_all(&response_head_and_body);
            let _ = stream.flush();
        }
    });
    format!("http://{addr}/")
}

#[test]
fn bounded_json_rejects_a_valid_prefix_when_the_body_exceeds_the_limit() {
    let mut body = String::from("{}");
    body.push_str(&" ".repeat(MAX_RESPONSE_BYTES as usize - body.len()));
    let url_ok = serve_once_raw(
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        )
        .into_bytes(),
    );
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let (_, json_ok) = block_on_http(send_json_request(
        client.get(&url_ok),
        MAX_RESPONSE_BYTES as usize,
        "",
        "响应体积超出 2 MiB 限制",
    ))
    .unwrap();
    assert_eq!(json_ok.unwrap(), serde_json::json!({}));

    body.push(' ');
    let url_too_big = serve_once_raw(
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        )
        .into_bytes(),
    );
    let (_, json_err) = block_on_http(send_json_request(
        client.get(&url_too_big),
        MAX_RESPONSE_BYTES as usize,
        "",
        "响应体积超出 2 MiB 限制",
    ))
    .unwrap();
    assert!(json_err.unwrap_err().contains("2 MiB"));
}

#[test]
fn secret_masking_and_redaction_never_leak_key() {
    assert_eq!(mask_secret_preview_internal("short"), "••••••••");
    assert_eq!(
        mask_secret_preview_internal("sk-proj-1234567890abcd"),
        "sk-p••••••abcd"
    );
    assert_eq!(
        mask_secret_preview_internal("sk-ant-api03-abcdef9999"),
        "sk-ant-••••••9999"
    );
    let redacted = redact_secret(
        "Upstream rejected token sk-secret-1234567890",
        "sk-secret-1234567890",
    );
    assert!(!redacted.contains("sk-secret-1234567890"));
    assert!(redacted.contains("[REDACTED]"));
    let key = "synthetic-token-with-long-suffix-12345";
    let raw = serde_json::json!({"error":{"message":format!("{}{key}", "界".repeat(164))}}).to_string();
    let (_, safe) = upstream_status_message(401, &raw, key, false);
    assert!(safe.ends_with("[REDACTED]"));
    let url_401 = serve_once_raw(
        format!(
            "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            raw.len(),
            raw
        )
        .into_bytes(),
    );
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let (_, _, native_detail) = block_on_http(send_status_only(client.get(&url_401), key)).unwrap_err();
    assert_eq!(native_detail, safe);
}

#[test]
fn formats_html_errors_as_safe_headings_or_status_advice() {
    let (summary, detail) = upstream_status_message(
        404,
        "\u{feff}<!DOCTYPE HTML><HTML><HEAD><TITLE data-kind='error'>Missing &amp; \n  unavailable fake-key</TITLE><meta",
        "fake-key",
        false,
    );
    assert!(summary.contains("HTTP 404"));
    assert_eq!(detail, "Missing & unavailable [REDACTED]");

    let (_, detail) = upstream_status_message(404, "<body><title>unfinished", "", false);
    assert!(detail.contains("API 地址"));
    let (_, detail) = upstream_status_message(
        502,
        "<script>privateMarkup()</script><h1 class='error'>Bad gateway</h1>",
        "",
        true,
    );
    assert_eq!(detail, "Bad gateway");
    assert_eq!(
        upstream_status_message(502, "<frag", "", true).1,
        "上游返回状态码 HTTP 502"
    );
}

#[test]
fn formats_structured_and_plain_provider_errors() {
    assert_eq!(
        upstream_status_message(
            400,
            r#"{"error":{"message":"unsupported reasoning_effort"}}"#,
            "",
            false,
        ).1,
        "unsupported reasoning_effort"
    );
    assert_eq!(
        upstream_status_message(422, r#"{"detail":"Model unavailable"}"#, "", false).1,
        "Model unavailable"
    );
    assert_eq!(
        upstream_status_message(429, "  Rate limited.  ", "", false).1,
        "Rate limited."
    );
}

#[test]
fn distinguishes_missing_key_on_unauthorized() {
    let (missing_summary, missing_detail) = upstream_status_message(401, "", "", false);
    assert_eq!(missing_summary, "鉴权失败：未提供 API 密钥 (HTTP 401)");
    assert!(missing_detail.contains("未向该地址发送 API 密钥"));

    let (missing_with_body, missing_body_detail) = upstream_status_message(
        401,
        r#"{"error":{"message":"unauthorized","type":"gateway_error"}}"#,
        "",
        false,
    );
    assert_eq!(missing_with_body, "鉴权失败：未提供 API 密钥 (HTTP 401)");
    assert_eq!(missing_body_detail, "unauthorized");

    let (invalid_summary, invalid_detail) =
        upstream_status_message(401, "", "synthetic-key", false);
    assert_eq!(invalid_summary, "鉴权失败：API 密钥无效 (HTTP 401)");
    assert!(invalid_detail.contains("粘贴完整"));
}

#[test]
fn parses_openai_anthropic_and_gemini_model_catalogs() {
    let oai_json = serde_json::json!({
        "data": [
            {"id": "gpt-4.1", "owned_by": "openai"},
            {"id": "gpt-4.1", "owned_by": "openai"},
            {"id": "o3-mini", "owned_by": "openai"}
        ]
    });
    let oai_models = parse_models_response(ApiProtocol::OpenAiCompatible, &oai_json);
    assert_eq!(oai_models.len(), 2);
    assert_eq!(oai_models[0].id, "gpt-4.1");
    assert_eq!(oai_models[1].id, "o3-mini");

    let gem_json = serde_json::json!({
        "models": [
            {"name": "models/gemini-2.5-pro", "displayName": "Gemini 2.5 Pro"},
            {"name": "models/gemini-2.5-flash", "displayName": "Gemini 2.5 Flash"}
        ]
    });
    let gem_models = parse_models_response(ApiProtocol::Gemini, &gem_json);
    assert_eq!(gem_models.len(), 2);
    assert_eq!(gem_models[0].id, "gemini-2.5-flash");
    assert_eq!(gem_models[1].id, "gemini-2.5-pro");
    assert_eq!(gem_models[1].display_name, "Gemini 2.5 Pro");
}

#[test]
fn persisted_state_never_writes_api_key_to_disk() {
    let _lock = STATE_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let temp_dir = std::env::temp_dir().join(format!(
        "luna_provider_test_{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&temp_dir);
    fs::create_dir_all(&temp_dir).unwrap();

    init_storage(temp_dir.to_string_lossy().to_string()).unwrap();
    let secret = "sk-super-secret-value-9876".to_string();
    set_runtime_model_keys(false, vec!["slot".into()], vec![secret.clone()], Some("slot".into()));
    assert_eq!(load_provider_config(None).api_key_preview, "sk-s••••••9876");
    assert!(!text_request_config(None, None).unwrap().1.is_empty());

    let saved = save_provider_config(
        ApiProtocol::Anthropic,
        "https://api.anthropic.com/v1".to_string(),
        "claude-sonnet-4-20250514".to_string(),
        vec![ModelCatalogEntry {
            id: "claude-sonnet-4-20250514".to_string(),
            display_name: "Claude Sonnet 4".to_string(),
            owned_by: "Anthropic".to_string(),
            is_manual: false,
        }],
        524_288,
        0, // 0 triggers automatic 80% default threshold
        ReasoningEffort::High,
        None,
        None,
    )
    .unwrap();
    assert_eq!(saved.protocol, ApiProtocol::Anthropic);
    assert_eq!(saved.primary_model, "claude-sonnet-4-20250514");
    assert_eq!(saved.context_length, 524_288);
    assert_eq!(saved.context_threshold, 419_430);
    assert_eq!(saved.reasoning_effort, ReasoningEffort::High);
    assert!(saved.has_api_key);

    let disk_path = temp_dir.join(CONFIG_SUBDIR).join(STATE_FILE_NAME);
    let disk_raw = fs::read_to_string(&disk_path).unwrap();
    assert!(!disk_raw.contains(&secret));
    assert!(disk_raw.contains("claude-sonnet-4-20250514"));

    set_runtime_model_keys(false, vec![], vec![], None);
    assert!(text_request_config(None, None).unwrap().1.is_empty());

    save_character_card(CharacterCardDto {
        name: "哈基米娘".to_owned(),
        character_setting: "温柔聪明，自然对话。".to_owned(),
        ..active_character_card_snapshot()
    }, true).unwrap();
    let saved_persona = load_persona_config();
    assert_eq!(saved_persona.name, "哈基米娘");
    assert!(saved_persona.system_prompt.contains("温柔聪明，自然对话。"));

    // Verify the multi-card character library, avatar_path persistence, and compiled chat prompt.
    let lib = save_character_card(
        CharacterCardDto {
            id: String::new(),
            name: "小蛋仔".to_string(),
            remark_name: "蛋宝".to_string(),
            description: "元气可爱的贴心室友".to_string(),
            character_setting: "你叫小蛋仔，活泼温柔，爱用短句聊天。".to_string(),
            opening_statement: "回来啦？今天过得怎么样呀！".to_string(),
            chat_style: "称呼用户为宝宝，语气自然亲昵。".to_string(),
            advanced_prompt: String::new(),
            marks: "仅测试备注，绝不能进入提示词".to_string(),
            avatar_path: "  /data/luna_avatars/egg.png  ".to_string(),
            is_default: false,
            scene: "住在老城区带小阳台的公寓，常去楼下深夜便利店和巷口猫咪咖啡馆。工作日白天节奏紧凑、傍晚习惯散步放空；周末睡到自然醒，爱窝在沙发看老电影。与用户同城异居，日常随时分享琐碎。".to_string(),
            relationship_baseline: "刚搬来做室友，相处轻松自在。".to_string(),
        },
        true,
    )
    .unwrap();
    assert_eq!(lib.cards.len(), 2);
    let saved_card = lib.cards.iter().find(|c| c.name == "小蛋仔").unwrap();
    assert_eq!(saved_card.avatar_path, "/data/luna_avatars/egg.png");
    assert!(saved_card.scene.contains("深夜便利店"));
    let (_, compiled) = character_reply_context(None).unwrap();
    assert!(compiled.contains("小蛋仔"));
    assert!(compiled.contains("深夜便利店"));
    assert!(compiled.contains(DEFAULT_IMMERSIVE_PROMPT));
    assert!(!compiled.contains("<relationship_start>"));
    assert!(!compiled.contains("仅测试备注"));
    assert!(!compiled.contains("/data/luna_avatars/egg.png"));

    // Verify legacy character card JSON without `avatar_path` or `scene` deserializes cleanly.
    let legacy_json = r#"{"id":"legacy_1","name":"旧角色","remark_name":"","description":"","character_setting":"","opening_statement":"","chat_style":"","advanced_prompt":"","marks":"","is_default":false}"#;
    let legacy_card: CharacterCardDto = serde_json::from_str(legacy_json).unwrap();
    assert_eq!(legacy_card.id, "legacy_1");
    assert_eq!(legacy_card.avatar_path, "");
    assert_eq!(legacy_card.scene, "");

    select_active_character_card("luna_default".to_string()).unwrap();
    delete_character_card(lib.active_card_id).unwrap();

    let saved_appearance = save_appearance_config(AppearanceConfigDto {
        preset_id: "night_blue".to_string(),
        accent_color: 0x005BB8FF, // Alpha normalized to 0xFF automatically
        chat_bg_color: 0xFF070C12,
        chat_bg_image_path: String::new(),
        settings_bg_color: 0xFF070C12,
        settings_bg_image_path: "wallpapers/home.jpg".to_string(),
        user_bubble_color: 0xFF143552,
        ai_bubble_color: 0xFF1E242D,
        surface_style: "liquid_glass".to_string(),
        theme_mode: "dark".to_string(),
        pure_black: true,
        color_style: "tinted".to_string(),
        monet_enabled: true,
        home_wallpaper_seed: 0x00446688,
        chat_wallpaper_seed: 0x00112233, // Cleared when chat_bg_image_path is empty
        message_font_size: 24,
        custom_color_mask: 0xFF,         // Masked to valid 5-bit custom color flags
    })
    .unwrap();
    assert_eq!(saved_appearance.preset_id, APPEARANCE_COLOR_CONFIG_ID);
    assert_eq!(saved_appearance.accent_color, 0xFF5BB8FF);
    assert_eq!(saved_appearance.surface_style, "liquid_glass");
    assert_eq!(saved_appearance.theme_mode, "dark");
    assert!(saved_appearance.pure_black);
    assert_eq!(saved_appearance.color_style, "tinted");
    assert!(saved_appearance.monet_enabled);
    assert_eq!(saved_appearance.home_wallpaper_seed, 0xFF446688);
    assert_eq!(saved_appearance.chat_wallpaper_seed, 0);
    assert_eq!(saved_appearance.custom_color_mask, 0x1F);
    assert_eq!(load_appearance_config().message_font_size, 22);
    assert_eq!(load_appearance_config().user_bubble_color, 0xFF143552);

    let _ = fs::remove_dir_all(&temp_dir);
}

#[test]
fn appearance_new_theme_fields_default_cleanly_on_legacy_json() {
    let legacy: PersistedState = serde_json::from_str(
        r#"{
            "appearance": {
                "preset_id": "custom_colors",
                "accent_color": 4294538152,
                "chat_bg_color": 4294241245,
                "chat_bg_image_path": "",
                "settings_bg_color": 4294241245,
                "settings_bg_image_path": "",
                "user_bubble_color": 4283906187,
                "ai_bubble_color": 4281084976
            }
        }"#,
    )
    .unwrap();
    assert_eq!(legacy.appearance.surface_style, "standard");
    assert_eq!(legacy.appearance.theme_mode, "system");
    assert!(!legacy.appearance.pure_black);
    assert_eq!(legacy.appearance.color_style, "vivid");
    assert!(legacy.appearance.monet_enabled);
    assert_eq!(legacy.appearance.home_wallpaper_seed, 0);
    assert_eq!(legacy.appearance.chat_wallpaper_seed, 0);
    assert_eq!(legacy.appearance.custom_color_mask, 0);
    assert_eq!(legacy.appearance.message_font_size, 16);
}

#[test]
fn role_chat_backgrounds_persist_isolate_and_clean_up_on_card_delete() {
    let _guard = STATE_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let temp_dir = std::env::temp_dir().join(format!(
        "luna_role_chat_bg_{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&temp_dir);
    fs::create_dir_all(&temp_dir).unwrap();
    init_storage(temp_dir.to_string_lossy().to_string()).unwrap();

    let extra = save_character_card(
        CharacterCardDto {
            id: "card_bg_b".to_string(),
            name: "小星".to_string(),
            ..CharacterCardDto::default()
        },
        false,
    )
    .unwrap();
    assert!(extra.cards.iter().any(|c| c.id == "card_bg_b"));

    // Reject unknown character cards.
    assert!(save_role_chat_background(
        "card_missing".to_string(),
        Some(RoleChatBackgroundDto {
            chat_bg_color: 0x00112233,
            chat_bg_image_path: String::new(),
            chat_wallpaper_seed: 0,
        }),
    )
    .is_err());

    // Save distinct per-role overrides: image for default, solid color for card_bg_b.
    let saved = save_role_chat_background(
        "luna_default".to_string(),
        Some(RoleChatBackgroundDto {
            chat_bg_color: 0xFF123456,
            chat_bg_image_path: "  wallpapers/luna.img  ".to_string(),
            chat_wallpaper_seed: 0x00336699,
        }),
    )
    .unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].background.chat_bg_image_path, "wallpapers/luna.img");
    assert_eq!(saved[0].background.chat_bg_color, 0);
    assert_eq!(saved[0].background.chat_wallpaper_seed, 0xFF336699);

    save_role_chat_background(
        "card_bg_b".to_string(),
        Some(RoleChatBackgroundDto {
            chat_bg_color: 0x00224466,
            chat_bg_image_path: String::new(),
            chat_wallpaper_seed: 0x00998877,
        }),
    )
    .unwrap();

    // Reload from disk to verify persistence and normalization.
    init_storage(temp_dir.to_string_lossy().to_string()).unwrap();
    let reloaded = load_role_chat_backgrounds();
    assert_eq!(reloaded.len(), 2);
    let b = reloaded
        .iter()
        .find(|entry| entry.card_id == "card_bg_b")
        .unwrap();
    assert_eq!(b.background.chat_bg_color, 0xFF224466);
    assert!(b.background.chat_bg_image_path.is_empty());
    assert_eq!(b.background.chat_wallpaper_seed, 0);

    // Deleting a non-default card removes its chat background override.
    select_active_character_card("luna_default".to_string()).unwrap();
    delete_character_card("card_bg_b".to_string()).unwrap();
    let after_delete = load_role_chat_backgrounds();
    assert_eq!(after_delete.len(), 1);
    assert_eq!(after_delete[0].card_id, "luna_default");

    // Passing empty/None clears the override.
    let cleared = save_role_chat_background("luna_default".to_string(), None).unwrap();
    assert!(cleared.is_empty());

    let _ = fs::remove_dir_all(&temp_dir);
}
