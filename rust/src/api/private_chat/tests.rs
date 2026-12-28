use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{json, Value};

use super::*;

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "luna-private-chat-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn write(&self, name: &str, value: &Value) {
        fs::write(self.0.join(name), serde_json::to_vec(value).unwrap()).unwrap();
    }

    fn open(&self) -> PrivateChatDatabase {
        PrivateChatDatabase::open(&self.0).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn voice_history_labels_are_removed_only_from_saved_ai_bubbles() {
    for (sender, expected) in [("ai", "在呢"), ("user", "[语音] 在呢")] {
        let row = json!({"id":"m","sender":sender,"text":"[语音] 在呢","voicePath":"sample.wav"});
        let decoded = decode_payload(row.to_string()).unwrap();
        assert_eq!(decoded.text, expected);
        assert_eq!(decoded.voice_path.as_deref(), Some("sample.wav"));
    }
}

fn rich_rows() -> Value {
    json!([
        {"id":"msg_1","sender":"user","text":"给你看图 😺","sentAtMs":1710253000000i64,
         "sentAtOffsetMinutes":540,"localDate":"2024-03-13","reactionEmoji":"❤️",
         "photos":[{"path":"/files/luna_chat_media/chat_1/mine.jpg","name":"mine.jpg"}]},
        {"id":"msg_2","sender":"ai","text":"第一条","replyGroupId":"msg_1","replyToMessageId":"msg_1"},
        {"id":"msg_3","sender":"ai","text":"第二条","replyGroupId":"msg_1"},
        {"id":"msg_4","sender":"ai","photos":[{"path":"/files/luna_chat_media/chat_1/generated.png","name":"generated.png"}],
         "replyGroupId":"msg_1"},
        {"id":"msg_5","sender":"ai","sticker":{"filePath":"/files/meme.gif","thumbPath":"/files/meme.png",
         "isAnimated":true,"width":120,"height":140,"sha256":"hash","mimeType":"image/gif",
         "stickerId":"a-sticker","description":"偷笑"},"replyGroupId":"msg_1"},
        {"id":"msg_6","sender":"ai","text":"","recall":{"text":"撤回这句","atMs":1710253000010i64},
         "replyGroupId":"msg_1"},
        {"id":"msg_7","sender":"user","text":"再试一次","replyState":"failed","replyGroupId":"msg_7",
         "interjectedDuringReplyId":"msg_1","replyToMessageId":"msg_5"},
        {"id":"msg_8","sender":"user","text":"回我一下","replyState":"pending","replyTurnId":"msg_8",
         "sentAtMs":1710253000015i64},
        {"id":"msg_9","sender":"ai","text":"尚未投递","replyGroupId":"msg_8","replyTurnId":"msg_8",
         "replyDeferred":true,"deliveryTiming":{"typingAtMs":1710253000020i64,
         "deliverAtMs":1710253000025i64,"pauseAtMs":1710253000022i64,
         "resumeAtMs":1710253000024i64,"recallUntilMs":1710253000030i64}}
    ])
}

fn manifest() -> Value {
    json!({
        "version":1,
        "conversations":[
            {"id":"chat_1","title":"私聊","characterCardId":"role_a","isPinned":true,"hasUnread":true},
            {"id":"chat_8","title":"存档","characterCardId":"role_b","isArchived":true},
            {"id":"legacy_group","groupId":"group_a","isPinned":true}
        ],
        "activeConversationId":"chat_1",
        "conversationSeq":8,
        "messageSeq":9,
        "uniqueMessageIds":true,
        "sentComposerDrafts":{"chat/chat_1":21,"role/role_b":12},
        "messagesByConversation":{"chat_1":rich_rows(),"chat_8":[{"id":"msg_1","sender":"user","text":"已存档"}],
        "legacy_group":[{"id":"g1","sender":"ai","text":"群消息独立归档"}]}
    })
}

#[test]
fn imports_v1_rich_history_and_commits_before_archiving() {
    let files = Fixture::new();
    let groups = files.0.join("group_history");
    fs::create_dir(&groups).unwrap();
    fs::write(groups.join("group_group_a.json"), b"group snapshot").unwrap();
    files.write("chat_history.json", &manifest());
    let draft_file = json!({
        "chat/chat_1":{"revision":22,"text":"留在输入栏","quoteId":"msg_5",
            "photos":[{"file":"123_456.png","name":"照片.png"}]},
        "role/role_b":{"revision":12,"text":"之前已发送"},
        "group/group_a":{"revision":23,"text":"群草稿","mentions":[{"start":0,"end":4,"cardId":"role_a"}]}
    });
    files.write("composer_drafts.json", &draft_file);
    let db = files.open();
    let catalog = db.catalog().unwrap();
    assert_eq!(
        catalog.state.active_conversation_id.as_deref(),
        Some("chat_1")
    );
    assert_eq!(catalog.state.conversation_seq, 8);
    assert_eq!(catalog.state.message_seq, 9);
    assert!(catalog.state.unique_message_ids);
    assert_eq!(catalog.sent_drafts.len(), 2);
    assert_eq!(catalog.sent_drafts[0].scope, "chat/chat_1");
    assert_eq!(catalog.sent_drafts[0].revision, Some(21));
    let drafts = db.composer_drafts().unwrap();
    assert_eq!(drafts.len(), 2);
    assert_eq!(drafts[0].scope, "chat/chat_1");
    assert_eq!(drafts[0].text, "留在输入栏");
    assert_eq!(drafts[0].quote_id.as_deref(), Some("msg_5"));
    assert_eq!(drafts[0].photos[0].path, "123_456.png");
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(files.0.join("composer_drafts.json")).unwrap())
            .unwrap(),
        draft_file,
    );
    assert_eq!(catalog.conversations.len(), 2);
    let head = &catalog.conversations[0];
    assert_eq!(head.conversation.card_id.as_deref(), Some("role_a"));
    assert!(head.conversation.pinned);
    assert_eq!(head.conversation.unread_count, 1);
    assert_eq!(head.latest.as_ref().unwrap().id, "msg_8");
    assert_eq!(head.last_at_ms, Some(1710253000015));
    assert!(head.has_deferred_reply);
    assert!(catalog.conversations[1].conversation.archived);
    assert_eq!(
        db.page("chat_1".into(), None, 40).unwrap().messages,
        serde_json::from_value::<Vec<PrivateChatMessageDto>>(rich_rows()).unwrap()
    );
    assert!(db.has_quote("chat_1".into(), "msg_5".into()).unwrap());
    assert!(!db.has_quote("chat_1".into(), "msg_6".into()).unwrap());
    assert!(!db.has_quote("chat_1".into(), "msg_9".into()).unwrap());
    assert_eq!(
        fs::read(groups.join("group_group_a.json")).unwrap(),
        b"group snapshot"
    );
    assert!(!files.0.join("chat_history.json").exists());
    let backup = files.0.join("chat_history.json.migrated");
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(backup).unwrap()).unwrap(),
        manifest()
    );
    drop(db);

    // A legacy file appearing after a completed migration never replaces SQLite.
    fs::write(
        files.0.join("chat_history.json"),
        b"unreadable stale source",
    )
    .unwrap();
    let reopened = files.open();
    assert_eq!(reopened.catalog().unwrap().conversations.len(), 2);
    assert_eq!(
        reopened
            .page("chat_1".into(), None, 40)
            .unwrap()
            .messages
            .len(),
        9
    );
    reopened
        .save_composer_drafts(vec![], vec!["chat/chat_1".into()])
        .unwrap();
    drop(reopened);
    assert_eq!(files.open().composer_drafts().unwrap().len(), 1);
}

