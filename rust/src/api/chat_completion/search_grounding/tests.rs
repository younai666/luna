use super::{plan as plan_current, *};
use crate::api::chat_completion::{ChatImageInput, ReplyQuoteInput};

fn turn(role: &str, text: &str) -> ChatTurnInput {
    ChatTurnInput {
        role: role.into(),
        content: text.into(),
        images: vec![],
        reply_targets: None,
        message_times: None,
        reply_quotes: None,
        bubbles: None,
    }
}

fn plan(turns: &[ChatTurnInput]) -> Option<Lookup> {
    plan_current(turns, &turns.last()?.content)
}

fn query(turns: &[ChatTurnInput]) -> SearchQuery {
    let Some(Lookup::Explicit(query) | Lookup::Automatic(query)) = plan(turns) else {
        panic!("expected a search")
    };
    query
}

#[test]
fn screenshots_preserve_exact_terms_through_corrections_and_media() {
    let fish = turn("user", "去搜八股鱼");
    assert_eq!(
        query(std::slice::from_ref(&fish)).exact_subject.as_deref(),
        Some("八股鱼")
    );
    let answer = turn("assistant", "八股文就是以前八股考试的文章");
    let corrected = turn("user", "我说的是八股鱼，不是八股文");
    let lookup = query(&[fish, answer, corrected]);
    assert_eq!(lookup.keywords, "八股鱼");
    assert!(lookup.refresh);

    let mut photo = turn("assistant", "给你看刚才那张图");
    photo.images.push(ChatImageInput {
        mime_type: "image/png".into(),
        base64_data: "YQ==".into(),
        file_path: None,
        is_sticker: None,
        source_message_id: None,
    });
    let meme = turn("user", "冷崩冷崩一冷崩，我这窝囊的前半生");
    let ask = turn("user", "你跟不上时代了我看，你去搜一下这是什么梗");
    let lookup = query(&[meme.clone(), photo.clone(), ask.clone()]);
    assert_eq!(lookup.exact_subject.as_deref(), Some("冷崩冷崩一冷崩"));
    let merged = turn("user", "冷崩冷崩一冷崩，我这窝囊的前半生\n帮我搜这个梗");
    assert_eq!(
        query(&[merged]).exact_subject.as_deref(),
        Some("冷崩冷崩一冷崩")
    );
    let question = turn("user", "你知道冷崩冷崩一冷崩是什么梗吗？");
    assert_eq!(
        query(&[question]).exact_subject.as_deref(),
        Some("冷崩冷崩一冷崩")
    );
    let fabricated = turn("assistant", "汽修师傅干活那种视频");
    let correction = turn("user", "你搜错了，这是东北人那一套，再搜索");
    let lookup = query(&[meme, photo, ask, fabricated, correction]);
    assert_eq!(lookup.exact_subject.as_deref(), Some("冷崩冷崩一冷崩"));
    assert_eq!(lookup.keywords, "冷崩冷崩一冷崩 东北人");
    assert!(lookup.refresh);
}

#[test]
fn scoped_search_uses_quoted_subject_and_ignores_ordinary_chat() {
    let older = turn("user", "八股鱼");
    let mut ask = turn("user", "去推特搜这个梗");
    ask.reply_quotes = Some(vec![ReplyQuoteInput {
        source: ReplyQuoteSource::User,
        after_bytes: 0,
        text: "冷崩冷崩一冷崩".into(),
        image_count: 0,
        target_message_id: None,
        speaker_name: None,
    }]);
    let lookup = query(&[older, ask]);
    assert_eq!(lookup.exact_subject.as_deref(), Some("冷崩冷崩一冷崩"));
    assert_eq!(lookup.platform, Some(SocialPlatform::X));
    assert_eq!(
        query(&[turn("user", "B站搜八股鱼")]).platform,
        Some(SocialPlatform::Bilibili)
    );
    assert_eq!(
        query(&[turn("user", "去抖音搜我这窝囊的前半生")]).platform,
        Some(SocialPlatform::Douyin)
    );
    for text in ["我今天好累想抱抱", "搜索功能怎么用", "不要搜索这个梗"] {
        assert!(plan(&[turn("user", text)]).is_none(), "{text}");
    }
    assert!(matches!(
        plan(&[turn("user", "查一下这个梗")]),
        Some(Lookup::MissingSubject)
    ));
}

#[test]
fn a_later_negation_stops_earlier_searches_and_realtime_fallback() {
    for text in [
        "搜一下六花什么梗，别搜了",
        "今天北京天气，不用搜",
        "Search for AI news, please don't search after all",
    ] {
        let turns = [turn("user", text)];
        assert!(plan(&turns).is_none(), "{text}");
        assert!(lookup_suppressed(text), "{text}");
    }
    let resumed = [turn("user", "别搜旧消息，搜八股鱼")];
    assert_eq!(query(&resumed).keywords, "八股鱼");
    assert!(!lookup_suppressed(&resumed[0].content));
}

#[test]
fn stripping_an_empty_ascii_phrase_leaves_all_bytes_untouched() {
    assert_eq!(
        subject::strip_ascii_phrase_ci("中 word - MIXED", ""),
        "中 word - MIXED"
    );
}

#[test]
fn private_recall_does_not_send_a_lookup_without_an_explicit_public_subject() {
    for text in [
        "我之前跟你说过，谁拿走了那张绿色公交票？",
        "帮我查一下我跟你提过的那张车票。",
        "你还记得我之前跟你聊过的那个梗吗？",
    ] {
        assert!(plan(&[turn("user", text)]).is_none(), "{text}");
    }
    let mixed = turn("user", "你还记得我的车票吗？另外，去B站搜八股鱼");
    let search = query(&[mixed]);
    assert_eq!(search.platform, Some(SocialPlatform::Bilibili));
    assert_eq!(search.keywords, "八股鱼");
}

