use super::*;

fn db() -> Connection {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(include_str!("../../memory/store/plays.sql"))
        .unwrap();
    db
}

fn head(encounter: bool) -> PlayHeadDto {
    PlayHeadDto {
        id: 0,
        revision: 0,
        encounter,
        title: "一场雨".into(),
    }
}

#[test]
fn only_one_stranger_survives_restart_and_replies_do_not_resurrect_it() {
    let db = db();
    let mut s = Story::default();
    let preview=s.meet(r#"{"name":"艾","profile":"木匠","persona":"未透露的过往","routine":"早睡","style":"简短","scene":"木工房门口","opening":"修伞吗？","advanced_prompt":"不该写入"}"#).unwrap();
    assert_eq!(preview, "艾：修伞吗？");
    let saved = s.save(&db, head(true)).unwrap();
    assert_eq!(saved.lines.len(), 2);
    assert!(Story::default().save(&db, head(true)).is_err());
    let (mut header, mut stored) = read(&db, saved.head.id).unwrap();
    let person = stored.stranger.as_ref().unwrap();
    assert_eq!(person.id, saved.lines[1].speaker);
    assert_eq!(person.character_setting, "未透露的过往");
    assert!(person.advanced_prompt.is_empty());
    stored.push("me", "我", "伞骨断了".into());
    header.title = "换一根".into();
    let retry = header.clone();
    let next = stored.save(&db, header).unwrap();
    assert_eq!(next.head.revision, 2);
    assert!(Story::default().save(&db, retry).is_err());
    let (h, s) = read(&db, next.head.id).unwrap();
    assert_eq!(h.title, "换一根");
    db.execute("DELETE FROM plays", []).unwrap();
    assert!(s.save(&db, h).is_err());
    assert!(read(&db, next.head.id).is_err());
}

#[test]
fn stage_is_local_to_one_script_and_actors_are_bound_by_selection_not_names() {
    let db = db();
    let actors = ["a", "b"].map(|id| CharacterCardDto {
        id: id.into(),
        name: "同名".into(),
        remark_name: "私人备注".into(),
        marks: "仅本地".into(),
        avatar_path: "本机路径".into(),
        ..Default::default()
    });
    let mut s = Story {
        cast: vec!["b".into(), "a".into()],
        ..Default::default()
    };
    s.push("me", "我", "舞台上的话".into());
    let raw = r#"{"title":"下雨了","lines":[{"actor":0,"text":"一阵风。"},{"actor":2,"text":"起风了。"}],"continuity":"门开着"}"#;
    let mut actors = actors;
    actors.reverse();
    assert_eq!(s.act(&actors, raw).unwrap(), "下雨了");
    assert_eq!(s.lines[1].speaker, "");
    assert_eq!(s.lines[2].speaker, "a");
    let saved = s.save(&db, head(false)).unwrap();
    let (_, again) = read(&db, saved.head.id).unwrap();
    let input = again.input(&actors);
    assert!(input.contains("舞台上的话") && input.contains("门开着"));
    for hidden in ["私人备注", "仅本地", "本机路径"] {
        assert!(!input.contains(hidden));
    }
    let mut other = Story::default();
    assert!(!other.input(&actors).contains("舞台上的话"));
    assert!(other
        .act(&actors, &raw.replace("actor\":2", "actor\":3"))
        .is_err());
    assert!(other
        .act(&actors, &raw.replace("起风了。", "[[VOICE]]"))
        .is_err());
    assert!(other.act(&actors, "{}").is_err());
    assert!(other.meet("{}").is_err());
}

#[test]
fn stage_prompt_is_bounded_without_truncating_the_saved_script() {
    let mut s = Story::default();
    for i in 0..80 {
        s.push("me", "我", format!("line-{i:03} {}", "灯".repeat(400)));
    }
    let prompt = s.input(&[]);
    assert!(prompt.contains("line-079"));
    assert!(!prompt.contains("line-000"));
    assert!(prompt.chars().count() < 7000);
    assert_eq!(s.lines.len(), 80);
}

#[test]
fn first_encounter_varies_independent_lenses_without_contact_data() {
    assert_ne!(inspiration(0), inspiration(1));
    assert_ne!(inspiration(0), inspiration(1 << 32));
}
