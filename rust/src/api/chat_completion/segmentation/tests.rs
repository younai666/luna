use super::super::{parse_model_reply, strip_thinking_blocks, ChatTurnInput, ReplyTargetInput};
use super::*;

fn quote_turns() -> [ChatTurnInput; 1] {
    let content = "第一条\n第二条\n第三条";
    [ChatTurnInput {
        role: "user".into(),
        content: content.into(),
        images: vec![],
        message_times: None,
        reply_quotes: None,
        bubbles: None,
        reply_targets: Some(
            [
                ("older", "第一条"),
                ("middle", "第一条\n第二条"),
                ("newest", content),
            ]
            .into_iter()
            .map(|(id, prefix)| ReplyTargetInput {
                message_id: id.into(),
                after_bytes: prefix.len() as u32,
                photo_index: None,
            })
            .collect(),
        ),
    }]
}

fn plan(raw: &str) -> ReplyPlan {
    let parsed = parse_model_reply(raw);
    ReplyPlan::new(
        parsed.visible,
        parsed.post_image,
        parsed.image_quote_slot,
        parsed.image_gen_request.is_some(),
        parsed.recall,
    )
}

fn mapped_quotes(raw: &str) -> Delivery {
    plan(raw).finish(&ReplyTargets::new(&quote_turns(), None))
}

fn segment_quote(index: Option<u32>, id: &str) -> ReplySegmentQuoteDto {
    ReplySegmentQuoteDto {
        segment_index: index,
        message_id: id.into(),
    }
}

#[test]
fn per_segment_quotes_follow_the_marked_bubble_and_deduplicate_sources() {
    let Delivery {
        segments,
        reply_text: text,
        segment_quotes: refs,
        ..
    } = mapped_quotes(
        "开场\n[[QREF:2]] 第二段！\n[[QREF:2]]同一来源\n\
         [[QREF:8]]不存在\n[[QREF:1]]末段。\n[[QREF:3]]超过上限",
    );
    assert_eq!(
        segments,
        ["开场", "第二段！", "同一来源", "不存在", "末段", "超过上限"]
    );
    assert_eq!(text, "开场\n第二段！\n同一来源\n不存在\n末段。\n超过上限");
    assert_eq!(
        refs,
        [
            segment_quote(Some(1), "middle"),
            segment_quote(Some(4), "newest")
        ]
    );

    let Delivery { segments, segment_quotes: refs, .. } = mapped_quotes(
        "开场\n[[QREF:1]]。\n第二段 [[QREF:2]]\n\x60\x60\x60\n[[QREF:3]]example\n\x60\x60\x60\n末段",
    );
    assert_eq!(
        segments,
        [
            "开场",
            "第二段",
            "\x60\x60\x60\nexample\n\x60\x60\x60",
            "末段"
        ]
    );
    assert!(refs.is_empty());
}

#[test]
fn local_quote_stays_with_first_child_and_legacy_id_matches_first_delivery() {
    let source = "等等我呀，我刚拿好钥匙，这就下楼啦！";
    let result = mapped_quotes(&format!("[[QREF:2]]{source}"));
    assert_eq!(
        result.segments,
        ["等等我呀", "我刚拿好钥匙", "这就下楼啦！"]
    );
    assert_eq!(result.reply_text, source);
    assert_eq!(result.segment_quotes, [segment_quote(Some(0), "middle")]);
    assert_eq!(result.reply_to_message_id.as_deref(), Some("middle"));
    let image = mapped_quotes(
        "[[QREF:1]][[GEN_IMAGE:{\"prompt\":\"winter photo\"}]]\n[[QREF:2]]接下来看这里",
    );
    assert_eq!(image.reply_to_message_id.as_deref(), Some("newest"));
    assert_eq!(
        image.segment_quotes,
        [
            segment_quote(None, "newest"),
            segment_quote(Some(0), "middle")
        ]
    );
}