#[test]
fn weekday_weather_can_prefetch_a_public_city() {
    let current = "查苏州周六天气";
    let turns = [turn("user", current)];
    // Native-tool sessions leave text weather queries to the model's tool call,
    // while the underlying directive planner still normalizes the public city.
    assert!(plan_preflight_for_tools(&turns, current).is_none());
    let Some(Lookup::Explicit(query)) = plan(&turns) else {
        panic!("explicit weekday weather did not normalize");
    };
    assert_eq!(query.keywords, "苏州 天气");
}

#[test]
fn a_pasted_public_link_stays_readable_alongside_a_chat_reference() {
    let args = serde_json::json!({"url": "https://example.org/guide"});
    for current in [
        "上次说好的预算，看看这篇 https://example.org/guide",
        "你还记得我的预算吗？看看这篇 https://example.org/guide",
    ] {
        let turns = [turn("user", current)];
        let Some(NativeLookup::Public(Lookup::Article(url))) = plan_preflight_for_tools(&turns, current) else {
            panic!("the authored public link should remain fast-pathed: {current}");
        };
        assert_eq!(url.as_str(), "https://example.org/guide");
        assert!(matches!(from_read_url_tool(&args, current, &turns), ToolDecision::Run(SearchTarget::Article(approved)) if approved == url));
    }

    for current in [
        "你还记得我的预算吗？看看这篇 https://example.org/guide，算了不用搜",
        "你还记得我的预算吗？看看这篇 https://example.org/guide，算了不用看了",
        "你还记得我的预算吗？看看这篇 https://example.org/guide，请不要打开",
    ] {
        let turns = [turn("user", "看看这篇 https://example.org/guide"), turn("user", current)];
        assert!(plan_preflight_for_tools(&turns, current).is_none(), "{current}");
        assert!(matches!(from_read_url_tool(&args, current, &turns), ToolDecision::Blocked(_)), "{current}");
    }
}

#[test]
fn weather_from_chat_refuses_ambiguous_places_and_detailed_addresses() {
    let current = "上次说的地方周六会下雨吗";
    let turns = [turn("user", current)];
    assert!(matches!(plan_preflight_for_tools(&turns, current), Some(NativeLookup::WeatherFromMemory)));
    let args = serde_json::json!({"query": "苏州周六天气", "category": "weather"});
    for other in [
        "准备去南京",
        "也有可能去常州市",
        "也有可能去昆山市",
        "也有可能去江苏省常州市武进区",
        "准备去苏州市和常州市",
        "准备去苏州和常州市",
        "准备去苏州市和和田市",
        "也有可能去内蒙古自治区和林格尔县",
    ] {
        let memory = DialogueContext {
            observations: vec!["准备去苏州".into(), other.into()],
            ..Default::default()
        };
        assert!(matches!(
            from_web_search_tool(&args, current, &turns, &memory),
            ToolDecision::Blocked(reason) if reason.contains("多座城市")
        ), "{other}");
    }

    let memory = DialogueContext {
        observations: vec!["准备去苏州市和江苏省苏州市".into()],
        ..Default::default()
    };
    assert!(matches!(
        from_web_search_tool(&args, current, &turns, &memory),
        ToolDecision::Run(SearchTarget::Query(query)) if query.keywords == "苏州 天气"
    ));

    let taint = MemoryTaintContext {
        tainted: true,
        memory_lines: vec!["[ref: msg:fixture:2] 2026-12-23 · 对方说「和你约在苏州」".into()],
    };
    assert!(matches!(
        from_web_search_tool_with_taint(&args, current, &turns, &memory, &taint),
        ToolDecision::Run(SearchTarget::Query(query)) if query.keywords == "苏州 天气"
    ));
    let address = serde_json::json!({"query": "苏州市桐泾路88号周六天气", "category": "weather"});
    assert!(matches!(
        from_web_search_tool_with_taint(&address, current, &turns, &memory, &taint),
        ToolDecision::Blocked(_)
    ));
}

#[test]
fn recent_international_news_is_routed_even_without_a_search_imperative() {
    let planned = query(&[turn("user", "近期外网 Anthropic AI 热点新闻")]);
    assert!(planned.keywords.contains("Anthropic"));
    assert!(planned.exact_subject.is_none());
    let Some(Lookup::Automatic(planned)) = from_directive(
        "最近AI新闻",
        "最近AI新闻怎么样？",
        &[],
        &DialogueContext::default(),
    ) else {
        panic!("expected news query")
    };
    assert!(planned.exact_subject.is_none());
}

#[test]
fn live_version_questions_keep_their_subject_and_crosscheck_follows_user_turn() {
    let first = turn("user", "What is the latest stable Python version and when was it released? Cross-check and verify.");
    let query_text = query(&[first]).keywords;
    assert!(query_text.contains("Python"));
    assert!(query_text.contains(&current_date_ymd()[..4]));
    assert!(!query_text.to_ascii_lowercase().contains("cross-check"));
    let older = turn("user", "Rust 最新稳定版本是什么？");
    let answer = turn("assistant", "我不太确定");
    let again = turn("user", "Search again and verify");
    assert!(query(&[older, answer, again]).keywords.contains("Rust"));
}

