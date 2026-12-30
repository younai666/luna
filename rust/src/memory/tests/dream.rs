use super::*;
use crate::api::provider_config::CharacterCardDto;

fn card(setting: &str) -> CharacterCardDto {
    CharacterCardDto {
        id: CARD.into(),
        character_setting: setting.into(),
        ..Default::default()
    }
}

fn due(store: &Store) {
    for (i, note) in ["加班到很晚", "周末忙着搬家", "喜欢海边的贝壳"]
        .iter()
        .enumerate()
    {
        store
            .save_note(CARD, None, note, 5, false, TODAY, 100 + i as i64)
            .unwrap();
    }
}

#[test]
fn sleep_window_uses_local_card_time_but_does_not_change_presence() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let minute = 60_000;
    let midnight = crate::chat_time::MessageTime::parse_from_rfc3339("2026-12-04T00:00:00+09:00")
        .unwrap()
        .timestamp_millis();
    let delay = |setting, minutes| {
        store
            .dream_delay(&card(setting), midnight + minutes * minute, 540)
            .unwrap()
    };
    assert_eq!(delay("夜班", 0), None);
    due(&store);
    assert_eq!(delay("夜班", 0), Some(495 * minute));
    assert_eq!(delay("凌晨四点才睡，十一点起床", 0), Some(255 * minute));
    assert_eq!(delay("夜班", 540), Some(15 * minute));
    assert_eq!(delay("夜班", 1380), Some(555 * minute));
    assert_eq!(delay("无需睡眠", 0), Some(120 * minute));
    assert!(crate::living_timeline::load_live_state(&store, CARD)
        .unwrap()
        .is_none());
    // Manual impression protects the impression text itself, without deadlocking
    // consolidation of pending notes/topics under the 24h adaptive throttle.
    store.set_impression(CARD, "手写印象", 300).unwrap();
    assert_eq!(delay("夜班", 0), Some(495 * minute));
    // Once a dream ran within the last 24h, automatic delay throttles cleanly.
    store
        .write_with(|db| {
            db.execute(
                "UPDATE role_memory SET last_dream_at_ms=?2 WHERE card_id=?1",
                rusqlite::params![CARD, midnight - 60_000],
            )?;
            Ok(())
        })
        .unwrap();
    assert_eq!(delay("夜班", 0), None);
}

#[test]
fn related_days_are_evidence_not_new_facts_or_new_requests() {
    let fixture = Fixture::new();
    let store = fixture.open();
    store
        .save_note(CARD, None, "那天加班后坐末班车", 3, false, EARLIER, 30)
        .unwrap();
    store
        .save_note(CARD, None, "那天在公园里散步", 3, false, EARLIER, 31)
        .unwrap();
    assert!(store.portrait(CARD, TODAY, true, false).unwrap().is_none());
    due(&store);
    let plan = store.portrait(CARD, TODAY, true, false).unwrap().unwrap();
    let prompt = plan.call().data;
    assert_eq!(prompt["notes"][0]["day"], EARLIER);
    assert!(!prompt.to_string().contains("公园"));
    let job = plan
        .notes
        .iter()
        .find(|n| n.content.contains("很晚"))
        .unwrap();
    let bus = plan
        .notes
        .iter()
        .find(|n| n.content.contains("末班车"))
        .unwrap();
    let output = |refs| {
        plan.validate(
            &json!({
                "refs":refs, "impression":"想到你加班后赶末班车，还是有点惦记。"
            })
            .to_string(),
        )
    };
    assert!(output(json!([job.id])).is_err());
    let reflection = output(json!([job.id, bus.id])).unwrap();
    let evidence = || {
        store
            .read_with(|db| {
                Ok(db.query_row(
        "SELECT count(*),sum(evidence_count),sum(strength),sum(accessed_at) FROM memories", [],
        |r| Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?,r.get::<_,f64>(2)?,r.get::<_,i64>(3)?)),
    )?)
            })
            .unwrap()
    };
    let before = evidence();
    assert!(store.commit_portrait(&plan, reflection, 500, None).unwrap());
    assert_eq!(evidence(), before);
    assert!(store.portrait(CARD, TODAY, true, false).unwrap().is_none());
    assert!(store
        .context(CARD, None, 0, TODAY, "明天又得上班")
        .unwrap()
        .impression
        .contains("末班车"));
    store
        .set_note_archived(CARD, &bus.id, true, TODAY, 600)
        .unwrap();
    assert!(store
        .context(CARD, None, 0, TODAY, "明天又得上班")
        .unwrap()
        .impression
        .is_empty());
}

