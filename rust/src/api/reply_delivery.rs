use serde::{Deserialize, Serialize};

use super::chat_completion::ReplyTypingRhythm;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplyAttention {
    Engaged,
    #[default]
    Regular,
    Busy,
    Drowsy,
    Reflective,
}

#[derive(Debug, Clone)]
pub struct ReplyDeliveryBubble {
    pub text: String,
    pub recalled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplyDeliveryTiming {
    pub typing_at_ms: i64,
    pub deliver_at_ms: i64,
    pub pause_at_ms: Option<i64>,
    pub resume_at_ms: Option<i64>,
    pub recall_until_ms: Option<i64>,
}

impl ReplyAttention {
    pub(crate) fn with_chat_gap(self, gap_ms: Option<i64>) -> Self {
        if self == Self::Regular && gap_ms.is_some_and(|gap| (0..=180_000).contains(&gap)) {
            Self::Engaged
        } else {
            self
        }
    }

    pub(crate) fn followup_delay_sec(self) -> u32 {
        match self {
            Self::Engaged => 4,
            Self::Regular => 5,
            Self::Reflective => 6,
            Self::Busy => 7,
            Self::Drowsy => 8,
        }
    }

    fn natural_pause(self, text: &str, characters: i64, first: bool) -> bool {
        characters >= 4
            && (starts_hesitation(text) || text.contains('…'))
            || self == Self::Reflective && (characters >= 28 || first && characters >= 6)
            || matches!(self, Self::Busy | Self::Drowsy) && characters >= 26
    }
}

fn starts_hesitation(text: &str) -> bool {
    let text = text.trim_start();
    ["不过", "但是", "其实", "算了", "只是"]
        .iter()
        .any(|cue| text.starts_with(cue))
}

#[flutter_rust_bridge::frb(sync)]
pub fn reply_reading_ms(attention: ReplyAttention, characters: u32, photos: u32) -> i64 {
    let notice_and_think = match attention {
        ReplyAttention::Engaged => 1100,
        ReplyAttention::Regular => 1750,
        ReplyAttention::Busy => 3150,
        ReplyAttention::Drowsy => 2800,
        ReplyAttention::Reflective => 2300,
    };
    let text = i64::from(characters);
    let photos = i64::from(photos);
    // Long paragraphs take longer to scan, with a progressively smaller cost
    // per extra character. Seeing an attachment has its own reading budget.
    notice_and_think
        + 36 * text.min(240)
        + 12 * (text - 240).max(0)
        + if photos == 0 {
            0
        } else {
            2200 + 750 * (photos - 1)
        }
}

/// Absolute times shared by history, typing indicators and Android notifications.
/// `not_before_ms` also lets a foreground continuation preload silently.
#[flutter_rust_bridge::frb(sync)]
pub fn plan_reply_delivery(
    bubbles: Vec<ReplyDeliveryBubble>,
    attention: ReplyAttention,
    rhythm: ReplyTypingRhythm,
    ready_to_type_ms: i64,
    result_ready_ms: i64,
    not_before_ms: i64,
    credit_request_time: bool,
) -> Vec<ReplyDeliveryTiming> {
    let (char_ms, tail, breath) = match attention {
        ReplyAttention::Engaged => (245, 4100, 0),
        ReplyAttention::Regular => (330, 4800, 120),
        ReplyAttention::Busy => (295, 4600, 300),
        ReplyAttention::Drowsy => (505, 6900, 500),
        ReplyAttention::Reflective => (365, 5400, 240),
    };
    let mut pauses = if rhythm == ReplyTypingRhythm::SinglePause { 1 } else { 2 };
    let mut previous_end = ready_to_type_ms;
    let mut after_recall = false;
    bubbles
        .into_iter()
        .enumerate()
        .map(|(index, bubble)| {
            let characters = bubble.text.chars().count() as i64;
            let raw = characters * char_ms;
            let extra = (raw - 1800).max(0);
            let budget = if characters == 0 {
                520
            } else {
                raw.min(1800) + tail * extra / (tail + extra)
            };
            let quiet = if index == 0 {
                0
            } else {
                210 + breath
                    + characters.min(35) * 12
                    + if after_recall { 650 } else { 0 }
                    + if bubble.text.starts_with(['但', '…', '而']) || starts_hesitation(&bubble.text) {
                        380
                    } else {
                        0
                    }
                    + if attention == ReplyAttention::Busy && index % 3 == 2 {
                        520
                    } else {
                        0
                    }
            };
            let natural = !bubble.recalled && attention.natural_pause(&bubble.text, characters, index == 0);
            let pause = pauses > 0
                && (natural || rhythm != ReplyTypingRhythm::Steady && characters >= 6);
            if pause {
                pauses -= 1;
            }
            let earliest_start = previous_end + quiet;
            let credited = if index == 0 && credit_request_time {
                (result_ready_ms - earliest_start).clamp(0, (budget - 620).max(0))
            } else {
                0
            };
            let remaining = budget - credited;
            let (typing_ms, pause_offset, pause_ms) = if pause && natural && index == 0 && characters <= 12 {
                let lead = 1200 + characters % 5 * 90;
                (lead + 540 + characters % 4 * 70, lead, 1500 + characters % 5 * 110)
            } else if pause {
                (remaining, remaining / 2, 1260 + breath + characters % 11 * 45)
            } else {
                (remaining, 0, 0)
            };
            let typing_at_ms = if index == 0 {
                earliest_start
                    .max(result_ready_ms)
                    .max(not_before_ms - typing_ms - pause_ms)
            } else {
                earliest_start
            };
            let pause_at_ms = pause.then_some(typing_at_ms + pause_offset);
            let resume_at_ms = pause_at_ms.map(|at| at + pause_ms);
            let deliver_at_ms = typing_at_ms + typing_ms + pause_ms;
            let recall_until_ms = bubble
                .recalled
                .then_some(deliver_at_ms + 1500 + (characters * 18).min(900));
            after_recall = bubble.recalled;
            previous_end = recall_until_ms.unwrap_or(deliver_at_ms);
            ReplyDeliveryTiming {
                typing_at_ms,
                deliver_at_ms,
                pause_at_ms,
                resume_at_ms,
                recall_until_ms,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_budget_scales_with_text_and_photos() {
        assert_eq!(
            ReplyAttention::Regular.with_chat_gap(Some(100)),
            ReplyAttention::Engaged
        );
        assert_eq!(
            ReplyAttention::Busy.with_chat_gap(Some(100)),
            ReplyAttention::Busy
        );
        let short = reply_reading_ms(ReplyAttention::Engaged, 4, 0);
        assert!(short > 1_000);
        assert!(reply_reading_ms(ReplyAttention::Engaged, 200, 0) - short > 4_000);
        assert!(reply_reading_ms(ReplyAttention::Engaged, 4, 1) - short > 2_000);
    }

    fn natural_plan(attention: ReplyAttention, texts: &[&str]) -> Vec<ReplyDeliveryTiming> {
        plan_reply_delivery(
            texts
                .iter()
                .map(|&text| ReplyDeliveryBubble { text: text.into(), recalled: false })
                .collect(),
            attention,
            ReplyTypingRhythm::Steady,
            0,
            5_000,
            7_000,
            true,
        )
    }

    #[test]
    fn natural_pauses_follow_cues_and_stop_after_two() {
        let paused = |texts: &[&str]| {
            natural_plan(ReplyAttention::Regular, texts)
                .iter()
                .enumerate()
                .filter_map(|(index, timing)| timing.pause_at_ms.map(|_| index))
                .collect::<Vec<_>>()
        };
        assert!(paused(&["收到啦", "等会儿见"]).is_empty());
        assert_eq!(paused(&["收到啦", "其实我还有个想法"]), [1]);
        assert_eq!(paused(&["收到啦", "不过说真的", "我想想…", "算了先聊这件事"]), [1, 2]);
    }

    #[test]
    fn a_short_hesitation_types_pauses_and_resumes_before_delivery() {
        for (attention, text) in [
            (ReplyAttention::Reflective, "我想了想还是这样"),
            (ReplyAttention::Engaged, "其实也不着急"),
        ] {
            let timing = &natural_plan(attention, &[text, "就这么定了"])[0];
            let pause = timing.pause_at_ms.unwrap();
            let resume = timing.resume_at_ms.unwrap();
            assert!(timing.typing_at_ms >= 5_000);
            assert!((1_200..=1_600).contains(&(pause - timing.typing_at_ms)));
            assert!((1_500..=2_000).contains(&(resume - pause)));
            assert!((500..=800).contains(&(timing.deliver_at_ms - resume)));
            assert!(timing.deliver_at_ms >= 7_000);
        }
    }

    #[test]
    fn automatic_followup_delay_moves_with_attention() {
        assert_eq!(
            [ReplyAttention::Engaged, ReplyAttention::Regular, ReplyAttention::Reflective,
             ReplyAttention::Busy, ReplyAttention::Drowsy].map(ReplyAttention::followup_delay_sec),
            [4, 5, 6, 7, 8],
        );
    }

    #[test]
    fn delivery_credits_provider_time_and_preloads_a_short_followup_silently() {
        let bubbles = |text: &str| {
            vec![ReplyDeliveryBubble {
                text: text.into(),
                recalled: false,
            }]
        };
        let plan = |text: &str, ready, result, earliest, credit| {
            plan_reply_delivery(
                bubbles(text),
                ReplyAttention::Regular,
                ReplyTypingRhythm::Steady,
                ready,
                result,
                earliest,
                credit,
            )
            .remove(0)
        };
        let fast = plan("先听我说完这件事", 2_000, 200, 0, true);
        let slow = plan("先听我说完这件事", 2_000, 3_500, 0, true);
        assert_eq!(fast.typing_at_ms, 2_000);
        assert_eq!(fast.deliver_at_ms, slow.deliver_at_ms);
        assert_eq!(
            plan("先听我说完这件事", 2_000, 15_000, 0, true).deliver_at_ms,
            15_620
        );
        let short_followup = plan("好", 0, 0, 6_000, false);
        assert_eq!(
            (short_followup.typing_at_ms, short_followup.deliver_at_ms),
            (5_670, 6_000)
        );
    }
}