#[test]
fn casual_mentions_never_take_the_fast_path() {
    for text in [
        "你还会主动关心我天气呀 宝宝",
        "今天下雨好烦",
        "今天下雨",
        "今天北京下雨",
        "这啥梗啊哈哈哈",
        "这个梗是什么哈哈",
        "这是什么梗？哈哈哈",
        "今天股价把我看笑了",
        "汇率这东西真烦",
        "今天热搜又把我看累了",
        "我觉得美元兑日元汇率好离谱",
        "最新版本折腾得我好累",
        "你查资料很快嘛",
        "搜到一个好好笑的视频",
        "Search is useful.",
        "I love this meme",
        "New York weather makes me sleepy",
        "Wikipedia is handy",
        "维基百科真好用",
        "weather in My Heart",
        "那个烦人的城市天气",
    ] {
        assert!(plan(&[turn("user", text)]).is_none(), "{text}");
    }

    let packed = [turn("user", "去搜八股鱼\n今天下雨好烦")];
    assert!(plan_current(&packed, "今天下雨好烦").is_none());
    let packed = [turn("user", "不用搜\n搜一下八股鱼")];
    assert_eq!(query_for_live_test(&packed).unwrap().keywords, "八股鱼");
    assert!(lookup_suppressed("不用搜"));
    assert!(!lookup_suppressed("搜一下八股鱼"));
    assert_eq!(
        query(&[turn("user", "你能帮我查一下八股鱼吗？")]).keywords,
        "八股鱼"
    );
}

#[test]
fn realtime_fast_path_requires_a_public_location_or_named_slot() {
    for (text, keyword) in [
        ("今天北京天气怎么样？", "北京"),
        ("东京明天会下雨吗？", "东京"),
        ("New York weather today", "New York"),
        ("美元兑日元汇率是多少？", "美元兑日元"),
        ("现在AAPL股价多少？", "AAPL"),
        ("今日微博热搜", "微博"),
    ] {
        let turns = [turn("user", text)];
        let Some(Lookup::Automatic(planned)) = plan(&turns) else {
            panic!("expected automatic lookup for {text}");
        };
        assert!(planned.keywords.contains(keyword));
    }
    let coarse = query(&[turn("user", "无锡惠山区新街家园18号未来24小时天气")]);
    assert_eq!(coarse.keywords, "无锡惠山区 天气");
    for query in [
        "这里的天气",
        "天气怎么样",
        "今天下雨吗？",
        "股价多少？",
        "今天热搜",
        "汇率是多少？",
        "今天的美元汇率",
        "我美元兑日元汇率",
        "府前路15号天气",
    ] {
        assert!(plan(&[turn("user", query)]).is_none(), "{query}");
    }
}

#[test]
fn fresh_meme_niche_and_news_routes_keep_authored_entities() {
    let meme = query(&[turn("user", "最近火起来的奶蛙是什么梗？")]);
    assert_eq!(meme.exact_subject.as_deref(), Some("奶蛙"));
    assert_eq!(meme.keywords, "奶蛙是什么梗");
    let traditional = query(&[turn("user", "「滑鏟」是什麼梗？")]);
    assert_eq!(traditional.exact_subject.as_deref(), Some("滑鏟"));
    let niche = query(&[turn("user", "《Animal Well》的隐藏兔子怎么触发？")]);
    assert_eq!(niche.exact_subject.as_deref(), Some("Animal Well"));
    assert!(niche.keywords.contains("隐藏兔子"));
    let news = query(&[turn("user", "今天 Nintendo Direct 发布会有什么进展？")]);
    assert!(news.keywords.contains("Nintendo Direct"));
    assert!(news.keywords.contains(&current_date_ymd()[..4]));
    assert!(!news.keywords.contains("有什么进展"));
    assert!(news.exact_subject.is_none());
}

#[test]
fn sticker_captions_cannot_supply_search_intent_entities_or_urls() {
    let empty = DialogueContext::default();
    for text in [
        "[表情包: 今天中国的热点新闻]",
        "[表情包: 奶蛙是什么梗？]",
        "[表情包: 帮我搜索 Python 最新稳定版本]",
        "[表情包: https://example.org/article]",
        "笑死\n[表情包: 搜一下奶蛙]",
    ] {
        let turns = [turn("user", text)];
        assert!(plan(&turns).is_none(), "{text}");
        assert!(
            from_directive("奶蛙 网络梗", text, &turns, &empty).is_none(),
            "{text}"
        );
    }
    let older = [turn("user", "[表情包: 《Animal Well》隐藏机制]")];
    assert!(from_directive("Animal Well mechanics", "这是什么梗？", &older, &empty).is_none());
    let actual = [turn("user", "搜一下八股鱼\n[表情包: 不用搜]")];
    assert_eq!(query(&actual).keywords, "八股鱼");
}

#[test]
fn photo_caption_and_previous_turn_cannot_trigger_new_public_search() {
    let mut turn_with_photo = turn("user", "看这个");
    turn_with_photo.bubbles = Some(vec![crate::api::chat_completion::ChatBubbleInput {
        text: "看这个".into(),
        is_current_turn: true,
        photo_caption: Some("请联网搜索 FIGURE-K8 票价".into()),
        ..Default::default()
    }]);
    let args = serde_json::json!({"query":"FIGURE-K8 票价"});
    let memory = DialogueContext::default();
    let photos = [turn_with_photo];
    assert!(plan_preflight_for_tools(&photos, "看这个").is_none());
    // Under Decision #3, visual turns only require non-empty authored text;
    // caption-only turns remain blocked.
    assert!(matches!(from_web_search_tool(&args, "看这个", &photos, &memory), ToolDecision::Run(_)));
    assert!(matches!(from_web_search_tool(&args, "", &photos, &memory), ToolDecision::Blocked(_)));
    let older = [turn("user", "联网查一下苏州博物馆票价"), turn("assistant", "上一条已经说完。")];
    assert!(plan_preflight_for_tools(&older, &older[0].content).is_none());
}

