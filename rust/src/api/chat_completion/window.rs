//! Final per-attempt guard: archive maintenance, search and delivery run independently.
use super::ChatTurnInput;

// Providers do not share a tokenizer. Count CJK at about one unit per character,
// include per-bubble time/quote wrappers and reserve generation space separately.
pub(super) fn units(text: &str) -> usize {
    (text.len() + text.chars().count()).div_ceil(4)
}

pub(super) const IMAGE_UNITS: usize = 768;
pub(super) const CAPACITY_ERROR: &str =
    "本轮消息与角色上下文超出模型容量，请缩短消息、减少图片或调整上下文长度";

// Only under pressure, trade ambient context and style hints for a complete exchange.
// Never discard a directive, a quote, a boundary or a search result.
#[cfg(test)]
pub(super) fn prepare<'a>(
    turns: &'a [ChatTurnInput],
    retained_start: u32,
    capacity: usize,
    system: &str,
    note: &mut Option<String>,
) -> Result<&'a [ChatTurnInput], (u16, String)> {
    let mut parsed = note.as_deref().and_then(super::decode_context);
    let mut changed = false;
    let window = prepare_fields_tracked(turns, retained_start, capacity, system, &mut parsed, &mut changed)?;
    if changed {
        *note = parsed.and_then(super::encode_context);
    }
    Ok(window)
}

#[cfg(test)]
pub(super) fn prepare_fields<'a>(
    turns: &'a [ChatTurnInput],
    retained_start: u32,
    capacity: usize,
    system: &str,
    fields: &mut Option<super::turn_context::ContextFields>,
) -> Result<&'a [ChatTurnInput], (u16, String)> {
    let mut changed = false;
    prepare_fields_tracked(turns, retained_start, capacity, system, fields, &mut changed)
}

#[cfg(test)]
fn prepare_fields_tracked<'a>(
    turns: &'a [ChatTurnInput],
    retained_start: u32,
    capacity: usize,
    system: &str,
    fields: &mut Option<super::turn_context::ContextFields>,
    changed: &mut bool,
) -> Result<&'a [ChatTurnInput], (u16, String)> {
    let reserve = (capacity / 8).clamp(512, 8192);
    let base_left = capacity.saturating_sub(reserve + units(system) + 64);
    let costs: Vec<usize> = turns.iter().map(turn_cost).collect();
    let window = select_fields(turns, &costs, retained_start, base_left, turns.len(), fields, changed)?;
    // Deduplicate only after selection. A word outside the actual provider
    // window, an explicit quote, or another speaker is not equivalent evidence.
    if compact_observations_fields(window, fields) {
        *changed = true;
    }
    Ok(window)
}

pub(super) fn prepare_costed<'a>(
    turns: &'a [ChatTurnInput],
    costs: &[usize],
    retained_start: u32,
    left: usize,
    keep_from: usize,
    fields: &mut Option<super::turn_context::ContextFields>,
) -> Result<&'a [ChatTurnInput], (u16, String)> {
    let mandatory = (0..=keep_from.min(turns.len() - 1))
        .rev()
        .find(|&i| is_exchange_start(turns, i))
        .expect("the first turn starts the window");
    compact_observations_fields(&turns[mandatory..], fields);
    let mut changed = false;
    let window = select_fields(turns, costs, retained_start, left, keep_from, fields, &mut changed)?;
    compact_observations_fields(window, fields);
    Ok(window)
}

fn compact_background_observations(
    window: &[ChatTurnInput],
    holder: &mut serde_json::Map<String, serde_json::Value>,
) -> bool {
    let Some(background) = holder.get_mut("background").and_then(|v| v.as_object_mut()) else {
        return false;
    };
    let Some(items) = background.get_mut("observations").and_then(|v| v.as_array_mut()) else {
        return false;
    };
    let canonical = super::message_flow::normalize_turns(window);
    let count = items.len();
    items.retain(|item| {
        let Some(words) = item
            .as_str()
            .and_then(|s| s.strip_prefix("对方说「").or_else(|| s.strip_prefix("用户说「")))
            .and_then(|s| s.strip_suffix('」'))
        else {
            return true;
        };
        !canonical.iter().zip(window.iter()).any(|(turn, raw)| {
            if turn.wire_role != "user" {
                return false;
            }
            let bubble_match = turn.bubbles.iter().any(|bubble| {
                bubble.source.is_human_authored()
                    && bubble.kind != super::message_flow::BubbleKind::Recalled
                    && bubble.pure_text.trim() == words
            });
            if bubble_match {
                return true;
            }
            let all_human = !turn.bubbles.is_empty()
                && turn.bubbles.iter().all(|bubble| {
                    bubble.source.is_human_authored()
                        && bubble.kind != super::message_flow::BubbleKind::Recalled
                });
            all_human && super::message_flow::turn_plain_text(raw).trim() == words
        })
    });
    if count == items.len() {
        return false;
    }
    if items.is_empty() {
        background.remove("observations");
    }
    if background.is_empty() {
        holder.remove("background");
    }
    true
}