fn v2(files: &Fixture, data: &Value) -> Value {
    let dir = files.0.join("chat_history_parts");
    fs::create_dir(&dir).unwrap();
    let bytes = serde_json::to_vec(data).unwrap();
    let name = "123_456_0.json";
    fs::write(dir.join(name), &bytes).unwrap();
    let count = data.as_array().unwrap().len();
    json!({
        "version":2, "token":"123_456", "uniqueMessageIds":true,
        "conversations":[{"id":"chat_1","title":"分块聊天"}],
        "blocks":{"chat_1":[[name,count,legacy::block_hash(&bytes)]]},
        "recalledByBlock":{name:[5]},
        "deferredByBlock":{name:[8]}
    })
}

#[test]
fn imports_v2_and_strips_only_assistant_directives() {
    let files = Fixture::new();
    let mut rows = rich_rows();
    rows[0]["text"] = json!("字面代码 [[STICKER:你好]]");
    rows[1]["text"] = json!("第一条[[STICKER:开心]]");
    let manifest = v2(&files, &rows);
    files.write("chat_history.json", &manifest);
    let db = files.open();
    let rows = db.page("chat_1".into(), None, 40).unwrap().messages;
    assert_eq!(rows[0].text, "字面代码 [[STICKER:你好]]");
    assert_eq!(rows[1].text, "第一条");
    assert_eq!(rows[5].recall.as_ref().unwrap().text, "撤回这句");
    assert_eq!(db.catalog().unwrap().state.message_seq, 9);
    assert!(files.0.join("chat_history_parts/123_456_0.json").is_file());
}