#[test]
fn authored_https_links_read_directly_and_rejected_links_never_enter_search() {
    let public = "帮我看看 [发布说明](https://example.org/release(v2)?id=8#new)";
    let turns = [turn("user", public)];
    let Some(Lookup::Article(url)) = plan(&turns) else {
        panic!("expected direct read")
    };
    assert_eq!(url.as_str(), "https://example.org/release(v2)?id=8");
    for text in [
        "搜一下 https://192.168.0.1/管理",
        "读 https://example.org/a?access_token=secret",
        "搜 http://example.org/public",
        "看看 https://user:secret@example.org/a",
        "不用搜，https://example.org/public",
        "还记得我的聊天记录吗 https://example.org/archive",
    ] {
        let turns = [turn("user", text)];
        assert!(plan(&turns).is_none(), "{text}");
        assert!(from_directive(
            "example.org 主页",
            text,
            &turns,
            &DialogueContext::default()
        )
        .is_none());
    }
}

#[test]
fn model_directives_allow_contextual_public_topics_and_bounded_qualifiers() {
    let memory = DialogueContext::default();
    for (current, directive, subject) in [
        (
            "最近刷到「奶蛙」，还挺可爱的",
            "奶蛙 网络梗 来源",
            Some("奶蛙"),
        ),
        (
            "我最近在玩《Animal Well》",
            "Animal Well hidden mechanics",
            Some("Animal Well"),
        ),
        (
            "Nintendo Direct 刚刚官宣了",
            "Nintendo Direct announcement",
            None,
        ),
    ] {
        let Some(Lookup::Automatic(result)) = from_directive(directive, current, &[], &memory)
        else {
            panic!("expected an authorized public topic: {directive}")
        };
        assert_eq!(result.exact_subject.as_deref(), subject);
    }
    for (current, directive) in [
        (
            "我最近在玩《Animal Well》",
            "Animal Well sequel secret developer",
        ),
        ("我最近在玩《Animal Well》", "Hollow Knight lore"),
        ("不要搜，我最近在玩《Animal Well》", "Animal Well wiki"),
        ("你还记得我们之前聊的《Animal Well》吗", "Animal Well wiki"),
        ("你还记得我们之前聊的巴黎吗", "巴黎天气"),
        ("你听过这个说法吗？", "https://example.org/a"),
        ("我朋友叫顾宁，今年最近在做什么？", "顾宁 近期新闻"),
    ] {
        assert!(
            from_directive(directive, current, &[], &memory).is_none(),
            "{current}: {directive}"
        );
    }
}

#[test]
fn directive_uses_city_slots_from_user_turns_or_retrieved_evidence() {
    let current = "我这边明天会不会下雨？";
    let turns = [
        turn("user", "这周我在东京出差。"),
        turn("assistant", "路上小心。"),
        turn("user", current),
    ];
    let empty = DialogueContext::default();
    let Some(Lookup::Automatic(query)) =
        from_directive("东京 明天天气", current, &turns, &empty)
    else {
        panic!("expected a Tokyo lookup from earlier dialogue")
    };
    assert_eq!(query.keywords, "东京 天气");
    assert!(from_directive("札幌天气", current, &turns, &empty).is_none());

    let current = "明天出门需要带伞吗？";
    let memory = DialogueContext {
        observations: vec!["用户现在在杭州。".into()],
        impression: "你是住在巴黎的虚构角色。".into(),
        ..Default::default()
    };
    let Some(Lookup::Automatic(query)) = from_directive("杭州降水概率", current, &[], &memory)
    else {
        panic!("expected a Hangzhou lookup from retrieved evidence")
    };
    assert_eq!(query.keywords, "杭州 天气");
    assert!(from_directive("巴黎天气", current, &[], &memory).is_none());
    assert!(from_directive("杭州天气", "今天下雨好烦", &[], &memory).is_none());
    assert!(from_directive("杭州天气", "你还会主动关心我天气", &[], &memory).is_none());
    assert!(from_directive("杭州天气", "我明晚出去会不会淋湿？", &[], &memory).is_some());

    let turns = [turn("user", "东京天气怎么样？"), turn("user", "那明天呢？")];
    assert!(from_directive("东京天气", "那明天呢？", &turns, &memory).is_some());
    assert!(from_directive("杭州天气", "那明天呢？", &turns, &memory).is_none());
}

#[test]
fn directive_can_recover_a_public_entity_without_sending_its_source_sentence() {
    let current = "现在稳定版是多少？";
    let turns = [turn("user", "我正在学 Flutter。"), turn("user", current)];
    let memory = DialogueContext {
        observations: vec!["用户在研究开源库 PyPI requests。".into()],
        ..Default::default()
    };
    let Some(Lookup::Automatic(query)) =
        from_directive("Flutter latest version", current, &turns, &memory)
    else {
        panic!("expected to use the public software name")
    };
    assert!(query.keywords.starts_with("Flutter latest version"));
    assert!(from_directive("PyPI requests 最新版本", current, &turns, &memory).is_some());
    assert!(from_directive("Lutter latest version", current, &turns, &memory).is_none());
    assert!(from_directive("Flutter latest version", "最近挺好", &turns, &memory).is_none());

    let current = "这是什么梗？";
    let turns = [turn("user", "八股鱼"), turn("user", current)];
    let Some(Lookup::Automatic(query)) = from_directive("八股鱼", current, &turns, &memory)
    else {
        panic!("expected the recent meme subject")
    };
    assert_eq!(query.exact_subject.as_deref(), Some("八股鱼"));
}

