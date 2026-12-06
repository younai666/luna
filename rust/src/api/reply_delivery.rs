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

    pub(crate) fn proactive_rhythm(
        self,
        hint: ReplyTypingRhythm,
        bubbles: &[String],
    ) -> ReplyTypingRhythm {
        if hint != ReplyTypingRhythm::Steady {
            return hint;
        }
        let natural_pause = bubbles.iter().any(|text| {
            let chars = text.chars().count();
            (self == Self::Reflective && chars >= 12)
                || (matches!(self, Self::Busy | Self::Drowsy) && chars >= 26)
                || (chars >= 10 && text.contains('…'))
        });
        if natural_pause {
            ReplyTypingRhythm::SinglePause
        } else {
            hint
        }
    }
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
    let mut pauses = match rhythm {
        ReplyTypingRhythm::Steady => i32::from(attention == ReplyAttention::Reflective),
        ReplyTypingRhythm::SinglePause => 1,
        ReplyTypingRhythm::DoublePause => 2,
    };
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
                    + if bubble.text.starts_with(['但', '…', '而']) {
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
            let pause = pauses > 0
                && characters >= 6
                && (rhythm != ReplyTypingRhythm::Steady || characters >= 28);
            if pause {
                pauses -= 1;
            }
            let pause_ms = if pause {
                1260 + breath + (characters % 11) * 45
            } else {
                0
            };
            let earliest_start = previous_end + quiet;
            let credited = if index == 0 && credit_request_time {
                (result_ready_ms - earliest_start).clamp(0, (budget - 620).max(0))
            } else {
                0
            };
            let remaining = budget - credited;
            let typing_at_ms = if index == 0 {
                earliest_start
                    .max(result_ready_ms)
                    .max(not_before_ms - remaining - pause_ms)
            } else {
                earliest_start
            };
            let pause_at_ms = pause.then_some(typing_at_ms + remaining / 2);
            let resume_at_ms = pause_at_ms.map(|at| at + pause_ms);
            let deliver_at_ms = typing_at_ms + remaining + pause_ms;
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