#[test]
fn malformed_blocks_leave_no_partial_import_and_keep_files_for_retry() {
    let files = Fixture::new();
    let good = v2(&files, &rich_rows());
    let mut corrupt = good.clone();
    corrupt["blocks"]["chat_1"][0][1] = json!(10);
    files.write("chat_history.json", &corrupt);
    let error = PrivateChatDatabase::open(&files.0).err().unwrap();
    assert!(error.to_string().contains("数量不一致"));
    assert!(files.0.join("chat_history.json").is_file());
    assert!(!files.0.join("chat_history.json.migrated").exists());
    files.write("chat_history.json", &good);
    let db = files.open();
    assert_eq!(
        db.page("chat_1".into(), None, 20).unwrap().messages.len(),
        9
    );
}

#[test]
fn future_manifest_version_stays_intact_even_if_an_older_backup_exists() {
    let files = Fixture::new();
    let future = json!({"version":3,"conversations":[]});
    files.write("chat_history.json", &future);
    files.write("chat_history.json.bak", &manifest());
    let error = PrivateChatDatabase::open(&files.0).err().unwrap();
    assert!(error.to_string().contains("版本 3 不受支持"));
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(files.0.join("chat_history.json")).unwrap())
            .unwrap(),
        future
    );
}

#[test]
fn recovers_the_previous_complete_manifest_and_resumes_a_committed_rename() {
    let files = Fixture::new();
    let mut previous = manifest();
    previous["messagesByConversation"]["chat_1"][0]["text"] = json!("之前已保存的内容");
    files.write("chat_history.json.bak", &previous);
    let primary = files.0.join("chat_history.json");
    fs::write(&primary, b"damaged current history").unwrap();
    let archived = files.0.join("chat_history.json.migrated");
    fs::write(&archived, b"reserved").unwrap();
    let error = PrivateChatDatabase::open(&files.0).err().unwrap();
    assert!(error.to_string().contains("迁移备份已存在"));
    fs::remove_file(&archived).unwrap();
    fs::remove_file(files.0.join("chat_history.json.bak")).unwrap();
    let db = files.open();
    assert_eq!(
        db.page("chat_1".into(), None, 20).unwrap().messages[0].text,
        "之前已保存的内容"
    );
    assert!(!primary.exists());
    assert_eq!(fs::read(archived).unwrap(), b"damaged current history");
}