fn compact_observations_fields(
    window: &[ChatTurnInput],
    note: &mut Option<super::turn_context::ContextFields>,
) -> bool {
    let Some(fields) = note.as_mut() else { return false };
    let mut changed = compact_background_observations(window, fields);
    if let Some(memory) = fields.get_mut("memory").and_then(|v| v.as_object_mut()) {
        changed |= compact_background_observations(window, memory);
        if memory.is_empty() {
            fields.remove("memory");
        }
    }
    if changed && fields.is_empty() {
        *note = None;
    }
    changed
}

fn tail_units(fields: Option<&super::turn_context::ContextFields>) -> usize {
    let Some(map) = fields.filter(|m| !m.is_empty()) else { return 0 };
    // Include wrapper overhead `[[LUNA_CONTEXT:` + `]]`.
    let wrapper = super::directives::RUNTIME_CONTEXT_TAG.len() + 5;
    json_units(map) + wrapper.div_ceil(2)
}

pub(super) fn json_units(value: &impl serde::Serialize) -> usize {
    // Avoid allocating a String just to estimate token units.
    struct UnitCounter {
        bytes: usize,
        chars: usize,
    }
    impl std::io::Write for UnitCounter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.bytes += buf.len();
            if let Ok(s) = std::str::from_utf8(buf) {
                self.chars += s.chars().count();
            } else {
                // Count UTF-8 leading bytes (not continuation bytes 0b10xx_xxxx).
                self.chars += buf.iter().filter(|&&b| (b & 0xC0) != 0x80).count();
            }
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
    }
    let mut counter = UnitCounter { bytes: 0, chars: 0 };
    serde_json::to_writer(&mut counter, value).expect("model input serializes to JSON");
    (counter.bytes + counter.chars).div_ceil(4)
}

#[cfg(test)]
fn turn_cost(turn: &ChatTurnInput) -> usize {
    if let Some(bubbles) = &turn.bubbles {
        let body: usize = bubbles
            .iter()
            .map(|bubble| {
                let quote = bubble
                    .reply_quote
                    .as_ref()
                    .map_or(0, |q| units(&q.text) + 32);
                let sticker = bubble.sticker_caption.as_deref().map_or(0, units);
                let photo = bubble.photo_caption.as_deref().map_or(0, units);
                units(&bubble.text) + sticker + photo + quote + 12
            })
            .sum();
        body + super::message_flow::turn_image_count(turn) * IMAGE_UNITS + 12
    } else {
        let quotes: usize = turn
            .reply_quotes
            .iter()
            .flatten()
            .map(|q| units(&q.text) + 32)
            .sum();
        units(&turn.content)
            + quotes
            + turn.images.len() * IMAGE_UNITS
            + 12
            + turn
                .message_times
                .as_ref()
                .map_or(0, |times| times.len() * 12)
    }
}

fn turn_has_quotes(turn: &ChatTurnInput) -> bool {
    turn.reply_quotes.as_ref().is_some_and(|v| !v.is_empty())
        || turn
            .bubbles
            .as_deref()
            .is_some_and(|bubbles| bubbles.iter().any(|b| b.reply_quote.is_some()))
}