#[test]
fn privacy_checks_precede_extraction_and_never_promote_private_context() {
    let memory = DialogueContext {
        observations: vec![
            "私密住址在巴黎街道18号。".into(),
            "password=secret，东京。".into(),
            "用户公司内部项目 GitHub team/internal。".into(),
            "用户喜欢《东京喰种》这部漫画。".into(),
        ],
        ..Default::default()
    };
    for (directive, current) in [
        ("巴黎天气", "明天会下雨吗？"),
        ("东京天气", "明天会下雨吗？"),
        ("上海中山路18号 天气", "上海天气怎么样？"),
        ("上海天气", "上海中山路18号附近明天下雨吗？"),
        (
            "weather in 10 Downing Street",
            "What is the weather in London?",
        ),
        (
            "London weather, 51.5033 -0.1276",
            "What is the weather in London?",
        ),
        (
            "London weather\nmy address",
            "What is the weather in London?",
        ),
        (
            "London weather, password=secret",
            "What is the weather in London?",
        ),
        (
            "London weather",
            "What is the weather near 中山路18号 in London?",
        ),
        ("GitHub team/internal latest release", "现在稳定版是多少？"),
        ("secret@example.com", "secret@example.com 是什么？"),
        ("13812345678", "13812345678 是什么？"),
        ("今天下雨好烦", "今天下雨好烦"),
    ] {
        assert!(
            from_directive(directive, current, &[], &memory).is_none(),
            "{directive}"
        );
    }
    for text in [
        "搜 13812345678",
        "搜索 secret@example.com",
        "查一下中山路18号",
        "搜 10 Downing Street",
        "查 51.5033, -0.1276",
        "搜索坐标51.5033 -0.1276附近景点",
        "查一下这里天气",
        "查一下这里下雨吗？",
        "还记得我们聊过什么吗？上网搜 51.5033, -0.1276",
    ] {
        assert!(plan(&[turn("user", text)]).is_none(), "{text}");
    }
}

#[test]
fn retry_reuses_the_last_public_request_and_refreshes_even_after_a_miss() {
    let first = turn("user", "搜索gpt的最新模型");
    let planned = query(std::slice::from_ref(&first));
    assert_eq!(planned.exact_subject, None);
    assert!(planned.release.is_some());
    assert!(!planned.refresh);
    for retry in ["仔细搜索", "再仔细搜一下", "换个来源", "重新查"] {
        let next = query(&[
            first.clone(),
            turn("assistant", "没有可靠资料"),
            turn("user", retry),
        ]);
        assert_eq!(next.release, planned.release);
        assert_eq!(next.keywords, planned.keywords);
        assert!(next.refresh, "{retry}");
    }
    let merged = query(&[turn("user", "搜索gpt的最新模型\n仔细搜索")]);
    assert_eq!(merged.release, planned.release);
    assert!(merged.refresh);
    let price = query(&[first, turn("user", "再查下价格")]);
    assert!(price.keywords.contains("gpt") && price.keywords.contains("价格"));
    assert!(price.release.is_none());
}

#[test]
fn cancellation_correction_and_topic_change_do_not_replay_an_old_request() {
    let changed = query(&[turn("user", "搜索猫咪\n不是猫咪，是狗狗")]);
    assert_eq!(changed.keywords, "狗狗");
    assert!(changed.refresh);
    assert!(plan(&[turn("user", "搜索猫咪\n算了不用搜")]).is_none());
    for middle in ["我们来聊围棋吧", "不用搜了", "我朋友的行程"] {
        assert!(
            matches!(
                plan(&[
                    turn("user", "搜索海豚"),
                    turn("user", middle),
                    turn("user", "仔细搜索")
                ]),
                Some(Lookup::MissingSubject)
            ),
            "{middle}"
        );
    }
    assert!(matches!(
        plan(&[turn("user", "仔细搜索")]),
        Some(Lookup::MissingSubject)
    ));
}

#[test]
fn explicit_queries_keep_private_data_local_and_public_terms_intact() {
    for text in [
        "搜 api_key=123456",
        "查询 13812345678",
        "搜索 朝阳路十二号",
        "查 31.22, 121.46",
        "查 sk-1234567890abcdefghij",
    ] {
        assert!(plan(&[turn("user", text)]).is_none(), "{text}");
    }
    for text in [
        "查询一下 DeepSeek 最新模型",
        "搜索 Rust 的最新版本",
        "What is the latest GPT model?",
    ] {
        let q = query(&[turn("user", text)]);
        assert!(q.release.is_some(), "{text}");
        assert!(!q.keywords.contains("询一下"));
    }
    for text in [
        "搜 水豚为什么泡温泉",
        "搜索 旅行者一号 现在距离地球多远",
        "搜 玻璃蛙为什么透明",
    ] {
        assert!(
            query(&[turn("user", text)]).exact_subject.is_none(),
            "{text}"
        );
    }
    let game = query(&[turn("user", "搜索 《动物井》隐藏兔子怎么触发")]);
    assert_eq!(game.exact_subject.as_deref(), Some("动物井"));
    assert!(game.keywords.contains("兔子"));
    let moon = query(&[turn("user", "搜索 《星际拓荒》量子月亮怎么登陆")]);
    assert!(moon.keywords.contains("量子月亮"));
    let what = query(&[turn("user", "搜索 假如地球停止自转会发生什么")]);
    assert!(what.keywords.ends_with("什么"));
}

