use crate::api::chat_completion::ChatTimeContextDto;

use super::*;

#[test]
fn display_text_hides_legacy_protocol_echoes_and_preserves_prose() {
    use crate::api::chat_completion::assistant_display_text;

    for (raw, expected) in [
        (
            "前一句［［RECALL：shy］］\n`RECALL:typo`RECALL:slip\n【角色已撤回｜仅供续聊】草稿\n[[RECA\n[[R\n[[RECALL:unknown]\n后一句",
            "前一句\n后一句",
        ),
        (
            "收到`[[REMEMBER:饮品偏好|用户爱喝桂花乌龙]]`。\n\
             ［［remember：宠物｜用户养猫。］］\n[REMEMBER:broken|私密文字]\n\
             REMEMBER:bare|也隐藏\n[[REMEM\n[[REMEMBER:wrapped|\n私密内容继续]]\n\
             [[REPLY_QUOTE:{\"source\":\"user\",\"text\":\"[[REMEMBER:a|秘密]]\"}]]\n\
             下次聊。\n[[REMEMBER:bad|未结束",
            "收到。\n下次聊。",
        ),
        (
            "等我一下呀 [微笑]\n[STATUS: 翻相册挑自拍中\n马上就好\n[[GEN_IMAGE: {\"prompt\":\"truncated json",
            "等我一下呀 [微笑]\n马上就好",
        ),
        (
            "前句\n［［GEN_I\n[[STA\n[[STATUS]]\n{ \"prompt\": \"不要显示\" }\n[用户发送了一张图片]\n后句",
            "前句\n后句",
        ),
        (
            "那句吗 `［u：2p1］`\n[[QR\nqref:2]]是这个 [QR code]\nU: 我平时这么写",
            "那句吗\n是这个 [QR code]\nU: 我平时这么写",
        ),
        (
            "早上好 `[[LOCAL_TIME:2026-11-30T08:15:00+09:00]]`\n\
             ［local_time：2026-11-30T08:15:00+09:00\n现在是早上 8:15。",
            "早上好\n现在是早上 8:15。",
        ),
        ("Remember: we should head home soon.", "Remember: we should head home soon."),
        ("Pace yourself [pace notes].", "Pace yourself [pace notes]."),
        ("前［［GEN_IMAGE：不完整］］后", "前\n后"),
    ] {
        assert_eq!(assistant_display_text(raw.to_owned()), expected, "{raw}");
    }
}

#[test]
fn display_and_history_route_retraction_notes_to_their_own_consumers() {
    use crate::api::chat_completion::{assistant_display_text, assistant_recall_history_text};

    let history = assistant_recall_history_text("差点说漏嘴 [[REACT:🌙]]\n先别告诉别人".into());
    assert_eq!(history, "【角色已撤回｜仅供续聊】差点说漏嘴 先别告诉别人");
    assert_eq!(sanitize_assistant_history_content(&history), history);
    assert!(assistant_display_text(history).is_empty());

    for body in [
        "示例：\n```python\nif True:\n    print(1)\n\n    print(2)\n```",
        "- 第一项\n  - 子项\n\n- 第二项",
    ] {
        assert_eq!(assistant_display_text(format!("[[QREF:1]]\n{body}")), body);
    }
}

#[test]
fn web_search_echoes_are_hidden_and_only_one_complete_command_can_route() {
    let standalone = extract_silent_directives("【【WEB SEARCH：奶蛙是什么梗】】");
    assert_eq!(standalone.web_search_query.as_deref(), Some("奶蛙是什么梗"));
    assert!(!standalone.has_delivery());

    for raw in [
        "第一句\n[[WEB_SEARCH:奶蛙\n下一句",
        "第一句\n[[WEB_SEARCH 奶蛙]]\n下一句",
        "第一句\n[[WEB_SEARCH]]\n下一句",
        "第一句\n[[WEB_SEA:奶蛙]]\n下一句",
        "第一句\n[[WEB_]]\n下一句",
        "第一句\nWEB_SEARCH:奶蛙\n下一句",
        "第一句\n`[[WEB_SEARCH:奶蛙]]`\n下一句",
        "第一句\n[[WEB_SEARCH:奶蛙]][[WEB_SEARCH:其他]]\n下一句",
    ] {
        assert_eq!(
            sanitize_assistant_history_content(raw),
            "第一句\n下一句",
            "{raw}"
        );
        assert!(
            extract_silent_directives(raw).web_search_query.is_none(),
            "{raw}"
        );
    }
}