#[test]
fn normalizes_legacy_duplicate_ids_and_their_subsequent_links() {
    let files = Fixture::new();
    let mut source = manifest();
    source["uniqueMessageIds"] = json!(false);
    source["messagesByConversation"]["chat_1"] = json!([
        {"id":"msg_1","sender":"user","text":"先问"},
        {"id":"msg_1","sender":"user","text":"再问"},
        {"id":"msg_2","sender":"ai","text":"答复","replyToMessageId":"msg_1"}
    ]);
    files.write("chat_history.json", &source);
    let db = files.open();
    let rows = db.page("chat_1".into(), None, 20).unwrap().messages;
    assert_eq!(rows[1].id, "msg_10");
    assert_eq!(rows[2].reply_to_message_id.as_deref(), Some("msg_10"));
    assert_eq!(db.catalog().unwrap().state.message_seq, 10);
}

#[test]
fn legacy_reply_group_recovery_requires_consecutive_numbered_messages() {
    let files = Fixture::new();
    files.write(
        "chat_history.json",
        &json!({
            "version":1, "conversations":[{"id":"chat_1"}],
            "messagesByConversation":{"chat_1":[
                {"id":"quick-reply","sender":"user"},
                {"id":"msg_1","sender":"ai","text":"独立消息","sentAtMs":100},
                {"id":"msg_2","sender":"user","text":"接着说"},
                {"id":"msg_3","sender":"ai","text":"第一句","sentAtMs":101},
                {"id":"msg_4","sender":"ai","text":"第二句","sentAtMs":102}
            ]}
        }),
    );
    let rows = files
        .open()
        .page("chat_1".into(), None, 20)
        .unwrap()
        .messages;
    assert_eq!(rows[1].reply_group_id, None);
    assert_eq!(rows[3].reply_group_id.as_deref(), Some("msg_2"));
    assert_eq!(rows[4].reply_group_id.as_deref(), Some("msg_2"));
}

fn message(id: &str) -> PrivateChatMessageDto {
    serde_json::from_value(json!({"id": id, "sender": "user", "text": id})).unwrap()
}

fn batch() -> PrivateChatBatchDto {
    PrivateChatBatchDto {
        conversations: vec![],
        deleted_ids: vec![],
        edits: vec![],
        state: None,
        drafts: vec![],
    }
}

#[test]
fn applies_incremental_edits_and_reads_stable_order_with_keyset_pages() {
    let files = Fixture::new();
    let db = files.open();
    let mut create = batch();
    create.conversations.push(PrivateChatConversationDto {
        id: "chat_a".into(),
        card_id: Some("role_a".into()),
        title: "对话".into(),
        pinned: true,
        archived: false,
        unread_count: 0,
    });
    create.edits.push(PrivateChatEditDto {
        conversation_id: "chat_a".into(),
        removed_ids: vec![],
        updates: vec![],
        insertions: vec![PrivateChatInsertionDto {
            after_id: None,
            messages: ["a", "b", "c", "d"].map(message).to_vec(),
        }],
    });
    create.state = Some(PrivateChatStateDto {
        active_conversation_id: Some("chat_a".into()),
        conversation_seq: 1,
        message_seq: 4,
        unique_message_ids: true,
    });
    create.drafts.push(PrivateChatDraftDto {
        scope: "chat/chat_a".into(),
        revision: Some(4),
    });
    db.commit(create).unwrap();

    let mut change = batch();
    let mut b = message("b");
    b.reply_state = Some(PrivateChatReplyState::Failed);
    b.reaction_emoji = Some("👍".into());
    change.edits.push(PrivateChatEditDto {
        conversation_id: "chat_a".into(),
        removed_ids: vec!["c".into()],
        updates: vec![b.clone()],
        insertions: vec![
            PrivateChatInsertionDto {
                after_id: Some("a".into()),
                messages: vec![message("z")],
            },
            PrivateChatInsertionDto {
                after_id: Some("d".into()),
                messages: vec![message("e")],
            },
        ],
    });
    db.commit(change).unwrap();
    let chat = "chat_a";
    assert!(db
        .source_window(chat.into(), "c".into())
        .unwrap()
        .is_empty());
    assert_eq!(
        db.source_window(chat.into(), "b".into())
            .unwrap()
            .iter()
            .map(|m| m.id.as_str())
            .collect::<Vec<_>>(),
        ["a", "z", "b", "d", "e"]
    );
    let newest = db.page(chat.into(), None, 2).unwrap();
    assert_eq!(newest.messages, vec![message("d"), message("e")]);
    let middle = db.page(chat.into(), newest.next_before, 2).unwrap();
    assert_eq!(middle.messages, vec![message("z"), b]);
    let oldest = db.page(chat.into(), middle.next_before, 2).unwrap();
    assert_eq!(oldest.messages, vec![message("a")]);
    assert!(oldest.next_before.is_none());

    let mut rejected = batch();
    rejected.edits.push(PrivateChatEditDto {
        conversation_id: chat.into(),
        removed_ids: vec!["a".into()],
        updates: vec![message("missing")],
        insertions: vec![],
    });
    assert!(db.commit(rejected).is_err());
    assert!(db.has_quote(chat.into(), "a".into()).unwrap());
    let mut delete = batch();
    delete.deleted_ids.push(chat.into());
    delete.drafts.push(PrivateChatDraftDto {
        scope: "chat/chat_a".into(),
        revision: None,
    });
    db.commit(delete).unwrap();
    let catalog = db.catalog().unwrap();
    assert!(catalog.conversations.is_empty());
    assert!(catalog.state.active_conversation_id.is_none());
    assert!(catalog.sent_drafts.is_empty());
    assert!(db.page(chat.into(), None, 20).unwrap().messages.is_empty());
}