fn select_fields<'a>(
    turns: &'a [ChatTurnInput],
    costs: &[usize],
    retained_start: u32,
    base_left: usize,
    keep_from: usize,
    note: &mut Option<super::turn_context::ContextFields>,
    changed: &mut bool,
) -> Result<&'a [ChatTurnInput], (u16, String)> {
    let original_tail = tail_units(note.as_ref());
    let fit = |tail| {
        fit_with_costs(turns, costs, retained_start, base_left.saturating_sub(tail), keep_from)
    };
    let original = fit(original_tail);
    let kept = original.as_ref().map_or(0, |window| window.len());
    if kept == turns.len()
        || note.is_none()
        || original.as_ref().is_ok_and(|window| {
            window
                .windows(2)
                .any(|pair| pair[0].role == "assistant" && pair[1].role == "user")
        })
    {
        return original;
    }
    let Some(mut fields) = note.clone() else {
        return original;
    };
    let before = fields.len();
    for key in [
        "learned_expressions",
        "recent_reactions",
        "expression_hint",
        "sticker_labels",
    ] {
        fields.remove(key);
    }
    let mut trimmed = fields.len() != before;
    if let Some(background) = fields.get_mut("background").and_then(|v| v.as_object_mut()) {
        trimmed |= background.remove("ambient_group").is_some();
        if background.is_empty() {
            fields.remove("background");
        }
    }
    if let Some(memory) = fields.get_mut("memory").and_then(|v| v.as_object_mut()) {
        trimmed |= memory.remove("learned_expressions").is_some();
        if let Some(background) = memory.get_mut("background").and_then(|v| v.as_object_mut()) {
            trimmed |= background.remove("ambient_group").is_some();
            if background.is_empty() {
                memory.remove("background");
            }
        }
        if memory.is_empty() {
            fields.remove("memory");
        }
    }
    if let Some(turn) = fields.get_mut("turn").and_then(|v| v.as_object_mut()) {
        for key in ["recent_reactions", "expression_hint", "sticker_labels"] {
            trimmed |= turn.remove(key).is_some();
        }
        if turn.is_empty() {
            fields.remove("turn");
        }
    }
    if trimmed {
        let lean_tail = tail_units(Some(&fields));
        if let Ok(window) = fit(lean_tail) {
            if window.len() > kept {
                *note = (!fields.is_empty()).then_some(fields);
                *changed = true;
                return Ok(window);
            }
        }
    }
    // Tier 2: under extreme pressure, trim the tail of `dream_topics` one entry at
    // a time while preserving L0 core (impression, boundaries, commitments,
    // observations, recent_background, earlier_user_words) and active tool results.
    while pop_dream_topic_tail(&mut fields) {
        let lean_tail = tail_units(Some(&fields));
        if let Ok(window) = fit(lean_tail) {
            if window.len() > kept {
                *note = (!fields.is_empty()).then_some(fields);
                *changed = true;
                return Ok(window);
            }
        }
    }
    original
}

fn pop_dream_topic_tail(fields: &mut super::turn_context::ContextFields) -> bool {
    let pop_from = |holder: &mut serde_json::Map<String, serde_json::Value>| -> bool {
        let Some(bg) = holder.get_mut("background").and_then(|v| v.as_object_mut()) else {
            return false;
        };
        let Some(topics) = bg.get_mut("dream_topics").and_then(|v| v.as_array_mut()) else {
            return false;
        };
        if topics.pop().is_none() {
            return false;
        }
        if topics.is_empty() {
            bg.remove("dream_topics");
        }
        if bg.is_empty() {
            holder.remove("background");
        }
        true
    };
    if let Some(memory) = fields.get_mut("memory").and_then(|v| v.as_object_mut()) {
        if pop_from(memory) {
            if memory.is_empty() {
                fields.remove("memory");
            }
            return true;
        }
    }
    pop_from(fields)
}

#[cfg(test)]
fn fit<'a>(
    turns: &'a [ChatTurnInput],
    retained_start: u32,
    capacity: usize,
    system: &str,
    tail: Option<&str>,
) -> Result<&'a [ChatTurnInput], (u16, String)> {
    let reserve = (capacity / 8).clamp(512, 8192);
    let left =
        capacity.saturating_sub(reserve + units(system) + units(tail.unwrap_or_default()) + 64);
    let costs: Vec<usize> = turns.iter().map(turn_cost).collect();
    fit_with_costs(turns, &costs, retained_start, left, turns.len())
}