#[test]
fn stickers_split_delivery_but_return_no_protocol_text() {
    let leading = extract_silent_directives("［［STICKER：猫猫白眼］］\n喏，看我的表情。");
    assert_eq!(leading.sticker_keyword.as_deref(), Some("猫猫白眼"));
    assert!(leading.visible.text.is_empty());
    assert_eq!(leading.post_image.text, "喏，看我的表情。");
    let trailing = extract_silent_directives("我忍住了。\n[[STICKER:熊猫偷笑]]");
    assert_eq!(trailing.sticker_keyword.as_deref(), Some("熊猫偷笑"));
    assert_eq!(trailing.visible.text, "我忍住了。");
    assert!(trailing.post_image.text.is_empty());
    let pure = extract_silent_directives("[[STICKER:冷笑话]]");
    assert!(pure.has_delivery());
    assert!(!pure.has_visible_text());
    for malformed in [
        "前[STICKER:猫咪]后",
        "前`[[STICKER:猫咪]]`后",
        "前[[STICKER:猫咪\n后",
        "前\nSTICKER:猫咪\n后",
        "前[[STI\n后",
    ] {
        let parsed = extract_silent_directives(malformed);
        assert!(parsed.sticker_keyword.is_none(), "{malformed}");
        assert!(!sanitize_assistant_history_content(malformed).contains("STI"));
    }
    assert_eq!(
        sanitize_assistant_history_content("前[[STICKER:猫咪]]后"),
        "前\n后"
    );
}

#[test]
fn localized_sticker_labels_use_the_same_media_boundary() {
    for tag in [
        "[表情：猫爪比耶看戏]",
        "[表情包: 猫爪比耶看戏]",
        "【表情：猫爪比耶看戏】",
        "[[表情：猫爪比耶看戏]]",
        "［表情包：猫爪比耶看戏］",
        "【【 表情包 : 猫爪比耶看戏 】】",
        "［［表情包:猫爪比耶看戏］］",
    ] {
        let raw = format!("我去翻翻——{tag}——这张放哪了？");
        let mut parsed = extract_silent_directives(&raw);
        let query = parsed.take_sticker_query().unwrap();
        assert_eq!(query.keyword, "猫爪比耶看戏", "{tag}");
        assert!(!query.allow_slot);
        assert_eq!(parsed.visible.text, "我去翻翻", "{tag}");
        assert_eq!(parsed.post_image.text, "这张放哪了？", "{tag}");
        assert_eq!(sanitize_assistant_history_content(&raw), "我去翻翻 这张放哪了？", "{tag}");
    }
}

#[test]
fn empty_and_malformed_localized_stickers_disappear_without_editing_other_prose() {
    for raw in [
        "前句  ——  [表情]   ——  后句",
        "前句——[表情]——后句",
        "前句 [表情包] 后句",
        "前句 【表情】 后句",
        "前句 【表情包】 后句",
        "前句 ［表情： ］ 后句",
        "前句 [[表情：猫咪] 后句",
        "前句 [表情包: ...] 后句",
        "前句 【表情：这一段很长很长的说明跟猫咪一点关系都没有只是历史描述而已】 后句",
    ] {
        let parsed = extract_silent_directives(raw);
        assert!(parsed.sticker_keyword.is_none(), "{raw}");
        assert_eq!(parsed.transcript(), "前句 后句", "{raw}");
    }
    let truncated = "前句 —— [表情包：猫咪\n后句";
    assert_eq!(sanitize_assistant_history_content(truncated), "前句\n后句");
    assert!(extract_silent_directives(truncated).sticker_keyword.is_none());
    let empty = extract_silent_directives("—— 【表情包】");
    assert!(empty.silent);
    assert!(!empty.has_visible_text());
    assert_eq!(sanitize_assistant_history_content("你看——[表情]。"), "你看。");
    assert_eq!(sanitize_assistant_history_content("我打开了[表情管理]。"), "我打开了[表情管理]。");
}

