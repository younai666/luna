use super::*;

#[tokio::test]
async fn transfer_round_trip_is_scoped_reversible_and_atomic() {
    use super::super::transfer::parse;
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
    use super::super::transfer::parse;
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
    let notes = super::super::transfer::parse(CARD, "月", raw, false)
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
    let notes = super::super::transfer::parse(CARD, "月", &source, false)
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
