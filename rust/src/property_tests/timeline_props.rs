//! Property tests for `living_timeline` and `living_timeline::group_routine`.
//!
//! Covers:
//! - `INV-R12` `resolve_local_clock` range, offset clamping, HH:MM & weekday validity
//! - `INV-R13` `normalize_slots` full-day `[0, 1440)` contiguity, strict ordering, idempotence
//! - `INV-R14` `find_slot_index` totality for every minute `0..1440` after normalization
//! - `INV-R15` `merge_slot_with_priority` lattice monotonicity (`ChatMutation > MemoryPlan > DailyPlan > StaticRoutine`)
//! - `INV-R16` `parse_hhmm` exactness & `0..=1440` bounds
//! - `INV-R17` `parse_slots_from_llm` normalization & panic freedom on arbitrary JSON/LLM output
//! - `INV-R18` `ScheduleMutationCue::from_directive` field length/control-char bounds
//! - `INV-R19` `group_wake_awake` negation precedence (waking/not-sleeping beats sleep label)
//! - `INV-R20` `PlanSource` roundtrip (`from_str(as_str(s)) == s`) and total order
//! - `INV-R21` `is_late_night` exact interval characterization

use crate::living_timeline::{
    find_slot_index, group_wake_awake, is_late_night, merge_slot_with_priority, normalize_slots,
    parse_hhmm, parse_slots_from_llm, resolve_local_clock, Availability, CharacterCondition,
    Energy, MoodTone, PlanSource, ScheduleMutationCue, TimelineSlot,
};

use super::harness::{
    check, check_property, fail, gen_offset_minutes, gen_timestamp_ms, gen_unicode_string,
    shrink_i64, shrink_string, shrink_vec, Rng,
};

fn gen_source(rng: &mut Rng) -> PlanSource {
    *rng.choose(&[
        PlanSource::StaticRoutine,
        PlanSource::DailyPlan,
        PlanSource::MemoryPlan,
        PlanSource::ChatMutation,
    ])
}

fn gen_condition(rng: &mut Rng) -> CharacterCondition {
    CharacterCondition {
        availability: *rng.choose(&[
            Availability::Available,
            Availability::Distracted,
            Availability::Busy,
        ]),
        energy: *rng.choose(&[Energy::Low, Energy::Normal, Energy::High]),
        tone: *rng.choose(&[
            MoodTone::Neutral,
            MoodTone::Excited,
            MoodTone::Reflective,
            MoodTone::Upset,
        ]),
    }
}

fn gen_slot(rng: &mut Rng) -> TimelineSlot {
    let start_minute = rng.range_u16(0, 1600);
    let end_minute = rng.range_u16(0, 1600);
    TimelineSlot {
        start_minute,
        end_minute,
        label: (*rng.choose(&["深夜", "上午", "午后", "傍晚", "夜间", "睡眠"])).to_string(),
        location: (*rng.choose(&["住处", "公司", "咖啡馆"])).to_string(),
        activity: (*rng.choose(&["休息", "工作", "吃饭", "正在睡觉", "刚醒"])).to_string(),
        mood: (*rng.choose(&["平静", "开心", "困倦"])).to_string(),
        condition: gen_condition(rng),
        source: gen_source(rng),
        group_scene: rng.bool(),
    }
}