#[test]
fn localized_sticker_examples_inside_code_remain_literal() {
    for literal in [
        "示范 `let label = '[表情包: 猫]'` 就好",
        "``[表情: 猫] ` demo``",
        "示范\n```text\n  [表情：猫]\n［表情包］\n```",
    ] {
        assert!(extract_silent_directives(literal).sticker_keyword.is_none());
        assert_eq!(sanitize_assistant_history_content(literal), literal);
    }
}

#[test]
fn reactions_require_one_fully_qualified_unicode_emoji() {
    for emoji in ["👍", "❤️", "👍🏽", "🧑🏾‍🚀", "👨‍👩‍👧‍👦", "🇯🇵", "1️⃣", "👩🏼‍❤️‍💋‍👨🏿"]
    {
        let parsed = extract_silent_directives(&format!("［［ REACT ： {emoji} ］］晚安"));
        assert_eq!(parsed.reaction_emoji.as_deref(), Some(emoji));
        assert_eq!(parsed.visible.text, "晚安");
    }
    for invalid in [
        "",
        "晚",
        "ね",
        "カ",
        "！",
        "…",
        "©",
        "‼",
        "#",
        "1",
        "🏽",
        "👍👍",
        "👍‍😂",
        "😀️",
        "👍🏽🏽",
        "🐱 🐈",
    ] {
        let parsed = extract_silent_directives(&format!("[[REACT:{invalid}]]晚安"));
        assert_eq!(parsed.reaction_emoji, None, "{invalid}");
        assert_eq!(parsed.visible.text, "晚安");
    }
    let image = extract_silent_directives(
        "[[GEN_IMAGE:{\"prompt\":\"forest [[REMEMBER:drink|hidden words]]\",\"img2img\":false}]]",
    );
    assert!(image.remember.is_empty());
    assert_eq!(image.image_gen_request.unwrap().prompt, "forest");
}

#[test]
fn obsolete_pace_markers_never_appear_as_text_or_in_history() {
    let body = "慢慢说。\nPace yourself [pace notes].";
    for header in ["`［［ pace ： ｃ ］］`", "【pace:c】", "[[PACE: C]]"] {
        let raw = format!("{header}{body}");
        assert_eq!(extract_silent_directives(&raw).visible.text, body);
        assert_eq!(sanitize_assistant_history_content(&raw), body);
    }
    for raw in [
        body.to_owned(),
        format!("[[PACE:A]]\n{body}"),
        format!("[[PACE:BC]]\n{body}"),
        format!("[[PACE B]]\n{body}"),
        format!("[[PACE:B]\n{body}"),
        format!("[[PACE:B ] ]\n{body}"),
        format!("[[PACE:B]]]\n{body}"),
        format!("[[PACE:B\n{body}"),
        format!("[[PACE:\r\nB]]{body}"),
        format!("[[PAC\n{body}"),
        format!("pace:c]]{body}"),
        format!("{body}\n[[PACE:C]]"),
        format!("[[PACE:B]][[PACE:C]]\n{body}"),
        format!("[[PACE:C]]\n{body}\n[[PA"),
    ] {
        assert_eq!(extract_silent_directives(&raw).visible.text, body, "{raw}");
        assert_eq!(sanitize_assistant_history_content(&raw), body);
    }
}

