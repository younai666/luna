//! Local, read-only defaults for group schedules. Explicit clock times must
//! be next to a sleep/wake verb; unrelated times in a persona are not alarms.
use super::{fallback_slots, overlay_slot, CharacterCardDto, LocalClock, TimelineSlot};

fn has(text: &str, cues: &[&str]) -> bool {
    cues.iter().any(|cue| text.contains(cue))
}

fn explicit_hours(text: &str) -> (Option<u16>, Option<u16>) {
    let (mut bed, mut wake) = (None, None);
    for (pos, sep) in text.match_indices(['点', '时', ':', '：']) {
        let before = text[..pos].trim_end();
        let prefix = before.trim_end_matches(|c: char| {
            c.is_ascii_digit() || "零一二两三四五六七八九十".contains(c)
        });
        let hour = &before[prefix.len()..];
        let mut h = match hour.parse::<u16>() {
            Ok(h @ 0..=24) => h,
            _ => match [
                "零", "一", "二", "三", "四", "五", "六", "七", "八", "九", "十", "十一", "十二",
            ]
            .iter()
            .position(|&n| n == hour)
            {
                Some(h) => h as u16,
                None if hour == "两" => 2,
                _ => continue,
            },
        };
        let tail = text[pos + sep.len()..].trim_start();
        let (m, action) = if let Some(rest) = tail.strip_prefix('半') {
            (30, rest)
        } else {
            let rest = tail.trim_start_matches(|c: char| c.is_ascii_digit());
            let minutes = &tail[..tail.len() - rest.len()];
            let minute = match minutes.parse::<u16>() {
                Ok(m @ 0..=59) => m,
                _ if minutes.is_empty() && matches!(sep, "点" | "时") => 0,
                _ => continue,
            };
            (minute, rest.trim_start_matches('分'))
        };
        let action = action
            .trim_start()
            .trim_start_matches("左右")
            .trim_start_matches("准时")
            .trim_start_matches(['才', '就']);
        let bedtime = action.starts_with('睡') && !action.starts_with("睡不着")
            || action.starts_with("入睡") || action.starts_with("上床");
        let target = if bedtime {
            &mut bed
        } else if action.starts_with('醒') || action.starts_with("起床") || action.starts_with("起来")
            || action.strip_prefix('起').is_some_and(|rest| !rest.starts_with(char::is_alphabetic))
        {
            &mut wake
        } else {
            continue;
        };
        let period = prefix.trim_end();
        let evening = period.ends_with("晚上") || period.ends_with("每晚");
        if h == 12 && (period.ends_with("凌晨") || evening) {
            h = 0;
        } else if h < 12 && (period.ends_with("下午") || period.ends_with("傍晚")
            || evening && h >= 6 || bedtime && sep == "点" && h >= 8
                && !["上午", "早上", "早晨", "清晨"].iter().any(|p| period.ends_with(p))) {
            h += 12;
        }
        if h < 24 || m == 0 {
            *target = Some((h * 60 + m) % 1440);
        }
    }
    (bed, wake)
}

fn sleep_window(card: &CharacterCardDto, weekend: bool) -> Option<(u16, u16)> {
    let text =
        format!("{}，{}，{}", card.description, card.character_setting, card.scene).to_lowercase();
    let (bed, wake) = explicit_hours(&text);
    let has_trait = |cues: &[&str]| {
        cues.iter().any(|cue| {
            text.match_indices(cue).any(|(i, _)| {
                let before = text[..i].trim_end();
                !["不是", "不", "不爱", "不会", "并非", "not a", "not an"]
                    .iter()
                    .any(|w| before.ends_with(w))
            })
        })
    };
    let (start, end) = if has_trait(&["无需睡眠", "不需要睡眠", "从不睡觉", "never sleeps"])
    {
        return None;
    } else if has_trait(&["夜班", "昼夜颠倒", "昼伏夜出", "夜里工作", "night shift"]) {
        (8 * 60, 16 * 60)
    } else if has_trait(&["夜猫", "熬夜", "晚睡晚起", "凌晨才睡", "夜间活跃", "夜行性", "night owl"]) {
        let bed = if weekend { 4 * 60 } else { 3 * 60 };
        (bed, bed + 450)
    } else if has_trait(&["早睡", "早起", "清晨起床", "early bird"]) {
        (22 * 60, 5 * 60 + 30)
    } else {
        (0, 7 * 60 + 30)
    };
    let duration = (1440 + end - start) % 1440;
    Some(match (bed, wake) {
        (Some(b), Some(w)) if b != w => (b, w),
        (Some(b), _) => (b, (b + duration) % 1440),
        (_, Some(w)) => ((w + 1440 - duration) % 1440, w),
        _ => (start, end),
    })
}