#[test]
fn quote_offsets_follow_photo_and_recall_boundaries() {
    let Delivery {
        segments,
        post_image_segments: post,
        segment_quotes: refs,
        ..
    } = mapped_quotes(
        "开场\n[[QREF:2]][[GEN_IMAGE:{\"prompt\":\"winter photo\",\"img2img\":false}]]\n\
         [[QREF:1]]照片之后",
    );
    assert_eq!(segments, ["开场"]);
    assert_eq!(post, ["照片之后"]);
    assert_eq!(
        refs,
        [
            segment_quote(None, "middle"),
            segment_quote(Some(1), "newest")
        ]
    );

    let Delivery {
        segments,
        segment_quotes: refs,
        recall_directive: recall,
        ..
    } = mapped_quotes("[[QREF:1]]看看\n[[QREF:2]]明天见\n[[RECALL:typo]]\n[[QREF:3]]我是说下周见");
    assert_eq!(segments, ["看看", "我是说下周见"]);
    assert_eq!(recall.unwrap().preceding_segments, 1);
    assert_eq!(
        refs,
        [
            segment_quote(Some(0), "newest"),
            segment_quote(Some(1), "older")
        ]
    );
}

#[test]
fn local_split_preserves_authored_bubbles_and_expressive_punctuation() {
    let raw = "<think>internal plan</think>晚风好温柔呀！你今天累不累？\n我去给你倒杯热茶...顺便看看 https://example.org/v1 哦。";
    assert_eq!(
        local_bubbles(&strip_thinking_blocks(raw)),
        [
            "晚风好温柔呀！你今天累不累？",
            "我去给你倒杯热茶...顺便看看 https://example.org/v1 哦。"
        ]
    );
    assert_eq!(
        local_bubbles("我在呢！今天想聊什么？\n再想想..."),
        ["我在呢！今天想聊什么？", "再想想..."]
    );
    let code = "```rust\nlet x = 3.14;\nprintln!(\"{x}!\");\n```";
    assert_eq!(
        local_bubbles(&format!("给你：\n{code}\n拿去试试！")),
        ["给你：", code, "拿去试试！"]
    );
    let endings = "逗号，\ncomma,\n句号。\n重复。。\n感叹！\nWow!\n真的吗？\nReally?\n好呀～\nAlright~\n等等…\nAgain...\nEnglish.";
    assert_eq!(
        local_bubbles(endings),
        [
            "逗号",
            "comma",
            "句号",
            "重复。。",
            "感叹！",
            "Wow!",
            "真的吗？",
            "Really?",
            "好呀～",
            "Alright~",
            "等等…",
            "Again...",
            "English"
        ]
    );
    let code = "```python\nif True:\n    print(1)\n\n    print(2)\n```";
    assert_eq!(parse_model_reply(code).visible.text, code);
    let list = "- one\n  - nested\n\n- two";
    assert_eq!(local_bubbles(list), [list]);
    assert_eq!(parse_model_reply(list).visible.text, list);
}

#[tokio::test]
async fn quotes_after_a_photo_use_final_text_indices_and_keep_the_legacy_transcript() {
    let pre = "先沿着巷口的小路慢慢走过来，然后抬头看看那盏亮着的灯，马上就能看见我啦！";
    let post = "我把桌上的东西都收起来了，刚刚又换了一盏暖色的小灯，你看看是不是舒服多啦？";
    let mut plan = plan(&format!(
        "[[QREF:1]]{pre}\n[[GEN_IMAGE:{{\"prompt\":\"photo\"}}]]\n[[QREF:2]]{post}"
    ));
    plan.refine(None, |input| async move {
        assert_eq!(
            serde_json::from_str::<Vec<String>>(&input).unwrap(),
            [pre, post]
        );
        let slices: Vec<_> = pre
            .split_inclusive('，')
            .chain(post.split_inclusive('，'))
            .collect();
        Some(serde_json::to_string(&slices).unwrap())
    })
    .await;
    let delivery = plan.finish(&ReplyTargets::new(&quote_turns(), None));
    assert_eq!(delivery.reply_text, format!("{pre}\n{post}"));
    assert_eq!(delivery.segments.len(), 3);
    assert_eq!(delivery.post_image_segments.len(), 3);
    assert_eq!(
        delivery.segment_quotes,
        [
            segment_quote(Some(0), "newest"),
            segment_quote(Some(3), "middle")
        ]
    );
    assert_eq!(delivery.reply_to_message_id.as_deref(), Some("newest"));
}