#[test]
fn large_history_pages_only_decode_the_requested_slice() {
    let files = Fixture::new();
    let db = files.open();
    db.connection.lock().unwrap().execute_batch(
        "INSERT INTO private_chat_conversations VALUES('long','a','聊天',0,0,0,0);
        WITH RECURSIVE ids(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM ids WHERE n<100000)
        INSERT INTO private_chat_messages(conversation_id,id,position,payload)
        SELECT 'long','m'||n,n,json_object('id','m'||n,'sender','user','text','你好','replyDeferred',json('false')) FROM ids;"
    ).unwrap();
    let start = std::time::Instant::now();
    for cursor in [100001, 50001, 51] {
        let page = db.page("long".into(),Some(cursor),50).unwrap();
        assert_eq!(page.messages.len(),50);
        assert_eq!(page.messages[0].id,format!("m{}",cursor-50));
        assert_eq!(page.next_before,(cursor>51).then_some(cursor-50));
    }
    let prefix = db.history_prefix("long".into(), 99809).unwrap();
    assert_eq!(prefix.indexed_rows, 99808);
    assert!(prefix.recalled_ids.is_empty());
    let sources = db.quote_sources("long".into(), vec!["m2".into(), "m99809".into()], 99809).unwrap();
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0].id, "m2");
    eprintln!("100k messages: 3 x 50 rows + prefix + remote quote in {:?}",start.elapsed());
}

#[test]
fn prefix_matches_restored_turns_and_scopes_quotes_to_their_chat() {
    let files = Fixture::new();
    let db = files.open();
    db.connection.lock().unwrap().execute_batch(r#"
        INSERT INTO private_chat_conversations VALUES('a','role','A',0,0,0,0),('b','other','B',0,0,0,1);
        INSERT INTO private_chat_messages VALUES
          ('a','owner',10,'{"id":"owner","sender":"user","replyTurnId":"t","replyDeferred":false}'),
          ('a','waiting',20,'{"id":"waiting","sender":"ai","replyTurnId":"t","replyDeferred":true}'),
          ('a','old',30,'{"id":"old","sender":"ai","recall":{"text":"old","atMs":8},"replyDeferred":false}'),
          ('a','call_7',35,'{"id":"call_7","callId":"call_7","sender":"user","replyDeferred":false}'),
          ('a','call_8',45,'{"id":"call_8","callId":"call_8","sender":"user","replyDeferred":false}'),
          ('b','private',10,'{"id":"private","sender":"user","replyDeferred":false}');
    "#).unwrap();
    let prefix = db.history_prefix("a".into(), 40).unwrap();
    assert_eq!(prefix.indexed_rows, 2);
    assert_eq!(prefix.recalled_ids, ["old"]);
    let sources = db.quote_sources("a".into(), ["private", "owner", "waiting", "old"].map(String::from).to_vec(), 30).unwrap();
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0].id, "owner");
}