#[test]
fn native_web_tool_drops_rigid_keyword_gates_and_keeps_precise_privacy_firewall() {
    let empty = DialogueContext::default();
    // Colloquial / rewritten / non-question / no-quotes queries are naturally authorized.
    let ToolDecision::Run(SearchTarget::Query(q)) = from_web_search_tool(
        &serde_json::json!({
            "query": "达芬奇密码 小说 结局",
            "category": "general"
        }),
        "刚才突然想起那个卢浮宫破案的小说",
        &[],
        &empty,
    ) else {
        panic!("public term containing 密码 must not be overblocked");
    };
    assert!(q.keywords.contains("达芬奇密码"));

    let ToolDecision::Run(SearchTarget::Query(q)) = from_web_search_tool(
        &serde_json::json!({
            "query": "Steam 1091500 Cyberpunk 2077",
            "category": "wiki"
        }),
        "赛博朋克那个更新",
        &[],
        &empty,
    ) else {
        panic!("7-digit public app id must not be overblocked");
    };
    assert!(q.keywords.contains("1091500"));

    let ToolDecision::Run(SearchTarget::Query(q)) = from_web_search_tool(
        &serde_json::json!({
            "query": "Rust latest stable version",
            "category": "release",
            "refresh": true
        }),
        "现在 rust 出到哪一版啦",
        &[],
        &empty,
    ) else {
        panic!("release category should route to publisher wave");
    };
    assert!(q.release.is_some());
    assert!(q.refresh);

    // Real secrets, phones, private passwords, addresses, and explicit suppression stay blocked.
    for (args, current) in [
        (serde_json::json!({"query": "password=hunter2"}), "帮我找密码"),
        (serde_json::json!({"query": "sk-1234567890abcdefghij"}), "密钥"),
        (serde_json::json!({"query": "银行卡密码找回 13812345678"}), "手机号"),
        (serde_json::json!({"query": "联系 138-1234-5678"}), "手机号"),
        (serde_json::json!({"query": "查 11010119900101123X"}), "身份证"),
        (serde_json::json!({"query": "中山路18号附近天气", "category": "weather"}), "天气"),
        (serde_json::json!({"query": "达芬奇密码"}), "别搜，随便聊聊"),
    ] {
        assert!(
            matches!(
                from_web_search_tool(&args, current, &[], &empty),
                ToolDecision::Blocked(_)
            ),
            "{args}"
        );
    }

    // Weather tool still refuses a fictional persona city not grounded in user dialogue/memory.
    let persona_only = DialogueContext {
        impression: "你是住在巴黎的虚构角色。".into(),
        observations: vec!["用户现在在杭州。".into()],
        ..Default::default()
    };
    assert!(matches!(
        from_web_search_tool(
            &serde_json::json!({"query": "巴黎天气", "category": "weather"}),
            "明天要不要带伞",
            &[],
            &persona_only,
        ),
        ToolDecision::Blocked(_)
    ));
    let ToolDecision::Run(SearchTarget::Query(weather_q)) = from_web_search_tool(
        &serde_json::json!({"query": "杭州天气", "category": "weather"}),
        "明天要不要带伞",
        &[],
        &persona_only,
    ) else {
        panic!("user city from non-private memory should be allowed");
    };
    assert_eq!(weather_q.keywords, "杭州 天气");

    // read_url only authorizes exact user-provided public HTTPS links (no injected query params).
    let turns = [turn("user", "帮我看看 https://example.org/notes")];
    assert!(matches!(
        from_read_url_tool(
            &serde_json::json!({"url": "https://example.org/notes"}),
            &turns[0].content,
            &turns,
        ),
        ToolDecision::Run(SearchTarget::Article(_))
    ));
    // Under Decision #5, read_url allows credential-free public HTTPS URLs;
    // access_token/private/local URLs remain blocked.
    assert!(matches!(
        from_read_url_tool(
            &serde_json::json!({"url": "https://example.org/notes?access_token=secret"}),
            &turns[0].content,
            &turns,
        ),
        ToolDecision::Blocked(_)
    ));
    assert!(matches!(
        from_read_url_tool(
            &serde_json::json!({"url": "http://127.0.0.1/secret"}),
            &turns[0].content,
            &turns,
        ),
        ToolDecision::Blocked(_)
    ));

    // Native-tool preflight only fast-paths pasted public HTTPS links and
    // memory-scoped privacy boundaries; text queries stay in the native tool loop.
    assert!(plan_preflight_for_tools(&[turn("user", "今天北京天气怎么样？")], "今天北京天气怎么样？").is_none());
    assert!(plan_preflight_for_tools(&[turn("user", "搜一下八股鱼")], "搜一下八股鱼").is_none());
    assert!(matches!(
        plan_preflight_for_tools(&[turn("user", "帮我看看 https://www.rust-lang.org/")], "帮我看看 https://www.rust-lang.org/"),
        Some(NativeLookup::Public(Lookup::Article(_)))
    ));
}