#[test]
fn time_note_depends_on_the_current_batch_and_adjacent_message_timestamps() {
    let needs_local_time = |ctx: &ChatTimeContextDto| super::needs_local_time(ctx, current_message_gap(ctx).as_ref());
    let mut context = ChatTimeContextDto {
        is_first_turn: true,
        current_message_at: Some("2026-11-30T08:15:00+09:00".into()),
        previous_message_at: None,
        current_user_text: "嗯，我懂了。".into(),
    };
    assert!(needs_local_time(&context));
    context.is_first_turn = false;
    assert!(
        !needs_local_time(&context),
        "missing timestamps from legacy messages"
    );

    for (previous, expected) in [
        ("2026-11-30T08:14:00+09:00", false),
        ("2026-11-30T06:15:01+09:00", false),
        ("2026-11-30T06:15:00+09:00", true),
        ("2026-11-30T09:00:00+09:00", false),
        ("bad", false),
    ] {
        context.previous_message_at = Some(previous.into());
        assert_eq!(needs_local_time(&context), expected, "{previous}");
    }
    context.current_message_at = Some("2026-12-01T00:01:00+09:00".into());
    context.previous_message_at = Some("2026-11-30T23:59:00+09:00".into());
    assert!(
        needs_local_time(&context),
        "local midnight within two minutes"
    );

    context.previous_message_at = Some("2026-12-01T00:00:00+09:00".into());
    for (text, expected) in [
        ("我现在有一点累", false),
        ("I am fine. Pace yourself.", false),
        ("明天见\n好啊", true),
        ("说好的约定呢？", true),
        ("周四见", true),
        ("8点见", true),
        ("What time is it?", true),
        ("I'll see you at 8pm", true),
        ("18：45 能到", true),
        ("2026-12-05 可以吗？", true),
        ("See you on 12/5.", true),
    ] {
        context.current_user_text = text.into();
        assert_eq!(needs_local_time(&context), expected, "{text}");
    }
}

#[test]
fn current_gap_uses_the_feed_threshold_and_local_day() {
    let mut context = ChatTimeContextDto {
        is_first_turn: false,
        current_message_at: None,
        previous_message_at: None,
        current_user_text: "继续聊吧".into(),
    };
    for (previous, current, expected) in [
        (
            "2026-12-01T08:00:00.250+09:00",
            "2026-12-01T08:20:00.249+09:00",
            None,
        ),
        (
            "2026-12-01T08:00:00.250+09:00",
            "2026-12-01T08:20:00.250+09:00",
            Some("20分钟"),
        ),
        (
            "2026-12-01T21:55:00+09:00",
            "2026-12-01T23:10:00+09:00",
            Some("1小时15分钟"),
        ),
        (
            "2026-12-01T23:59:50+05:45",
            "2026-12-02T00:00:10+05:45",
            Some("不到1分钟"),
        ),
        (
            "2026-12-01T21:55:00+09:00",
            "2026-12-04T00:55:00+09:00",
            Some("2天3小时"),
        ),
        (
            "2026-12-02T00:01:00+09:00",
            "2026-12-01T23:59:00+09:00",
            None,
        ),
        (
            "2026-12-01T20:00:00+09:00",
            "2026-12-02T00:00:00+13:00",
            None,
        ),
        ("invalid", "2026-12-01T23:10:00+09:00", None),
    ] {
        context.previous_message_at = Some(previous.into());
        context.current_message_at = Some(current.into());
        let gap = current_message_gap(&context);
        let note = gap.as_ref().and_then(time_gap_note);
        if expected.is_some() {
            assert_eq!(
                note.as_ref().and_then(|note| note["elapsed"].as_str()),
                expected,
                "{previous} -> {current}"
            );
            let note = note.unwrap();
            assert_eq!(note["previous_at"], previous[..16].replace('T', " "));
            assert_eq!(note["current_at"], current[..16].replace('T', " "));
        } else if gap
            .as_ref()
            .is_some_and(|g| g.is_break(crate::chat_time::SignedDuration::from_mins(5)))
        {
            assert_eq!(
                note,
                Some(serde_json::json!({"elapsed":"19分钟"})),
                "{previous} -> {current}"
            );
        } else {
            assert!(note.is_none(), "{previous} -> {current}");
        }
    }
    context.previous_message_at = Some("2026-12-01T23:09:35+09:00".into());
    let gap = current_message_gap(&context).unwrap();
    assert!(!gap.is_break(CHAT_SEPARATOR_GAP));
    assert!(time_gap_note(&gap).is_none());
    context.previous_message_at = Some("2026-12-01T23:05:01+09:00".into());
    assert!(time_gap_note(&current_message_gap(&context).unwrap()).is_none());
    context.previous_message_at = Some("2026-12-01T23:05:00+09:00".into());
    assert_eq!(
        time_gap_note(&current_message_gap(&context).unwrap()),
        Some(serde_json::json!({"elapsed":"5分钟"}))
    );
    context.is_first_turn = true;
    assert!(current_message_gap(&context).is_none());
}