pub(super) fn group_fallback_slots(
    card: &CharacterCardDto,
    clock: &LocalClock,
) -> Vec<TimelineSlot> {
    let mut slots = fallback_slots(card, clock);
    let mut sleep = slots.remove(0);
    let window = sleep_window(card, clock.is_weekend);
    let dawn = sleep.end_minute;
    let morning = window.map_or(dawn, |(_, wake)| wake.min(dawn));
    slots[0].start_minute = morning;
    if morning > 0
        && let Some(last) = slots.last()
    {
        let mut night = last.clone();
        night.start_minute = 0;
        night.end_minute = morning;
        night.activity = "夜里还醒着，忙自己的事，偶尔看看手机".into();
        slots.insert(0, night);
    }
    if let Some((bed, wake)) = window {
        sleep.label = "睡眠".into();
        sleep.activity = "正在睡觉".into();
        sleep.start_minute = bed;
        sleep.end_minute = if bed < wake { wake } else { 1440 };
        overlay_slot(&mut slots, sleep.clone());
        if bed > wake && wake > 0 {
            sleep.start_minute = 0;
            sleep.end_minute = wake;
            overlay_slot(&mut slots, sleep);
        }
    }
    slots
}

pub(crate) fn group_wake_awake(slot: &TimelineSlot) -> bool {
    // A concrete action (including waking up) takes priority over a broad
    // time-block label. Low energy or resting alone does not imply sleep.
    fn sleeping(text: &str) -> Option<bool> {
        let text = text.to_ascii_lowercase();
        if has(&text, &["没睡", "不睡", "未睡", "睡不着", "没入睡", "未入睡", "准备睡", "准备入睡",
            "睡醒", "刚醒", "还醒着", "醒来", "起床", "哄睡", "哄猫睡", "哄娃睡", "哄宝宝睡",
            "陪宝宝睡", "陪猫睡", "陪娃睡", "陪孩子睡", "哄孩子睡", "not asleep", "not sleeping",
            "awake", "can't sleep"]) {
            return Some(false);
        }
        let asleep = has(&text, &["睡觉", "睡眠", "睡中", "补觉", "午睡", "熟睡", "入睡", "就寝",
            "睡了", "睡着", "夜深休息", "睡梦中", "酣睡", "沉睡"])
            || text.split(|ch: char| !ch.is_ascii_alphabetic())
                .any(|word| matches!(word, "sleep" | "sleeping" | "asleep" | "napping"));
        asleep.then_some(true)
    }
    !sleeping(&slot.activity).or_else(|| sleeping(&slot.label)).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::living_timeline::{find_slot_index, resolve_local_clock};

    #[test]
    fn public_routines_cover_the_whole_day_and_respect_explicit_boundaries() {
        let clock = resolve_local_clock(0, 0);
        for (setting, scene, bed, wake) in [
            ("不是夜猫子，不熬夜", "", 0, 450),
            ("经常熬夜", "", 180, 630),
            ("夜猫子", "凌晨四点才睡，上午十一点起床", 240, 660),
            ("", "02:30睡/10:00起", 150, 600),
            ("晚上十点半睡，早晨六点起", "", 1350, 360),
            ("夜猫子", "晚上十二点睡，八点起床", 0, 480),
            ("夜班", "早晨八点睡，下午四点醒", 480, 960),
            ("夜班护士", "", 480, 960),
            ("早睡早起", "每晚20:00跑步", 1320, 330),
            ("", "凌晨两点才睡", 120, 570),
        ] {
            let card = CharacterCardDto {
                character_setting: setting.into(),
                scene: scene.into(),
                ..Default::default()
            };
            let slots = group_fallback_slots(&card, &clock);
            assert_eq!(slots[0].start_minute, 0);
            assert_eq!(slots.last().unwrap().end_minute, 1440);
            assert!(slots.iter().all(|s| s.start_minute < s.end_minute));
            assert!(slots.windows(2).all(|pair| pair[0].end_minute == pair[1].start_minute));
            for minute in [0, (bed + 1439) % 1440, bed, wake - 1, wake, 1439] {
                let asleep = if bed < wake {
                    (bed..wake).contains(&minute)
                } else {
                    minute >= bed || minute < wake
                };
                assert_eq!(
                    group_wake_awake(&slots[find_slot_index(&slots, minute)]),
                    !asleep,
                    "{setting} {scene} at {minute}"
                );
            }
            assert_eq!(fallback_slots(&card, &clock)[0].end_minute, 450);
        }
        let owl = CharacterCardDto { description: "夜猫子".into(), ..Default::default() };
        assert_eq!(sleep_window(&owl, true), Some((240, 690)));
        let card = CharacterCardDto { description: "无需睡眠".into(), ..Default::default() };
        assert!(group_fallback_slots(&card, &clock).iter().all(group_wake_awake));
    }

    #[test]
    fn waking_or_not_yet_asleep_takes_precedence_over_a_sleep_label() {
        let mut slot =
            fallback_slots(&CharacterCardDto::default(), &resolve_local_clock(0, 0)).remove(0);
        slot.label = "睡眠".into();
        for activity in ["午睡醒来", "没睡着", "还未入睡", "准备睡觉", "睡不着在看书", "not asleep"]
        {
            slot.activity = activity.into();
            assert!(group_wake_awake(&slot), "{activity}");
        }
        slot.activity = "安静休息".into();
        assert!(!group_wake_awake(&slot));
        slot.label = "居家".into();
        for activity in ["午睡中", "刚睡着", "熟睡", "night, ASLEEP", "睡梦中", "酣睡"]
        {
            slot.activity = activity.into();
            assert!(!group_wake_awake(&slot), "{activity}");
        }
        slot.activity = "working on the sleepiness survey".into();
        assert!(group_wake_awake(&slot));
    }
}