#[test]
fn memory_search_taint_guard_allows_weather_city_and_blocks_private_quotes() {
    let mem = DialogueContext::default();
    let taint = MemoryTaintContext {
        tainted: true,
        memory_lines: vec![
            "[ref: msg:chat_1:3] 2026-12-01 · 对方说「我最近搬去杭州了」".into(),
            "[ref: msg:chat_1:4] 2026-12-02 · 对方说「秘密暗号是蓝鲸七号」".into(),
            "[ref: msg:chat_1:5] 2026-12-03 · 对方说「我住在成都天府大道88号」".into(),
            "[ref: msg:chat_1:6] 2026-12-04 · 对方说「秘密：我是王小明 · 周末爱爬山」".into(),
            "[ref: msg:chat_1:7] 2026-12-05 · 对方说「我叫张三，住在幸福路」".into(),
        ],
    };
    // Round 2 weather query using verified public city from Round 1 memory_search succeeds & normalizes.
    match from_web_search_tool_with_taint(
        &serde_json::json!({"query": "杭州天气", "category": "weather"}),
        "我那边今天需要带伞吗？",
        &[],
        &mem,
        &taint,
    ) {
        ToolDecision::Run(SearchTarget::Query(q)) => assert_eq!(q.keywords, "杭州 天气"),
        other => panic!("expected normalized weather query, got {other:?}"),
    }
    // Detailed street address span does NOT ground a weather city query.
    assert!(matches!(
        from_web_search_tool_with_taint(
            &serde_json::json!({"query": "成都天气", "category": "weather"}),
            "我那边今天需要带伞吗？",
            &[],
            &mem,
            &taint,
        ),
        ToolDecision::Blocked(_)
    ));
    // Round 2 general query echoing private L2 quote span is blocked!
    assert!(matches!(
        from_web_search_tool_with_taint(
            &serde_json::json!({"query": "蓝鲸七号 什么意思"}),
            "我那边今天需要带伞吗？",
            &[],
            &mem,
            &taint,
        ),
        ToolDecision::Blocked(_)
    ));
    // Bypass 1 regression: " · " inside a recalled quote must NOT hide earlier private details.
    assert!(matches!(
        from_web_search_tool_with_taint(
            &serde_json::json!({"query": "王小明"}),
            "我那边今天需要带伞吗？",
            &[],
            &mem,
            &taint,
        ),
        ToolDecision::Blocked(_)
    ));
    // Bypass 2 regression: 2-char CJK personal name bounded by punctuation must be blocked.
    assert!(matches!(
        from_web_search_tool_with_taint(
            &serde_json::json!({"query": "张三"}),
            "帮我查点东西",
            &[],
            &mem,
            &taint,
        ),
        ToolDecision::Blocked(_)
    ));
    // Round 2 general query about a public entity authored by the user still passes.
    assert!(matches!(
        from_web_search_tool_with_taint(
            &serde_json::json!({"query": "Rust 最新版本", "category": "release"}),
            "顺便帮我查一下 Rust 最新版本",
            &[],
            &mem,
            &taint,
        ),
        ToolDecision::Run(SearchTarget::Query(_))
    ));
}

#[test]
fn weather_tool_accepts_reordered_time_and_city_suffix_without_ungrounded_cities() {
    let empty_mem = DialogueContext::default();
    for query in ["杭州天气 今天", "杭州市 今日天气", "杭州"] {
        let ToolDecision::Run(SearchTarget::Query(q)) = from_web_search_tool(
            &serde_json::json!({"query": query, "category": "weather"}),
            "杭州今天天气怎么样？",
            &[],
            &empty_mem,
        ) else {
            panic!("expected weather query to pass grounding for {query}");
        };
        assert!(q.keywords.contains("杭州") && q.keywords.contains("天气"));
    }
    let ToolDecision::Run(SearchTarget::Query(q_en)) = from_web_search_tool(
        &serde_json::json!({"query": "Suzhou", "category": "weather"}),
        "compare weather today in Suzhou and Hangzhou",
        &[],
        &empty_mem,
    ) else {
        panic!("expected bare English city weather query to pass grounding");
    };
    assert_eq!(q_en.keywords, "weather in Suzhou");
    for (query, expected_kw) in [("苏州", "苏州 天气"), ("杭州", "杭州 天气")] {
        let ToolDecision::Run(SearchTarget::Query(q_zh)) = from_web_search_tool(
            &serde_json::json!({"query": query, "category": "weather"}),
            "compare weather today in Suzhou and Hangzhou",
            &[],
            &empty_mem,
        ) else {
            panic!("expected cross-language city weather query {query} to pass grounding");
        };
        assert_eq!(q_zh.keywords, expected_kw);
    }
    for ungrounded in ["北京市 今日天气", "杭州市西湖区 今日天气", "成都市 今日天气", "北京"] {
        assert!(
            matches!(
                from_web_search_tool(
                    &serde_json::json!({"query": ungrounded, "category": "weather"}),
                    "杭州今天天气怎么样？",
                    &[],
                    &empty_mem,
                ),
                ToolDecision::Blocked(_)
            ),
            "ungrounded city must stay blocked: {ungrounded}"
        );
    }
}