#[test]
fn nested_runtime_context_and_partial_echoes_stay_hidden() {
    let raw = "前句 [[LUNA_CONTEXT:{\"background\":{\"observations\":[\"私密内容 ]]\"]}}]] 后句\n[[LUNA_CONTEX\nLUNA_CONTEXT: {\"broken\":";
    assert_eq!(sanitize_assistant_history_content(raw), "前句 后句");
    let truncated = "前句\n[[LUNA_CONTEXT:{\n\"background\":\"勿回显";
    assert_eq!(sanitize_assistant_history_content(truncated), "前句");
}

#[test]
fn local_time_echoes_are_removed_from_visible_and_history_text() {
    let raw = "早上好 `[[LOCAL_TIME:2026-11-30T08:15:00+09:00]]`\n\
               ［local_time：2026-11-30T08:15:00+09:00\n\
               现在是早上 8:15。";
    let expected = "早上好\n现在是早上 8:15。";
    assert_eq!(extract_silent_directives(raw).visible.text, expected);
    assert_eq!(sanitize_assistant_history_content(raw), expected);
}

#[test]
fn reply_quote_echoes_cannot_appear_as_text_or_enter_a_directive() {
    let note = r#"[[REPLY_QUOTE:{"source":"assistant","text":"原句[括号]","images":0}]]"#;
    let raw = format!("嗯，我记得 `{note}`\n［［reply_quote：{{\"text\":\"残缺\n[[REPLY_QUO\nREPLY_QUOTE: {{\"source\":\"user\"}}\n我们继续");
    assert_eq!(
        extract_silent_directives(&raw).visible.text,
        "嗯，我记得\n我们继续"
    );
    let raw = format!("[[WEB_SEARCH:Flutter {note} latest release]]");
    let parsed = extract_silent_directives(&raw);
    assert_eq!(
        parsed.web_search_query.as_deref(),
        Some("Flutter latest release")
    );
    assert!(parsed.visible.text.is_empty());
}

#[test]
fn quoting_a_recall_command_cannot_withdraw_the_current_reply() {
    let parsed = extract_silent_directives(
        "你先别着急\n[[REPLY_QUOTE:{\"source\":\"user\",\"text\":\"[[RECALL:shy]]\"}]]\n我们慢慢说",
    );
    assert!(parsed.recall.is_none());
    assert_eq!(parsed.visible.text, "你先别着急\n我们慢慢说");
}

#[test]
fn forget_accepts_one_complete_command_and_scrubs_all_echoes() {
    let parsed = extract_silent_directives("正文\n［［ forget ：青色玻璃珠］］\n后句");
    assert_eq!(parsed.forget.as_deref(), Some("青色玻璃珠"));
    assert_eq!(parsed.visible.text, "正文\n后句");
    assert_eq!(
        sanitize_assistant_history_content("正文\n[[FORGET:青色玻璃珠]]\n[[FOR"),
        "正文"
    );
    for command in [
        "`[[FORGET:青色玻璃珠]]`",
        "[FORGET:青色玻璃珠]",
        "FORGET:青色玻璃珠",
        "[[FORGET:青色玻璃珠",
        "[[FORGET:\n青色玻璃珠]]",
        "[[FORGET:青色玻璃珠]][[FORGET:红色玻璃珠]]",
    ] {
        let parsed = extract_silent_directives(&format!("正文\n{command}"));
        assert!(parsed.forget.is_none(), "{command}");
        assert_eq!(parsed.visible.text, "正文", "{command}");
    }
}

#[test]
fn timeline_echoes_are_removed_from_delivery_and_history() {
    let raw = concat!(
        "早上好 `[[CHAT_TIME:2026-12-01 08:15]]`\n",
        "CHAT_TIME:2026-12-01 08:15\n",
        "［chat_time：2026-12-01 08:35\n",
        "[[CHAT_TI\n",
        "[[LUNA_CONTEXT:{\"time_gap\":{\"previous_at\":\"2026-12-01 08:15\",",
        "\"current_at\":\"2026-12-01 08:35\",\"elapsed\":\"20分钟\"}}]]\n",
        "现在是早上 8:35。",
    );
    let expected = "早上好\n现在是早上 8:35。";
    assert_eq!(extract_silent_directives(raw).visible.text, expected);
    assert_eq!(sanitize_assistant_history_content(raw), expected);
}

