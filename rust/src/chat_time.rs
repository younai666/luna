use chrono::{DateTime, FixedOffset, TimeDelta};

pub(crate) type MessageTime = DateTime<FixedOffset>;

pub(crate) fn parse_message_time(raw: Option<&str>) -> Option<MessageTime> {
    MessageTime::parse_from_rfc3339(raw?).ok()
}

pub(crate) struct MessageGap {
    pub previous: MessageTime,
    pub current: MessageTime,
    pub elapsed: TimeDelta,
}

impl MessageGap {
    pub(crate) fn between(
        previous: Option<MessageTime>,
        current: Option<MessageTime>,
    ) -> Option<Self> {
        let previous = previous?;
        let current = current?;
        let elapsed = current.signed_duration_since(previous);
        (elapsed > TimeDelta::zero()).then_some(Self {
            previous,
            current,
            elapsed,
        })
    }

    pub(crate) fn is_break(&self, threshold: TimeDelta) -> bool {
        self.elapsed >= threshold || self.previous.date_naive() != self.current.date_naive()
    }
}
