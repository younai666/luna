use std::ops::Add;
use std::time::SystemTime;

pub(crate) use jiff::SignedDuration;
pub(crate) use jiff::tz::Offset;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MessageTime {
    timestamp: jiff::Timestamp,
    offset: Offset,
}

impl Default for MessageTime {
    fn default() -> Self {
        Self {
            timestamp: jiff::Timestamp::UNIX_EPOCH,
            offset: Offset::UTC,
        }
    }
}

impl MessageTime {
    pub(crate) fn from_timestamp_millis(ms: i64) -> Option<Self> {
        Some(Self {
            timestamp: jiff::Timestamp::from_millisecond(ms).ok()?,
            offset: Offset::UTC,
        })
    }

    pub(crate) fn with_timezone(self, offset: Offset) -> Self {
        Self {
            timestamp: self.timestamp,
            offset,
        }
    }

    pub(crate) fn parse_from_rfc3339(raw: &str) -> Option<Self> {
        let timestamp: jiff::Timestamp = raw.parse().ok()?;
        let offset = jiff::fmt::temporal::Pieces::parse(raw)
            .ok()
            .and_then(|p| p.offset())
            .map(|o| o.to_numeric_offset())
            .unwrap_or(Offset::UTC);
        Some(Self { timestamp, offset })
    }

    pub(crate) fn parse_from_rfc2822(raw: &str) -> Option<Self> {
        let zdt = jiff::fmt::rfc2822::parse(raw.trim()).ok()?;
        Some(Self {
            timestamp: zdt.timestamp(),
            offset: zdt.offset(),
        })
    }

    pub(crate) fn into_system_time(self) -> SystemTime {
        let secs = self.timestamp.as_second();
        let nanos = self.timestamp.subsec_nanosecond().max(0) as u32;
        if secs >= 0 {
            SystemTime::UNIX_EPOCH + std::time::Duration::new(secs as u64, nanos)
        } else {
            SystemTime::UNIX_EPOCH - std::time::Duration::new(secs.unsigned_abs(), 0)
                + std::time::Duration::from_nanos(u64::from(nanos))
        }
    }

    pub(crate) fn timestamp_millis(self) -> i64 {
        self.timestamp.as_millisecond()
    }

    pub(crate) fn timestamp(self) -> i64 {
        self.timestamp.as_second()
    }

    pub(crate) fn offset(self) -> Offset {
        self.offset
    }

    pub(crate) fn local_datetime(self) -> jiff::civil::DateTime {
        self.offset.to_datetime(self.timestamp)
    }

    pub(crate) fn date_naive(self) -> jiff::civil::Date {
        self.local_datetime().date()
    }

    pub(crate) fn weekday(self) -> jiff::civil::Weekday {
        self.date_naive().weekday()
    }

    pub(crate) fn hour(self) -> u32 {
        self.local_datetime().hour().max(0) as u32
    }

    pub(crate) fn minute(self) -> u32 {
        self.local_datetime().minute().max(0) as u32
    }

    pub(crate) fn signed_duration_since(self, earlier: Self) -> SignedDuration {
        self.timestamp.duration_since(earlier.timestamp)
    }

    pub(crate) fn format_hhmm(self) -> String {
        let dt = self.local_datetime();
        format!("{:02}:{:02}", dt.hour(), dt.minute())
    }

    pub(crate) fn format_minute(self) -> String {
        let dt = self.local_datetime();
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}",
            dt.year(),
            dt.month(),
            dt.day(),
            dt.hour(),
            dt.minute()
        )
    }

    pub(crate) fn to_rfc3339(self) -> String {
        let dt = self.local_datetime();
        let secs = self.offset.seconds();
        if secs == 0 {
            format!(
                "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
                dt.year(),
                dt.month(),
                dt.day(),
                dt.hour(),
                dt.minute(),
                dt.second()
            )
        } else {
            let sign = if secs >= 0 { '+' } else { '-' };
            let abs = secs.unsigned_abs();
            format!(
                "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{sign}{:02}:{:02}",
                dt.year(),
                dt.month(),
                dt.day(),
                dt.hour(),
                dt.minute(),
                dt.second(),
                abs / 3600,
                (abs % 3600) / 60
            )
        }
    }
}

impl Add<SignedDuration> for MessageTime {
    type Output = Self;

    fn add(self, rhs: SignedDuration) -> Self {
        Self {
            timestamp: self.timestamp.checked_add(rhs).unwrap_or(self.timestamp),
            offset: self.offset,
        }
    }
}

pub(crate) fn parse_message_time(raw: Option<&str>) -> Option<MessageTime> {
    MessageTime::parse_from_rfc3339(raw?)
}

pub(crate) fn offset_east_seconds(seconds: i32) -> Option<Offset> {
    Offset::from_seconds(seconds).ok()
}

pub(crate) fn utc_date_from_timestamp(secs: i64) -> Option<jiff::civil::Date> {
    jiff::Timestamp::from_second(secs)
        .ok()
        .map(|ts| Offset::UTC.to_datetime(ts).date())
}

pub(crate) fn parse_date_fmt(fmt: &str, input: &str) -> Option<jiff::civil::Date> {
    jiff::fmt::strtime::parse(fmt, input)
        .ok()
        .and_then(|t| t.to_date().ok())
}

pub(crate) fn parse_datetime_fmt(fmt: &str, input: &str) -> Option<jiff::civil::DateTime> {
    jiff::fmt::strtime::parse(fmt, input)
        .ok()
        .and_then(|t| t.to_datetime().ok())
}

pub(crate) fn parse_time_fmt(fmt: &str, input: &str) -> Option<jiff::civil::Time> {
    jiff::fmt::strtime::parse(fmt, input)
        .ok()
        .and_then(|t| t.to_time().ok())
}

pub(crate) fn date_to_utc_millis(date: jiff::civil::Date) -> i64 {
    Offset::UTC
        .to_timestamp(date.at(0, 0, 0, 0))
        .map(|ts| ts.as_millisecond())
        .unwrap_or(0)
}

pub(crate) struct MessageGap {
    pub previous: MessageTime,
    pub current: MessageTime,
    pub elapsed: SignedDuration,
}

impl MessageGap {
    pub(crate) fn between(
        previous: Option<MessageTime>,
        current: Option<MessageTime>,
    ) -> Option<Self> {
        let previous = previous?;
        let current = current?;
        let elapsed = current.signed_duration_since(previous);
        (elapsed > SignedDuration::ZERO).then_some(Self {
            previous,
            current,
            elapsed,
        })
    }

    pub(crate) fn is_break(&self, threshold: SignedDuration) -> bool {
        self.elapsed >= threshold || self.previous.date_naive() != self.current.date_naive()
    }
}