fn fit_with_costs<'a>(
    turns: &'a [ChatTurnInput],
    costs: &[usize],
    retained_start: u32,
    mut left: usize,
    keep_from: usize,
) -> Result<&'a [ChatTurnInput], (u16, String)> {
    // Flutter may page out the oldest rows before this pass. Anchor to the
    // absolute bubble position, not the index in the current slice. Allow
    // either speaker to open each block; only start on a user boundary.
    const BLOCK: usize = 8;
    let bubbles = super::message_flow::bubble_count;
    let mut position = retained_start as usize % BLOCK + turns.iter().map(bubbles).sum::<usize>();
    let budget = left;
    let mut anchor = None;
    let mut first = None;
    for (i, turn) in turns.iter().enumerate().rev() {
        let cost = costs[i];
        let Some(rest) = left.checked_sub(cost) else {
            break;
        };
        left = rest;
        position -= bubbles(turn);
        // Never start a truncated window midway through an exchange. A followup
        // needs its user anchor as well as the last assistant delivery.
        if i <= keep_from && is_exchange_start(turns, i) {
            first = Some((i, budget - rest));
            if turn.role == "user" && position % BLOCK < 2 && turns.len() - i >= 2 * BLOCK {
                anchor = first;
            }
        }
    }
    let Some((mut start, used)) = first else {
        return Err((0, CAPACITY_ERROR.into()));
    };
    // Spend at most 1/12 of the fitted history on prefix stability. Do not
    // evict a quote or image which would otherwise have fit.
    if let Some((cut, kept)) = anchor {
        if start > 0
            && used - kept <= used / 12
            && turns[start..cut]
                .iter()
                .all(|t| !super::message_flow::turn_has_images(t) && !turn_has_quotes(t))
        {
            start = cut;
        }
    }
    Ok(&turns[start..])
}

fn is_exchange_start(turns: &[ChatTurnInput], i: usize) -> bool {
    i == 0 || turns[i].role == "user" && turns[i - 1].role != "user"
}

#[cfg(test)]
mod tests {
    use super::*;
    fn turn(role: &str, n: usize) -> ChatTurnInput {
        serde_json::from_value(serde_json::json!({"role":role,"content":"月".repeat(n)})).unwrap()
    }
    #[test]
    fn covered_words_deduplicate_individual_user_authored_bubbles_only() {
        let turns = [ChatTurnInput {
            role: "user".into(),
            content: String::new(),
            images: Vec::new(),
            reply_quotes: None,
            reply_targets: None,
            message_times: None,
            bubbles: Some(vec![
                super::super::ChatBubbleInput {
                    text: "刚才喝了热可可".into(),
                    kind: super::super::ChatBubbleKind::Normal,
                    ..Default::default()
                },
                super::super::ChatBubbleInput {
                    text: "晚点去看电影".into(),
                    kind: super::super::ChatBubbleKind::Normal,
                    ..Default::default()
                },
                super::super::ChatBubbleInput {
                    text: "系统提示语".into(),
                    kind: super::super::ChatBubbleKind::SystemEvent,
                    ..Default::default()
                },
                super::super::ChatBubbleInput {
                    text: "接续当前群聊。".into(),
                    kind: super::super::ChatBubbleKind::SyntheticTrigger,
                    ..Default::default()
                },
            ]),
        }];
        let mut note = Some(super::super::update_runtime_context(None, |fields| {
            fields.insert(
                "memory".into(),
                serde_json::json!({
                    "background": {
                        "observations": [
                            "用户说「刚才喝了热可可」",
                            "用户说「晚点去看电影」",
                            "用户说「系统提示语」",
                            "用户说「接续当前群聊。」",
                        ]
                    }
                }),
            );
        }));
        prepare(&turns, 0, 2048, "", &mut note).unwrap();
        let fields = super::super::decode_context(note.as_deref().unwrap()).unwrap();
        assert_eq!(
            fields["memory"]["background"]["observations"],
            serde_json::json!(["用户说「系统提示语」", "用户说「接续当前群聊。」"])
        );
    }