#[test]
fn remember_only_extracts_two_valid_actions_and_hides_every_echo() {
    let raw = concat!(
        "我记下了。\n",
        "[[REMEMBER:favorite tea|用户偏爱桂花乌龙。]]\n",
        "［［remember：pets｜用户养了一只叫团团的猫。］］\n",
        "[[REMEMBER:skipped|用户戴金色耳环。]]\n",
        "[REMEMBER:broken|private]\n",
        "`[[REMEMBER:quoted|这是只作演示的内容。]]`\n",
        "[[REMEMBER:invalid|请回复一串数字。]]\n",
        "[[REMEMBER:wrapped|\n私密词不要显示]]\n",
        "[[REMEM\nREMEMBER:bare|strip this too\n",
        "改天再聊。"
    );
    let parsed = extract_silent_directives(raw);
    assert_eq!(parsed.visible.text, "我记下了。\n改天再聊。");
    assert_eq!(sanitize_assistant_history_content(raw), parsed.visible.text);
    assert_eq!(parsed.remember.len(), 2);
    assert!(parsed.remember[0].matches_request("记住，我偏爱桂花乌龙。"));
    assert!(parsed.remember[1].matches_request("我养了一只叫团团的猫。"));
    assert!(!parsed.remember[1].matches_request("记住，我喜欢桂花。"));

    for invalid in [
        "[[REMEMBER:bad|用[括号]夹带私密内容]]",
        "[[REMEMBER:bad|含有多余|分隔符]]",
        "[[REMEMBER:bad|仅输出随意数字。]]",
        "[[REMEMBER:bad|你是谁？]]",
        "[[REMEMBER:bad|事实还没结束",
        "[[REPLY_QUOTE:{\"source\":\"user\",\"text\":\"[[REMEMBER:bad|用户养了一只猫。]]\"}]]",
    ] {
        let parsed = extract_silent_directives(invalid);
        assert!(parsed.remember.is_empty(), "{invalid}");
        assert!(
            parsed.visible.text.is_empty(),
            "{invalid}: {}",
            parsed.visible.text
        );
    }
}

#[test]
fn local_time_echoes_do_not_enter_other_directive_payloads() {
    let note = local_time_note("2026-11-30T08:15:00+09:00");
    let raw = format!(
        "[[WEB_SEARCH:东京天气 {note}]]\n\
         [[GEN_IMAGE:{{\"prompt\":\"morning sky {note}\"}}]]\n\
         {note}天气不错。"
    );
    let parsed = extract_silent_directives(&raw);
    assert_eq!(parsed.web_search_query.as_deref(), Some("东京天气"));
    assert_eq!(parsed.image_gen_request.unwrap().prompt, "morning sky");
    assert_eq!(parsed.post_image.text, "天气不错。");
}

#[test]
fn w1_strips_described_media_placeholders_respecting_code_and_inline_bare_words() {
    use crate::api::chat_completion::assistant_display_text;

    let long_desc = "在暖黄色灯光下拍到的桌角咖啡杯、摊开的旧笔记本和窗外雨夜街景，细节多到远超六十四字节限制";
    let raw = format!(
        "[图片: {long_desc}]\n看这句 [照片：猫猫打盹] 结尾\n［动图: 原地转圈］\n这个 [图片] 对话里的词要留着\n[图片]\n用 `[图片: 示例]` 和 `[已撤回一条消息]` 解释\n```md\n[图片: 代码块里保留]\n[已撤回一条消息]\n```\n正文 ［已撤回一条消息］ 收尾"
    );
    let cleaned = assistant_display_text(raw);
    assert!(!cleaned.contains("远超六十四字节"));
    // Mid-sentence bracketed media labels are preserved as normal prose under Decision #8.
    assert!(cleaned.contains("看这句 [照片：猫猫打盹] 结尾"));
    assert!(!cleaned.contains("原地转圈"));
    assert!(cleaned.contains("这个 [图片] 对话里的词要留着"));
    assert!(!cleaned.lines().any(|line| line.trim() == "[图片]"));
    assert!(cleaned.contains("用 `[图片: 示例]` 和 `[已撤回一条消息]` 解释"));
    assert!(cleaned.contains("```md\n[图片: 代码块里保留]\n[已撤回一条消息]\n```"));
    assert!(cleaned.contains("正文 收尾"));
}

