//! Time helpers shared by the crate. All protocol timestamps are RFC 3339 UTC
//! strings with millisecond precision (`2026-08-24T21:00:00.000Z`).

use chrono::{DateTime, SecondsFormat, Utc};

/// Current time in Unix milliseconds.
pub(crate) fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

/// Parse an RFC 3339 timestamp into Unix milliseconds. `None` for a malformed value.
pub(crate) fn parse_rfc3339_ms(input: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(input)
        .ok()
        .map(|dt| dt.timestamp_millis())
}

/// Format Unix milliseconds as `YYYY-MM-DDTHH:MM:SS.sssZ`.
pub(crate) fn format_rfc3339_ms(ms: i64) -> String {
    DateTime::<Utc>::from_timestamp_millis(ms)
        .map(|dt| dt.to_rfc3339_opts(SecondsFormat::Millis, true))
        .unwrap_or_default()
}
