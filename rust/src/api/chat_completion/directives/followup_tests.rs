use super::*;

#[test]
fn state_and_closing_markers_are_hidden_and_only_complete_commands_act() {
    for words in ["你加班到几点？", "我没感冒。", "如果你熬夜了，明天可以晚点起。"] {
        assert!(extract_silent_directives(words).state.is_none());
    }
    let raw = "我到排练厅了【【STATE：排练厅｜试音｜期待】】";
    let parsed = extract_silent_directives(raw);
    let state = parsed.state.unwrap();
    assert_eq!((state.location.as_str(), state.activity.as_str(), state.mood.as_str()), ("排练厅","试音","期待"));
    assert_eq!(sanitize_assistant_history_content(raw), "我到排练厅了");
    for bad in ["[[STA", "[[STATE:门边|走路", "`[[STATE:家|休息|安静]]`", "[[STATE:家|休息|安静|多余]]"] {
        let p = extract_silent_directives(&format!("嗯{bad}"));
        assert!(p.state.is_none());
        assert_eq!(p.visible.text, "嗯");
    }
    for raw in ["【【SILENT】】[[FOLLOWUP:3]]", "[[REACT:🌙]][[FOLLOWUP:5:sustain]]"] {
        let mut p = extract_silent_directives(raw);
        assert!(p.has_delivery());
        assert!(!p.has_visible_text() && p.followup.is_none());
        p.restrict_followup(false);
        assert!(!p.has_delivery());
    }
    let p = extract_silent_directives("正文[[SILENT]]");
    assert_eq!(p.visible.text, "正文");
    assert!(!p.silent && !extract_silent_directives("[[SILEN").has_delivery());
}

#[test]
fn only_a_complete_terminal_command_schedules_a_followup() {
    for (marker, expected) in [
        ("[[FOLLOWUP]]", Some((None, false))),
        ("【【followup ： SUSTAIN】】", Some((None, true))),
        ("[[FOLLOWUP:1]]", Some((Some(3), false))),
        ("【【FOLLOWUP：85：sustain】】", Some((Some(10), true))),
        ("[[FOLLOWUP:6:sustain]]", Some((Some(6), true))),
        ("`[[FOLLOWUP]]`", None), ("[[FOLLOWUP:]]", None),
        ("`[[FOLLOWUP:5]]`", None), ("[[FOL", None), ("[[FOLLOWUP:6:sust", None),
        ("[[FOLLOWUP:5:other]]", None), ("[[FOLLOWUP:no]]", None),
    ] {
        let parsed = extract_silent_directives(&format!("你好{marker}"));
        assert_eq!(parsed.visible.text, "你好", "{marker}");
        assert_eq!(parsed.followup.map(|command| (command.delay_sec, command.sustain)), expected, "{marker}");
        assert_eq!(sanitize_assistant_history_content(&format!("你好{marker}")), "你好", "{marker}");
    }
    let parsed = extract_silent_directives("前[[FOLLOWUP:3]]后");
    assert_eq!(parsed.visible.text, "前后");
    assert_eq!(parsed.followup, None);
}

#[test]
fn followup_can_precede_silent_tail_directives() {
    let tail = "\n[[STATE:码头|登船|兴奋]]\n[[REMEMBER:favorite tea|用户偏爱桂花乌龙。]]\n[[CHECKIN]]";
    let raw = format!("船来了。[[FOLLOWUP:5:sustain]]{tail}");
    let parsed = extract_silent_directives(&raw);
    assert_eq!(parsed.visible.text, "船来了。");
    let command = parsed.followup.unwrap();
    assert_eq!((command.delay_sec, command.sustain), (Some(5), true));
    assert!(parsed.checkin && parsed.state.is_some());
    assert_eq!(parsed.remember.len(), 1);
    let extra_text = extract_silent_directives(&format!("{raw}\n我上船了。"));
    assert_eq!(extra_text.followup, None);
    assert!(extra_text.visible.text.ends_with("我上船了。"));
}

#[test]
fn followup_cannot_interact_with_old_user_text_or_extend_wrap_up() {
    let raw = "[[REACT:👍]]\n[[QREF:1]]接下来呢\n[[REMEMBER:x|y]]\n[[FOLLOWUP:5]]";
    for wrap in [false, true] {
        let mut parsed = extract_silent_directives(raw);
        parsed.restrict_followup(wrap);
        assert!(parsed.reaction_emoji.is_none() && parsed.recall.is_none());
        assert!(parsed.remember.is_empty() && parsed.forget.is_none());
        assert!(parsed.visible.quotes.is_empty() && parsed.web_search_query.is_none());
        assert_eq!(parsed.followup.is_some(), !wrap);
    }
}