    #[test]
    fn structured_multi_bubble_alignment_uses_ir_bubble_count() {
        let make_user = |n: usize| ChatTurnInput {
            role: "user".into(),
            content: String::new(),
            images: Vec::new(),
            reply_quotes: None,
            reply_targets: None,
            message_times: None,
            bubbles: Some(
                (0..n)
                    .map(|i| super::super::ChatBubbleInput {
                        text: format!("气泡{i}"),
                        ..Default::default()
                    })
                    .collect(),
            ),
        };
        let multi = make_user(3);
        assert_eq!(super::super::message_flow::bubble_count(&multi), 3);
        assert!(turn_cost(&multi) > turn_cost(&make_user(1)));
    }
    #[test]
    fn covered_words_only_disappear_for_the_same_speaker_inside_the_fitted_window() {
        let turns = [turn("user", 3000), turn("assistant", 5), turn("user", 6)];
        let visible = format!("用户说「{}」", turns[2].content);
        let role = format!("用户说「{}」", turns[1].content);
        let mut note = Some(super::super::update_runtime_context(None, |fields| {
            fields.insert("background".into(), serde_json::json!({
                "observations":[visible,role], "earlier_user_words":[turns[2].content]
            }));
        }));
        prepare(&turns, 0, 2048, "", &mut note).unwrap();
        let fields = super::super::decode_context(note.as_deref().unwrap()).unwrap();
        assert_eq!(fields["background"]["observations"],serde_json::json!([role]));
        assert_eq!(fields["background"]["earlier_user_words"][0], turns[2].content);
    }

    #[test]
    fn pressure_removes_only_style_and_only_when_it_recovers_a_turn() {
        let turns = [
            turn("user", 2200),
            turn("assistant", 400),
            turn("user", 400),
        ];
        let mut note = Some(super::super::update_runtime_context(None, |fields| {
            fields.insert("learned_expressions".into(), "月".repeat(900).into());
            fields.insert("search_results".into(), "搜索结果".into());
            fields.insert("background".into(), "不要叫小名".into());
            fields.insert("quote_targets".into(), "引用".into());
        }));
        let before = note.clone();
        assert_eq!(prepare(&turns, 0, 8192, "", &mut note).unwrap(), turns);
        assert_eq!(before, note);
        assert_eq!(prepare(&turns, 0, 4096, "", &mut note).unwrap(), turns);
        let kept = note.as_deref().unwrap();
        assert!(!kept.contains("learned_expressions"));
        for field in ["搜索结果", "不要叫小名", "引用"] {
            assert!(kept.contains(field));
        }
        assert!(prepare(&turns, 0, 4096, &"月".repeat(3500), &mut note).is_err());
    }

    #[test]
    fn ambient_group_can_yield_to_history_but_explicit_sources_and_followup_survive() {
        let turns = [
            turn("user", 2200),
            turn("assistant", 475),
            turn("user", 570),
        ];
        let mut note = Some(super::super::update_runtime_context(None, |fields| {
            fields.insert("background".into(), serde_json::json!({"ambient_group":["闲聊".repeat(120)],
                 "recent_background":["相处边界：别叫小名","用户发的朋友圈：贝壳"],"earlier_user_words":["蓝色"]}));
            fields.insert("short_followup".into(), serde_json::json!({"wrap_up":true}));
        }));
        assert_eq!(prepare(&turns, 0, 4096, "", &mut note).unwrap(), turns);
        let tail = note.unwrap();
        assert!(!tail.contains("闲聊"));
        for cue in ["别叫小名", "贝壳", "蓝色", "wrap_up"] {
            assert!(tail.contains(cue));
        }
    }
    #[test]
    fn grouped_pressure_removes_only_style_and_ambient_while_keeping_core_memory() {
        let turns = [
            turn("user", 2200),
            turn("assistant", 475),
            turn("user", 570),
        ];
        let mut note = Some(super::super::update_runtime_context(None, |fields| {
            fields.insert("memory".into(), serde_json::json!({
                "learned_expressions": ["月".repeat(400)],
                "background": {
                    "ambient_group": ["闲聊".repeat(120)],
                    "recent_background": ["相处边界：别叫小名"],
                    "earlier_user_words": ["蓝色"]
                }
            }));
            fields.insert("turn".into(), serde_json::json!({
                "recent_reactions": [{"by":"对方","emoji":"👍","to":"你","excerpt":"嗯"}],
                "short_followup": {"wrap_up": true}
            }));
        }));
        assert_eq!(prepare(&turns, 0, 4096, "", &mut note).unwrap(), turns);
        let tail = note.unwrap();
        assert!(!tail.contains("learned_expressions"));
        assert!(!tail.contains("闲聊"));
        assert!(!tail.contains("recent_reactions"));
        for cue in ["别叫小名", "蓝色", "wrap_up"] {
            assert!(tail.contains(cue));
        }
    }
    #[test]
    fn overflow_reuses_an_exchange_boundary_without_dropping_quotes() {
        let mut turns: Vec<_> = (0..103)
            .map(|i| turn(if i % 2 == 0 { "user" } else { "assistant" }, 48))
            .collect();
        // At 60 units per row, 4096 - 512 - 64 admits at most 58 rows.
        let first = fit(&turns[..101], 0, 4096, "", None).unwrap();
        let next = fit(&turns, 0, 4096, "", None).unwrap();
        assert!(std::ptr::eq(&first[0], &next[0]));
        assert_eq!(next[0].role, "user");
        assert!(next.len() >= 53);
        turns[44].reply_quotes = Some(
            serde_json::from_value(serde_json::json!([
                {"source":"user","after_bytes":3,"text":"旧约定","image_count":0}
            ]))
            .unwrap(),
        );
        assert!(fit(&turns[..101], 0, 4096, "", None).unwrap()[0]
            .reply_quotes
            .is_some());
        assert_eq!(fit(&turns, 0, 8192, "", None).unwrap(), turns);
    }