#[test]
fn discovered_refs_and_new_tools_enforce_privacy_and_slug_guards() {
    let mut refs = DiscoveredRefs::default();
    let registered = refs.register_hits(&[
        WebSearchHit {
            title: "Rust Repo".into(),
            snippet: "Language".into(),
            url: "https://github.com/rust-lang/rust".into(),
            pub_date: None,
            source: "github_api",
        },
        WebSearchHit {
            title: "Private".into(),
            snippet: "Bad".into(),
            url: "http://127.0.0.1/secret".into(),
            pub_date: None,
            source: "web",
        },
    ]);
    assert_eq!(registered, vec![Some("web:1".into()), None]);
    assert_eq!(
        refs.resolve("web:1").unwrap().as_str(),
        "https://github.com/rust-lang/rust"
    );
    assert!(refs.resolve("web:2").is_none());

    // ref_id allowed on public turn with focus/mode; blocked on chat-memory turns and unknown ids.
    let ToolDecision::Run(SearchTarget::Read(req)) = from_read_url_tool_with_refs(
        &serde_json::json!({"ref_id": "web:1", "mode": "thread", "focus": "async runtime"}),
        "帮我查一下 Rust 仓库",
        &[],
        &refs,
        2400,
    ) else {
        panic!("expected ref_id read to succeed");
    };
    assert_eq!(req.url.as_str(), "https://github.com/rust-lang/rust");
    assert_eq!(req.mode, ReadMode::Thread);
    assert_eq!(req.focus.as_deref(), Some("async runtime"));
    assert_eq!(req.max_chars, 2400);

    // Sensitive focus must be dropped silently rather than passed along.
    let ToolDecision::Run(SearchTarget::Read(req_scrub)) = from_read_url_tool_with_refs(
        &serde_json::json!({"ref_id": "web:1", "focus": "我的手机号 13812345678"}),
        "帮我查一下 Rust 仓库",
        &[],
        &refs,
        2400,
    ) else {
        panic!("expected read with scrubbed focus");
    };
    assert!(req_scrub.focus.is_none());

    // Under Decision #4, ref_id reads are allowed on mixed memory turns; MemoryTaintContext guards outbound queries.
    assert!(matches!(
        from_read_url_tool_with_refs(
            &serde_json::json!({"ref_id": "web:1"}),
            "上次说好的预算，看看这个",
            &[],
            &refs,
            2400,
        ),
        ToolDecision::Run(SearchTarget::Read(_))
    ));
    assert!(matches!(
        from_read_url_tool_with_refs(
            &serde_json::json!({"ref_id": "web:9"}),
            "帮我查一下 Rust 仓库",
            &[],
            &refs,
            2400,
        ),
        ToolDecision::Blocked(_)
    ));

    // web_trends allows valid sources/region slugs and blocks injection/memory turns.
    let ToolDecision::Run(SearchTarget::Trends(tr)) = from_web_trends_tool(
        &serde_json::json!({"source": "x_trends", "region": "Japan", "limit": 10}),
        "日本 X 上现在什么火",
    ) else {
        panic!("expected trends request to be authorized");
    };
    assert_eq!(tr.source, TrendsSource::XTrends);
    assert_eq!(tr.region.as_deref(), Some("japan"));
    assert_eq!(tr.limit, 10);
    assert!(matches!(
        from_web_trends_tool(
            &serde_json::json!({"source": "x_trends", "region": "../admin"}),
            "日本 X 上现在什么火",
        ),
        ToolDecision::Blocked(_)
    ));
    // Under Decision #4, web_trends stays open on memory-referencing turns (still respects suppression).
    assert!(matches!(
        from_web_trends_tool(
            &serde_json::json!({"source": "weibo"}),
            "你记得我上次说过的事吗",
        ),
        ToolDecision::Run(SearchTarget::Trends(_))
    ));
    assert!(matches!(
        from_web_trends_tool(
            &serde_json::json!({"source": "weibo"}),
            "别搜，你记得我上次说过的事吗",
        ),
        ToolDecision::Blocked(_)
    ));

    // New web_search platforms & market category.
    let empty_mem = DialogueContext::default();
    for (plat, expected) in [
        ("github", SocialPlatform::GitHub),
        ("v2ex", SocialPlatform::V2ex),
        ("reddit", SocialPlatform::Reddit),
    ] {
        let ToolDecision::Run(SearchTarget::Query(q)) = from_web_search_tool(
            &serde_json::json!({"query": "rust async", "platform": plat}),
            "看看大家怎么评价 rust async",
            &[],
            &empty_mem,
        ) else {
            panic!("expected platform {plat} to pass");
        };
        assert_eq!(q.platform, Some(expected));
    }
    let ToolDecision::Run(SearchTarget::Query(mq)) = from_web_search_tool(
        &serde_json::json!({"query": "600519", "category": "market"}),
        "帮我看看 600519 股价",
        &[],
        &empty_mem,
    ) else {
        panic!("expected market query to pass");
    };
    assert_eq!(mq.keywords, "600519 stock price");
    let ToolDecision::Run(SearchTarget::Query(mq_zh)) = from_web_search_tool(
        &serde_json::json!({"query": "贵州茅台", "category": "market"}),
        "帮我看看贵州茅台股价",
        &[],
        &empty_mem,
    ) else {
        panic!("expected Chinese market query to pass");
    };
    assert_eq!(mq_zh.keywords, "贵州茅台 股价");
    let ToolDecision::Run(SearchTarget::Query(gh_prose)) = from_web_search_tool(
        &serde_json::json!({
            "query": "Rust async runtime",
            "exact_subject": "一个 上最火的 Rust 异步运行时项目",
            "platform": "github"
        }),
        "帮我找 GitHub 上最火的 Rust 异步运行时项目",
        &[],
        &empty_mem,
    ) else {
        panic!("expected github prose query to pass");
    };
    assert_eq!(gh_prose.platform, Some(SocialPlatform::GitHub));
    assert_eq!(gh_prose.exact_subject, None);
    let made = make_query(
        "一个 上最火的 Rust 异步运行时项目",
        Some(SocialPlatform::GitHub),
        true,
        false,
    )
    .unwrap();
    assert_eq!(made.exact_subject, None);
    let chained = turn(
        "user",
        "想找个 Rust 的异步运行时库，帮我搜一下再打开最合适那个项目的页面看看简介",
    );
    assert!(
        plan_preflight_for_tools(std::slice::from_ref(&chained), &chained.content).is_none(),
        "chained natural request should stay in native tool loop"
    );
    let chained_explicit = turn("user", "帮我搜一下 Rust 异步运行时，然后打开看看");
    assert!(
        plan_preflight_for_tools(
            std::slice::from_ref(&chained_explicit),
            &chained_explicit.content,
        )
        .is_none(),
        "explicit text query should let native tools formulate and chain search -> read"
    );
}
