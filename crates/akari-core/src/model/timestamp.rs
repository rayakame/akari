use std::fmt;

use serde::de::{self, Deserialize, Deserializer, Visitor};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// A point in time that Discord sends as an ISO 8601 string.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(OffsetDateTime);

impl Timestamp {
    /// Milliseconds since the Unix epoch.
    pub fn unix_millis(self) -> i64 {
        self.0.unix_timestamp() * 1000 + i64::from(self.0.millisecond())
    }

    // Outside the years 1–9999 it falls back to the Unix epoch.
    pub(crate) fn from_unix_millis(unix_millis: i64) -> Self {
        Self::from_unix_nanos_wide(i128::from(unix_millis) * 1_000_000)
    }

    // Discord's timestamps carry microseconds, which milliseconds would lose.
    pub(crate) fn unix_nanos(self) -> i64 {
        i64::try_from(self.0.unix_timestamp_nanos()).unwrap_or(0)
    }

    pub(crate) fn from_unix_nanos(unix_nanos: i64) -> Self {
        Self::from_unix_nanos_wide(i128::from(unix_nanos))
    }

    // As JavaScript's `Date.toISOString()`, which the official client's cursors are.
    pub(crate) fn iso_millis(self) -> Option<String> {
        let time = self.0.checked_to_offset(time::UtcOffset::UTC)?;
        if !(0..=9999).contains(&time.year()) {
            return None;
        }
        Some(format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
            time.year(),
            u8::from(time.month()),
            time.day(),
            time.hour(),
            time.minute(),
            time.second(),
            time.millisecond()
        ))
    }

    fn from_unix_nanos_wide(unix_nanos: i128) -> Self {
        Self(
            OffsetDateTime::from_unix_timestamp_nanos(unix_nanos)
                .unwrap_or(OffsetDateTime::UNIX_EPOCH),
        )
    }
}

impl<'de> Deserialize<'de> for Timestamp {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_str(TimestampVisitor)
    }
}

struct TimestampVisitor;

impl Visitor<'_> for TimestampVisitor {
    type Value = Timestamp;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("an ISO 8601 timestamp")
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<Timestamp, E> {
        OffsetDateTime::parse(value, &Rfc3339)
            .map(Timestamp)
            .map_err(|_| E::invalid_value(de::Unexpected::Str(value), &self))
    }
}

/// RFC 3339 with milliseconds, as Discord writes it, for building test payloads.
#[cfg(test)]
pub(crate) fn iso(unix_millis: i64) -> String {
    let time = Timestamp::from_unix_millis(unix_millis).0;
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}000+00:00",
        time.year(),
        u8::from(time.month()),
        time.day(),
        time.hour(),
        time.minute(),
        time.second(),
        time.millisecond()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_round_trip_through_unix_millis() {
        let timestamp = Timestamp::from_unix_millis(1_700_000_000_123);

        assert_eq!(timestamp.unix_millis(), 1_700_000_000_123);
    }

    #[test]
    fn iso_writes_what_the_parser_reads() {
        let written: Timestamp = serde_json::from_value(iso(1_791_461_700_250).into()).unwrap();

        assert_eq!(written.unix_millis(), 1_791_461_700_250);
    }

    #[test]
    fn a_cursor_is_written_as_javascripts_iso_string_in_utc() {
        let pinned: Timestamp =
            serde_json::from_str("\"2026-10-02T11:30:00.250999+02:00\"").unwrap();
        let whole: Timestamp = serde_json::from_str("\"2026-01-05T03:04:05+00:00\"").unwrap();

        assert_eq!(
            pinned.iso_millis().as_deref(),
            Some("2026-10-02T09:30:00.250Z")
        );
        assert_eq!(
            whole.iso_millis().as_deref(),
            Some("2026-01-05T03:04:05.000Z")
        );
    }

    #[test]
    fn extreme_offset_timestamps_do_not_panic_in_iso_millis() {
        let overflow: Timestamp =
            serde_json::from_str("\"9999-12-31T23:59:59.000-01:00\"").unwrap();
        let negative: Timestamp =
            serde_json::from_str("\"0000-01-01T00:00:00.000+01:00\"").unwrap();
        assert_eq!(overflow.iso_millis(), None);
        assert_eq!(negative.iso_millis(), None);
    }

    #[test]
    fn timestamps_round_trip_through_unix_nanos() {
        let timestamp: Timestamp =
            serde_json::from_str("\"2026-10-11T12:00:00.123456+00:00\"").unwrap();

        assert_eq!(
            Timestamp::from_unix_nanos(timestamp.unix_nanos()),
            timestamp
        );
    }
}