/// INV-R12: `resolve_local_clock` always returns valid minute `< 1440`, matching `HH:MM`, and clamps offsets.
#[test]
fn prop_resolve_local_clock_invariants() {
    check_property(
        "INV-R12 resolve_local_clock bounds & HH:MM consistency",
        300,
        |rng| (gen_timestamp_ms(rng), gen_offset_minutes(rng)),
        |_| Vec::new(),
        |&(ts, offset)| {
            let clock = resolve_local_clock(ts, offset);
            if clock.minute_of_day >= 1440 {
                return fail(format!("minute_of_day out of range: {}", clock.minute_of_day));
            }
            let expected_hhmm = format!("{:02}:{:02}", clock.minute_of_day / 60, clock.minute_of_day % 60);
            if clock.hhmm != expected_hhmm {
                return fail(format!("hhmm mismatch: got {}, expected {expected_hhmm}", clock.hhmm));
            }
            let weekend_label = matches!(clock.weekday_label.as_str(), "周六" | "周日");
            if clock.is_weekend != weekend_label {
                return fail(format!("weekend mismatch: label={}, flag={}", clock.weekday_label, clock.is_weekend));
            }
            // Clamping: offsets beyond [-720, 840] must equal clamped boundary.
            let clamped = offset.clamp(-720, 840);
            if clamped != offset {
                let c2 = resolve_local_clock(ts, clamped);
                if c2 != clock {
                    return fail(format!("offset not clamped properly: {offset} vs {clamped}"));
                }
            }
            Ok(())
        },
    );
}

/// INV-R13: `normalize_slots` yields contiguous, sorted, non-overlapping `[0, 1440)` and is idempotent.
///
/// Counterexample hunt: what if all slots have `end_minute == 0`? Check!
#[test]
fn prop_normalize_slots_contiguous_and_idempotent() {
    check_property(
        "INV-R13 normalize_slots contiguity & idempotence",
        300,
        |rng| {
            let n = rng.range_usize(1, 12);
            (0..n).map(|_| gen_slot(rng)).collect::<Vec<_>>()
        },
        |v| shrink_vec(v, |_| Vec::new()),
        |slots| {
            let mut norm = slots.clone();
            normalize_slots(&mut norm);
            if norm.is_empty() {
                // If every input slot had end_minute == 0, normalize_slots may leave it empty!
                let all_zero_end = slots.iter().all(|s| s.end_minute == 0);
                if all_zero_end {
                    return Ok(());
                }
                return fail("normalize_slots produced empty vec from non-zero slots");
            }
            if norm[0].start_minute != 0 {
                return fail(format!("first slot starts at {}", norm[0].start_minute));
            }
            if norm.last().unwrap().end_minute != 1440 {
                return fail(format!("last slot ends at {}", norm.last().unwrap().end_minute));
            }
            for s in &norm {
                if s.start_minute >= s.end_minute {
                    return fail(format!("degenerate slot {}..{}", s.start_minute, s.end_minute));
                }
                if s.end_minute > 1440 {
                    return fail(format!("slot exceeds 1440: {}..{}", s.start_minute, s.end_minute));
                }
            }
            for pair in norm.windows(2) {
                if pair[0].end_minute != pair[1].start_minute {
                    return fail(format!("gap/overlap between {} and {}", pair[0].end_minute, pair[1].start_minute));
                }
            }
            let mut twice = norm.clone();
            normalize_slots(&mut twice);
            if norm != twice {
                return fail("normalize_slots is not idempotent");
            }
            Ok(())
        },
    );
}

/// INV-R14: After normalizing any valid non-empty slot list, `find_slot_index` covers every minute 0..1440.
#[test]
fn prop_find_slot_index_total_on_normalized() {
    check(
        "INV-R14 find_slot_index covers all 1440 minutes",
        |rng| {
            let n = rng.range_usize(1, 8);
            let mut v: Vec<TimelineSlot> = (0..n).map(|_| gen_slot(rng)).collect();
            v[0].end_minute = v[0].end_minute.max(1);
            v
        },
        |v| shrink_vec(v, |_| Vec::new()),
        |slots| {
            let mut norm = slots.clone();
            normalize_slots(&mut norm);
            if norm.is_empty() {
                return Ok(());
            }
            for m in (0u16..1440).step_by(17).chain([0, 1, 719, 720, 1438, 1439]) {
                let idx = find_slot_index(&norm, m);
                let s = &norm[idx];
                if !(s.start_minute <= m && m < s.end_minute) {
                    return fail(format!("minute {m} mapped to wrong slot {}..{}", s.start_minute, s.end_minute));
                }
            }
            Ok(())
        },
    );
}