#[test]
fn audio_attachments_and_call_lines_survive_reopening_alongside_old_text() {
    let files = Fixture::new();
    let mut source = manifest();
    let rows = &mut source["messagesByConversation"]["chat_1"];
    rows[0]["voicePath"] = json!("luna_chat_media/chat_1/voice_msg_1.wav");
    rows[1]["snapshotIds"] = json!(["msg_1","msg_2"]);
    rows[2]["callId"] = json!("call_1");
    rows.as_array_mut().unwrap().push(json!({
        "id":"call_photo", "sender":"user", "callId":"call_1",
        "photos":[{"path":"/files/luna_chat_media/chat_1/view.jpg","name":"view.jpg"}]
    }));
    files.write("chat_history.json",&source);
    drop(files.open());
    let page = files.open().page("chat_1".into(),None,40).unwrap();
    assert_eq!(page.messages[0].voice_path.as_deref(),Some("luna_chat_media/chat_1/voice_msg_1.wav"));
    assert_eq!(page.messages[1].snapshot_ids.as_ref().unwrap(), &["msg_1","msg_2"]);
    assert_eq!(page.messages[2].call_id.as_deref(),Some("call_1"));
    let photo = page.messages.last().unwrap();
    assert_eq!(photo.call_id.as_deref(), Some("call_1"));
    assert_eq!(photo.photos[0].name, "view.jpg");
    assert!(photo.text.is_empty());
    assert!(page.messages[1].voice_path.is_none() && page.messages[1].call_id.is_none());
}