#[test]
fn a_resolved_topic_retires_the_old_impression_and_group_notes_stay_separate() {
    let fixture = Fixture::new();
    let store = fixture.open();
    due(&store);
    let first = store.portrait(CARD, TODAY, true, false).unwrap().unwrap();
    let job = first
        .notes
        .iter()
        .find(|n| n.content.contains("加班"))
        .unwrap();
    let result = first
        .validate(&json!({"refs":[job.id],"impression":"我有些担心你加班太晚"}).to_string())
        .unwrap();
    store.commit_portrait(&first, result, 200, None).unwrap();
    store
        .save_note(CARD, None, "现在已经不用加班了", 5, false, TODAY, 300)
        .unwrap();
    store
        .write_with(|db| {
            db.execute_batch(
                "UPDATE memories SET topic='工作' WHERE content LIKE '%加班%';
            INSERT INTO note_context(card_id,note_id,phase)
            SELECT card_id,note_id,CASE WHEN source_at_ms=300 THEN 'closed' ELSE 'open' END
            FROM memories WHERE topic='工作';
            UPDATE memories SET source_scope='group:elsewhere' WHERE content LIKE '%贝壳%';",
            )?;
            Ok(())
        })
        .unwrap();
    assert!(store.vault(CARD, "月", TODAY).unwrap().summary.is_empty());
    let next = store.portrait(CARD, TODAY, true, false).unwrap().unwrap();
    let context = next.call().data.to_string();
    assert!(context.contains("不用加班"));
    assert!(!context.contains("很晚") && !context.contains("贝壳"));
}

#[test]
fn an_impression_can_evolve_but_cannot_cite_itself() {
    let fixture = Fixture::new();
    let store = fixture.open();
    due(&store);
    let first = store.portrait(CARD, TODAY, true, false).unwrap().unwrap();
    let note = first.notes.iter().find(|n| n.content.contains("搬家")).unwrap();
    let old = "我还惦记着你搬家的事";
    let output = first.validate(&json!({"refs":[note.id],"impression":old}).to_string()).unwrap();
    store.commit_portrait(&first, output, 500, None).unwrap();
    store.save_note(CARD, None, "搬家以后我喜欢自己整理房间", 5, false, TODAY, 600).unwrap();
    let next = store.portrait(CARD, TODAY, true, true).unwrap().unwrap();
    assert_eq!(next.call().data["previous_impression"], old);
    assert!(next.validate(&json!({"refs":["previous_impression"],"impression":old}).to_string()).is_err());
    let new = next.notes.iter().find(|n| n.content.contains("房间")).unwrap();
    assert!(next.validate(&json!({"refs":[new.id],"impression":"搬家以后你喜欢自己整理房间"}).to_string()).is_ok());
}

#[test]
fn a_no_change_reply_settles_dormant_sources_without_reviving_them() {
    let fixture = Fixture::new();
    let store = fixture.open();
    due(&store);
    let plan = store.portrait(CARD, TODAY, true, false).unwrap().unwrap();
    let note = plan
        .notes
        .iter()
        .find(|n| n.content.contains("搬家"))
        .unwrap();
    let text = "我想起你搬家的事";
    let first = plan
        .validate(&json!({"refs":[note.id],"impression":text}).to_string())
        .unwrap();
    store.commit_portrait(&plan, first, 500, None).unwrap();
    store
        .write_with(|tx| {
            tx.execute(
                "UPDATE memories SET strength=0.1 WHERE note_id=?1",
                [&note.id],
            )?;
            Ok(())
        })
        .unwrap();
    let next = store.portrait(CARD, TODAY, true, false).unwrap().unwrap();
    assert!(!next.call().data.to_string().contains("搬家"));
    let same = next.validate(r#"{"refs":[],"impression":""}"#).unwrap();
    assert!(store.commit_portrait(&next, same, 600, None).unwrap());
    assert_eq!(store.vault(CARD, "月", TODAY).unwrap().summary, text);
    assert!(store.portrait(CARD, TODAY, true, false).unwrap().is_none());
    store.save_note(CARD, None, "我在学小提琴", 5, false, TODAY, 700).unwrap();
    let later = store.portrait(CARD, TODAY, true, true).unwrap().unwrap();
    assert!(!later.call().data.to_string().contains("搬家"));
}

#[test]
fn changed_sources_and_manual_edits_win_over_a_late_dream() {
    let fixture = Fixture::new();
    let store = fixture.open();
    due(&store);
    let plan = store.portrait(CARD, TODAY, true, false).unwrap().unwrap();
    let note = plan
        .notes
        .iter()
        .find(|n| n.content.contains("搬家"))
        .unwrap();
    let reflection = plan
        .validate(&json!({"refs":[note.id],"impression":"我还惦记着你搬家的事"}).to_string())
        .unwrap();
    store.set_impression(CARD, "保留我的印象", 300).unwrap();
    assert!(!store.commit_portrait(&plan, reflection, 500, None).unwrap());
    assert_eq!(
        store.vault(CARD, "月", TODAY).unwrap().summary,
        "保留我的印象"
    );
}