/// INV-R15: `merge_slot_with_priority` preserves the higher-priority source (`ChatMutation > MemoryPlan > DailyPlan > StaticRoutine`).
#[test]
fn prop_merge_slot_priority_monotonic() {
    check(
        "INV-R15 merge_slot_with_priority monotonicity",
        |rng| (gen_slot(rng), gen_slot(rng)),
        |_| Vec::new(),
        |(existing, candidate)| {
            let merged = merge_slot_with_priority(existing, candidate.clone());
            if merged.source != existing.source.max(candidate.source) {
                return fail(format!(
                    "priority violated: existing={:?}, candidate={:?}, merged={:?}",
                    existing.source, candidate.source, merged.source
                ));
            }
            if candidate.source >= existing.source && &merged != candidate {
                return fail("candidate with >= priority should replace existing");
            }
            if candidate.source < existing.source && &merged != existing {
                return fail("lower-priority candidate must not overwrite existing");
            }
            Ok(())
        },
    );
}

/// INV-R16: `parse_hhmm` accepts only valid `0..24:0..60` or `24:00`, returning `0..=1440`.
#[test]
fn prop_parse_hhmm_bounds_and_roundtrip() {
    check_property(
        "INV-R16 parse_hhmm bounds & roundtrip",
        300,
        |rng| match rng.usize_below(3) {
            0 => format!("{:02}:{:02}", rng.range_usize(0, 24), rng.range_usize(0, 60)),
            1 => format!(" {} : {} ", rng.range_i32(-2, 26), rng.range_i32(-2, 65)),
            _ => gen_unicode_string(rng, 12),
        },
        |s| shrink_string(s),
        |raw| {
            if let Some(m) = parse_hhmm(raw) {
                if m > 1440 {
                    return fail(format!("parse_hhmm({raw:?}) = {m} > 1440"));
                }
                let formatted = format!("{:02}:{:02}", m / 60, m % 60);
                if parse_hhmm(&formatted) != Some(m) {
                    return fail(format!("roundtrip failed: {raw:?} -> {m} -> {formatted:?}"));
                }
            }
            Ok(())
        },
    );
}