#[test]
fn catalog_flags_orphan_delivered_ai_reply_turn_id_and_recent_completed_turns_filters() {
    let files = Fixture::new();
    let missing_root = files.0.join("absent");
    assert!(recent_completed_turns(&missing_root, "role", 0, &HashSet::new(), 32)
        .unwrap()
        .is_none());

    let core = files.0.join("luna_core");
    let db = PrivateChatDatabase::open(&core).unwrap();
    db.connection
        .lock()
        .unwrap()
        .execute_batch(
            r#"
        INSERT INTO private_chat_conversations VALUES('chat_r','role','R',0,0,0,0);
        INSERT INTO private_chat_messages VALUES
          ('chat_r','u1',10,'{"id":"u1","sender":"user","text":"old","sentAtMs":100,"replyDeferred":false}'),
          ('chat_r','u2',20,'{"id":"u2","sender":"user","text":"hi","sentAtMs":500,"replyDeferred":false}'),
          ('chat_r','u_fail',25,'{"id":"u_fail","sender":"user","text":"bad","sentAtMs":510,"replyState":"failed","replyDeferred":false}'),
          ('chat_r','u_hide',26,'{"id":"u_hide","sender":"user","text":"hidden","sentAtMs":520,"replyDeferred":false}'),
          ('chat_r','a_rec',27,'{"id":"a_rec","sender":"ai","text":"x","recall":{"text":"x","atMs":530},"sentAtMs":530,"replyDeferred":false}'),
          ('chat_r','call_1',28,'{"id":"call_1","callId":"call_1","sender":"user","text":"call","sentAtMs":540,"replyDeferred":false}'),
          ('chat_r','a_orphan',30,'{"id":"a_orphan","sender":"ai","text":"hey","sentAtMs":600,"replyTurnId":"t_orphan","replyDeferred":false}'),
          ('chat_r','a_wait',40,'{"id":"a_wait","sender":"ai","text":"draft","sentAtMs":700,"replyTurnId":"t_wait","replyDeferred":true}');
    "#,
        )
        .unwrap();
    let catalog = db.catalog().unwrap();
    assert!(catalog.conversations[0].has_deferred_reply);

    let mut hidden = HashSet::new();
    hidden.insert(("chat_r".to_owned(), "u_hide".to_owned()));
    let (conv_opt, rows) = recent_completed_turns(&files.0, "role", 200, &hidden, 32)
        .unwrap()
        .expect("db exists");
    assert_eq!(conv_opt.as_deref(), Some("chat_r"));
    let ids: Vec<&str> = rows.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, vec!["u2", "a_orphan"]);

    let (_, empty_after_clear) = recent_completed_turns(&files.0, "role", 9999, &hidden, 32)
        .unwrap()
        .expect("existing empty db must not return None");
    assert!(empty_after_clear.is_empty());

    db.connection
        .lock()
        .unwrap()
        .execute_batch(
            "DELETE FROM private_chat_messages WHERE id='a_wait';
             UPDATE private_chat_messages SET payload='{\"id\":\"a_orphan\",\"sender\":\"ai\",\"text\":\"hey\",\"sentAtMs\":600,\"replyGroupId\":\"t_orphan\",\"replyDeferred\":false}' WHERE id='a_orphan';",
        )
        .unwrap();
    assert!(!db.catalog().unwrap().conversations[0].has_deferred_reply);

    // An old orphan buried beyond the 192-row tail must not force a full-history startup load.
    {
        let mut conn = db.connection.lock().unwrap();
        let tx = conn.transaction().unwrap();
        tx.execute(
            "INSERT INTO private_chat_messages VALUES('chat_r','a_old_orphan',1,'{\"id\":\"a_old_orphan\",\"sender\":\"ai\",\"text\":\"old\",\"sentAtMs\":10,\"replyTurnId\":\"t_old\",\"replyDeferred\":false}')",
            [],
        )
        .unwrap();
        for i in 0..192 {
            let id = format!("pad_{i}");
            let pos = 1000 + i as i64;
            let payload = format!(
                "{{\"id\":\"{id}\",\"sender\":\"ai\",\"text\":\"ok\",\"sentAtMs\":{pos},\"replyDeferred\":false}}"
            );
            tx.execute(
                "INSERT INTO private_chat_messages VALUES('chat_r',?1,?2,?3)",
                params![id, pos, payload],
            )
            .unwrap();
        }
        tx.commit().unwrap();
    }
    assert!(!db.catalog().unwrap().conversations[0].has_deferred_reply);
}

#[test]
fn shared_read_pool_reuses_connections_across_internal_readers() {
    let files = Fixture::new();
    let db = open_private_chat_database(files.0.to_string_lossy().into_owned()).unwrap();
    db.connection
        .lock()
        .unwrap()
        .execute_batch(
            r#"
        INSERT INTO private_chat_conversations VALUES('chat_p','role_p','池测试',0,0,0,0);
        INSERT INTO private_chat_messages VALUES
          ('chat_p','u1',10,'{"id":"u1","sender":"user","text":"hello","replyToMessageId":"m0","sentAtMs":100,"replyDeferred":false}');
    "#,
        )
        .unwrap();
    assert_eq!(db.readers.lock().unwrap().len(), 1);
    let targets = observer_reply_targets(&files.0, "chat_p", &["u1"]).unwrap();
    assert_eq!(targets.get("u1").map(String::as_str), Some("m0"));
    assert_eq!(db.readers.lock().unwrap().len(), 1);

    let (_, turns) = recent_completed_turns(&files.0, "role_p", 0, &HashSet::new(), 8)
        .unwrap()
        .expect("db exists");
    assert_eq!(turns.len(), 1);
    assert_eq!(db.readers.lock().unwrap().len(), 1);

    drop(db);
    // Re-removing the database file succeeds on Windows once PrivateChatDatabase drops its shared pool.
    let db_path = files.0.join("luna_core").join("private_chat.sqlite3");
    assert!(fs::remove_file(&db_path).is_ok());
}