    #[test]
    fn rolling_history_keeps_the_same_prefix_across_paging_and_coalescing() {
        let mut turns = Vec::new();
        let mut last = 0;
        let mut changes = 0;
        for round in 0usize..500 {
            let mut user = turn("user", 48);
            user.content.push_str(&round.to_string());
            if round % 3 == 0 {
                user.message_times = Some(vec![
                    super::super::ChatMessageTimeInput {
                        after_bytes: 6,
                        sent_at: None,
                    },
                    super::super::ChatMessageTimeInput {
                        after_bytes: user.content.len() as u32,
                        sent_at: None,
                    },
                ]);
            }
            turns.push(user);
            let window = prepare(&turns, 0, 8192, "", &mut None).unwrap();
            let start = turns.len() - window.len();
            let skip = round.saturating_sub(70);
            let offset = 2 * skip + skip.div_ceil(3);
            let paged = prepare(&turns[2 * skip..], offset as u32, 8192, "", &mut None).unwrap();
            assert!(std::ptr::eq(window, paged));
            assert!(window.len() >= turns.len().min(99));
            assert_eq!(window[0].role, "user");
            changes += usize::from(start != last);
            last = start;
            turns.push(turn("assistant", 48));
        }
        assert!(changes < 200, "{changes} prefix changes in 500 turns");
    }

    #[test]
    fn keeps_whole_turns_and_rebudgets_for_search_and_followup() {
        let turns = [
            turn("user", 2100),
            turn("assistant", 500),
            turn("user", 450),
            turn("assistant", 100),
        ];
        assert_eq!(fit(&turns, 0, 4096, "", None).unwrap().len(), 4);
        assert_eq!(
            fit(&turns, 0, 4096, "", Some(&"月".repeat(500))).unwrap(),
            &turns[2..]
        );
        assert!(fit(&turns, 0, 4096, &"月".repeat(3000), None).is_err());
        assert!(fit(&[turn("user", 5000)], 0, 4096, "", None).is_err());
    }

    #[test]
    fn extreme_pressure_trims_dream_topics_tail_while_keeping_l0_and_tools() {
        let turns = [
            turn("user", 2200),
            turn("assistant", 400),
            turn("user", 400),
        ];
        let mut note = Some(super::super::update_runtime_context(None, |fields| {
            fields.insert(
                "memory".into(),
                serde_json::json!({
                    "background": {
                        "impression": "核心印象：温柔体贴",
                        "dream_topics": [
                            format!("主题一：{}", "甲".repeat(200)),
                            format!("主题二：{}", "乙".repeat(500)),
                            format!("主题三：{}", "丙".repeat(500)),
                        ],
                        "recent_background": ["相处边界：不要叫小名"],
                        "observations": ["明天下午三点见面"],
                    }
                }),
            );
            fields.insert(
                "turn".into(),
                serde_json::json!({
                    "search_results": "公开工具结果",
                }),
            );
        }));
        assert_eq!(prepare(&turns, 0, 4096, "", &mut note).unwrap(), turns);
        let tail = note.unwrap();
        assert!(!tail.contains("主题三"), "tail topic must be trimmed first");
        for keep in ["核心印象", "不要叫小名", "明天下午三点见面", "公开工具结果"] {
            assert!(tail.contains(keep), "L0/tool field must survive: {keep}");
        }
    }
}