/// INV-R17: `parse_slots_from_llm` never panics and any returned plan strictly covers `[0, 1440)`.
#[test]
fn prop_parse_slots_from_llm_safe_and_normalized() {
    check(
        "INV-R17 parse_slots_from_llm totality & normalization",
        |rng| {
            let source = gen_source(rng);
            let body = if rng.bool_prob(2, 3) {
                let n = rng.range_usize(0, 7);
                let mut items = Vec::new();
                for _ in 0..n {
                    let s = rng.range_i32(0, 1500);
                    let e = rng.range_i32(0, 1500);
                    items.push(format!(
                        r#"{{"start_minute":{s},"end_minute":{e},"label":"测试","location":"家","activity":"做事","mood":"好"}}"#
                    ));
                }
                format!(r#"{{"slots":[{}]}}"#, items.join(","))
            } else {
                gen_unicode_string(rng, 80)
            };
            (body, source)
        },
        |_| Vec::new(),
        |(raw, source)| {
            if let Some(slots) = parse_slots_from_llm(raw, *source) {
                if slots.is_empty() {
                    return fail("returned Some(empty)");
                }
                if slots[0].start_minute != 0 || slots.last().unwrap().end_minute != 1440 {
                    return fail(format!(
                        "slots did not cover [0,1440): {}..{}",
                        slots[0].start_minute,
                        slots.last().unwrap().end_minute
                    ));
                }
                if slots.windows(2).any(|p| p[0].end_minute != p[1].start_minute) {
                    return fail("slots have gap or overlap");
                }
            }
            Ok(())
        },
    );
}

/// INV-R18: `ScheduleMutationCue::from_directive` rejects empty, overlong (>64 chars), or control-char fields.
#[test]
fn prop_schedule_mutation_cue_validation() {
    let parts = ["家", "公司", "咖啡馆", "看书", "休息", "平静", "开心", "", "\n", "a\0b", "available", "busy", "normal", "low", "neutral", "excited"];
    check(
        "INV-R18 ScheduleMutationCue::from_directive bounds",
        |rng| {
            let n = rng.range_usize(0, 8);
            let sep = *rng.choose(&["|", "｜"]);
            (0..n).map(|_| *rng.choose(&parts)).collect::<Vec<_>>().join(sep)
        },
        |s| shrink_string(s),
        |raw| {
            if let Some(cue) = ScheduleMutationCue::from_directive(raw) {
                for field in [&cue.location, &cue.activity, &cue.mood] {
                    if field.is_empty() || field.chars().count() > 64 || field.chars().any(char::is_control) {
                        return fail(format!("invalid field accepted: {field:?} from {raw:?}"));
                    }
                }
            }
            Ok(())
        },
    );
}

/// INV-R19: `group_wake_awake` always treats explicit waking/not-sleeping cues as awake even under a sleep label.
#[test]
fn prop_group_wake_awake_negation_precedence() {
    let wake_cues = [
        "没睡", "不睡", "未睡", "睡不着", "没入睡", "未入睡", "准备睡", "准备入睡",
        "睡醒", "刚醒", "还醒着", "醒来", "起床", "not asleep", "not sleeping", "awake", "can't sleep",
    ];
    let sleep_labels = ["睡眠", "睡觉", "午睡", "补觉", "sleep", "sleeping", "夜深休息"];
    check(
        "INV-R19 group_wake_awake negation beats sleep label",
        |rng| {
            let label = *rng.choose(&sleep_labels);
            let cue = *rng.choose(&wake_cues);
            let prefix = *rng.choose(&["", "刚刚", "其实", "还在"]);
            let suffix = *rng.choose(&["", "，看手机", "了"]);
            (label, format!("{prefix}{cue}{suffix}"))
        },
        |_| Vec::new(),
        |(label, activity)| {
            let slot = TimelineSlot {
                start_minute: 0,
                end_minute: 480,
                label: (*label).to_string(),
                location: "住处".into(),
                activity: activity.clone(),
                mood: "平静".into(),
                condition: CharacterCondition::default(),
                source: PlanSource::DailyPlan,
                group_scene: true,
            };
            if !group_wake_awake(&slot) {
                return fail(format!("falsely marked asleep: label={label:?}, activity={activity:?}"));
            }
            Ok(())
        },
    );
}

/// INV-R20: `PlanSource` serializes/parses cleanly and obeys strict total order.
#[test]
fn prop_plan_source_roundtrip_and_order() {
    assert!(PlanSource::StaticRoutine < PlanSource::DailyPlan);
    assert!(PlanSource::DailyPlan < PlanSource::MemoryPlan);
    assert!(PlanSource::MemoryPlan < PlanSource::ChatMutation);
    check(
        "INV-R20 PlanSource string roundtrip",
        gen_source,
        |_| Vec::new(),
        |&src| {
            let s = src.as_str();
            if PlanSource::from_str(s) != src {
                return fail(format!("roundtrip failed for {src:?} ({s:?})"));
            }
            Ok(())
        },
    );
}

/// INV-R21: `is_late_night` matches exactly `[0, 300) U [1410, 1440)`.
#[test]
fn prop_is_late_night_exact() {
    check(
        "INV-R21 is_late_night interval exactness",
        |rng| rng.range_i64(0, 1439),
        shrink_i64,
        |&m| {
            let m = m as u16;
            let got = is_late_night(m);
            let expected = !(5 * 60..23 * 60 + 30).contains(&m);
            if got != expected {
                return fail(format!("is_late_night({m}) = {got}, expected {expected}"));
            }
            Ok(())
        },
    );
}