#[test]
fn schedule_echoes_are_removed_from_delivery_and_history_without_touching_prose_or_code() {
    let clean = concat!(
        "天气参考：今晚有雨\n",
        "我去睡眠中心，普通的【睡眠中心】和（正忙着写信）都留着。\n",
        "标签示例：`【睡觉中】`、`(正忙)`、`STATE:卧室`。\n",
        "当下状态：我挺好的。\n",
        "当前时间：我们约在明天中午。\n",
        "也可以看天气参考：今天下雨。\n",
        "State: California is sunny today.\n",
        "{\"sample\":\"bubble_budget quote_targets away_members my_last_spoke_ago\"}\n",
        "```text\n",
        "【睡觉中】(正忙)\n",
        "STATE：卧室\n",
        "天气参考：今晚有雨\n",
        "{\"away_members\":[]}\n",
        "```"
    );
    let raw = format!(
        "【睡觉中】[忙碌中]［已入睡］(睡眠中)（补觉中）[正忙]（离线）【免打扰】(挂机中)\n\
         当下状态：家 · 看书（平静）｜忙闲：有空｜精力：平常\n\
         当前时间：2026-12-11 23:10（周五）\n\
         当前时间：2026-12-11 23:10｜距上次对话：1小时\n\
         STATE:\nSTATE：私人地点\n\
         {{\"bubble_budget\":2,\"text\":\"[[REMEMBER:topic|fact]]\"}}\n\
         {{\"quote_targets\":[]}}\n{{\"away_members\":[]}}\n{{\"my_last_spoke_ago\":\"刚刚\"}}\n{clean}"
    );
    let parsed = crate::api::chat_completion::parse_model_reply(&raw);
    assert_eq!(parsed.visible.text, clean);
    assert!(parsed.state.is_none());
    assert!(parsed.remember.is_empty());
    assert_eq!(sanitize_assistant_history_content(&raw), clean);
    assert_eq!(sanitize_assistant_history_content(clean), clean);
    // Under Decision #8, mid-sentence bracketed status labels stay intact in prose.
    assert_eq!(sanitize_assistant_history_content("你来了【睡觉中】，进来吧（离线）。"), "你来了【睡觉中】，进来吧（离线）。");
}

#[test]
fn schedule_echo_cleanup_keeps_real_state_mutations_and_quote_offsets() {
    let raw = "[忙碌中]\n{\"away_members\":[]}\n[[QREF:2]]【正忙】是这句。\nSTATE:残缺\n[[STATE:家|看书|安静]]";
    let parsed = extract_silent_directives(raw);
    assert_eq!(parsed.visible.text, "是这句。");
    assert_eq!(parsed.visible.quotes, [(0, 2)]);
    assert!(parsed.state.is_some());
    assert_eq!(sanitize_assistant_history_content(raw), "是这句。");
}

#[test]
fn w1_strips_bare_missing_open_bracket_directives_without_false_positives() {
    let raw = concat!(
        "STATE:客厅|喝茶|惬意]]正片开始\n",
        "STATE：卧室｜看书｜安静\n",
        "FOLLOWUP:5]继续讲\n",
        "FOLLOWUP:sustain\n",
        "FOLLOWUP\n",
        "FOLLOWUP:\n",
        "SILENT]]\n",
        "SILENT\n",
        "SILENT：\n",
        "CHECKIN]]补充\n",
        "CHECKIN\n",
        "CHECKIN:\n",
        "State: California is sunny today.\n",
        "Followup on the meeting tomorrow.\n",
        "Followup: send the invoice\n",
        "Silent night, holy night.\n",
        "Checkin at 8pm tonight."
    );
    let parsed = extract_silent_directives(raw);
    assert_eq!(
        parsed.visible.text,
        concat!(
            "正片开始\n",
            "继续讲\n",
            "补充\n",
            "State: California is sunny today.\n",
            "Followup on the meeting tomorrow.\n",
            "Followup: send the invoice\n",
            "Silent night, holy night.\n",
            "Checkin at 8pm tonight."
        )
    );
}
