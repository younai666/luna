use super::*;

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
            super::super::observer::Mode::Archive { threshold: 200_000 }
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
    let mut ctx = super::super::DialogueContext {
        impression: "不吃香菜".into(),
        recent_background: vec!["2026-12-05 · 已结束，勿追问：周五面试".into(); 2],
        observations: vec!["不吃香菜".into(),"周五面试".into(),"她不吃香菜".into(),"你近期自述：周五面试".into(),"她不吃香菜".into()],
        earlier_user_words: vec!["周五面试".into()],..Default::default()
    };
    ctx.compact();
    assert_eq!(ctx.recent_background.len(),1);
    assert!(ctx.impression.is_empty());
    assert_eq!(ctx.observations,["不吃香菜","她不吃香菜","你近期自述：周五面试"]);
    assert_eq!(ctx.earlier_user_words,["周五面试"]);
    for text in ["我最爱香菜，逗你玩的", "我搬到巴黎了，说着玩的", "我喜欢咖啡，开玩笑的"] {
        assert!(super::super::input::signal(text).is_none());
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
        .map(|text| super::super::observer::Thread {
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
