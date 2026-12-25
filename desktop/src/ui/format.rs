//! Shared display conventions. Callers supply the clock so a list uses one consistent instant.

use chrono::{DateTime, Local, Utc};

const UNITS: [&str; 7] = ["B", "KB", "MB", "GB", "TB", "PB", "EB"];

fn scale(bytes: u64, last: usize) -> (f64, usize) {
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024. && unit < last {
        value /= 1024.;
        unit += 1;
    }
    (value, unit)
}

/// Three significant digits for live traffic, including the transition to the next decimal width.
pub(super) fn byte_parts(bytes: u64) -> (String, &'static str) {
    let (value, unit) = scale(bytes, UNITS.len() - 1);
    let digits = if value >= 99.95 {
        0
    } else if value >= 9.995 {
        1
    } else {
        2
    };
    (format!("{value:.digits$}"), UNITS[unit])
}

pub(super) fn bytes(bytes: u64) -> String {
    let (value, unit) = byte_parts(bytes);
    format!("{value} {unit}")
}

pub(super) fn speed(rate: u64) -> String {
    format!("{}/s", bytes(rate))
}

pub(super) fn traffic(bytes: u64) -> String {
    let (value, unit) = byte_parts(bytes);
    format!("{value}{unit}")
}

/// Backups and core downloads display binary size units, capped at GiB.
pub(super) fn file_size(bytes: u64) -> String {
    let (value, unit) = scale(bytes, 3);
    let digits = unit.saturating_sub(1);
    format!("{value:.digits$} {}", ["B", "KiB", "MiB", "GiB"][unit])
}

pub(super) fn provider_bytes(bytes: i64) -> String {
    let (value, unit) = scale(bytes.max(0) as u64, 4);
    let digits = if unit == 0 { 0 } else { 2 };
    format!("{value:.digits$} {}", UNITS[unit])
}

/// Supply the exact tokens from the template, including their braces.
pub(super) fn template(text: &str, replacements: &[(&str, &str)]) -> String {
    replacements
        .iter()
        .fold(text.to_owned(), |text, &(token, value)| text.replace(token, value))
}

const DAY: i64 = 86_400;
const DATE: &str = "%Y-%m-%d";
const DATE_TIME: &str = "%Y-%m-%d %H:%M";

fn local_timestamp(seconds: impl TryInto<i64>, pattern: &str) -> String {
    seconds
        .try_into()
        .ok()
        .filter(|&s| s > 0)
        .and_then(|s| DateTime::from_timestamp(s, 0))
        .map_or_else(
            || "-".to_owned(),
            |t| t.with_timezone(&Local).format(pattern).to_string(),
        )
}

pub(super) fn expiry_date(seconds: impl TryInto<i64>) -> String {
    local_timestamp(seconds, DATE)
}

pub(super) fn datetime(seconds: impl TryInto<i64>) -> String {
    local_timestamp(seconds, DATE_TIME)
}

/// Missing or invalid subscriptions have no countdown. A partial day counts as one.
pub(super) fn days_remaining(expire: impl TryInto<i64>, now: i64) -> Option<u64> {
    let seconds = expire.try_into().ok().filter(|&s| s > 0)?;
    let remaining = seconds.saturating_sub(now).max(0) as u64;
    Some(remaining.div_ceil(DAY as u64))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ExpireState {
    None,
    Normal,
    Soon,
    Expired,
}

pub(super) fn expire_state_at(expire: u64, now: i64) -> ExpireState {
    match days_remaining(expire, now) {
        None => ExpireState::None,
        Some(0) => ExpireState::Expired,
        Some(1..=7) => ExpireState::Soon,
        Some(_) => ExpireState::Normal,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AgeStyle {
    Backup,
    Profile,
    Provider,
}

fn age(time: DateTime<Utc>, seconds: i64, style: AgeStyle) -> String {
    if seconds < 0 && style != AgeStyle::Profile || seconds >= 30 * DAY {
        let pattern = if seconds < 0 || style == AgeStyle::Backup {
            DATE_TIME
        } else {
            DATE
        };
        return time.with_timezone(&Local).format(pattern).to_string();
    }
    let (count, short, long) = match seconds {
        ..60 if style != AgeStyle::Provider => return "just now".to_owned(),
        ..60 => (seconds, "s", "second"),
        60..3600 => (seconds / 60, "m", "minute"),
        3600..DAY => (seconds / 3600, "h", "hour"),
        _ => (seconds / DAY, "d", "day"),
    };
    if style == AgeStyle::Backup {
        let plural = if count == 1 { "" } else { "s" };
        format!("{count} {long}{plural} ago")
    } else {
        format!("{count}{short} ago")
    }
}

pub(super) fn relative_time(time: DateTime<Utc>, now: DateTime<Utc>) -> String {
    age(time, (now - time).num_seconds(), AgeStyle::Backup)
}

pub(super) fn provider_time(raw: Option<&str>, now: DateTime<Utc>) -> String {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return "-".to_owned();
    };
    let Ok(parsed) = DateTime::parse_from_rfc3339(raw) else {
        return raw.to_owned();
    };
    let time = parsed.with_timezone(&Utc);
    age(time, (now - time).num_seconds(), AgeStyle::Provider)
}

pub(super) fn profile_time(updated: usize, now: i64) -> String {
    let Some(seconds) = i64::try_from(updated).ok().filter(|&s| s > 0) else {
        return String::new();
    };
    let elapsed = now.saturating_sub(seconds);
    if elapsed < 60 {
        return "just now".to_owned();
    }
    DateTime::from_timestamp(seconds, 0).map_or_else(|| "-".to_owned(), |time| age(time, elapsed, AgeStyle::Profile))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeDelta;

    #[test]
    fn preserves_precision_spacing_and_caps() {
        assert_eq!(bytes(0), "0.00 B");
        assert_eq!(byte_parts(1023), ("1023".to_owned(), "B"));
        assert_eq!(speed(1024), "1.00 KB/s");
        assert_eq!(traffic(10 * 1024), "10.0KB");
        assert_eq!(bytes(100 * 1024), "100 KB");
        assert_eq!(bytes(u64::MAX), "16.0 EB");
        assert_eq!(provider_bytes(-1), "0 B");
        assert_eq!(provider_bytes(1 << 50), "1024.00 TB");
        assert_eq!(file_size(512), "512 B");
        assert_eq!(file_size(1024), "1 KiB");
        assert_eq!(file_size(5 << 20), "5.0 MiB");
        assert_eq!(file_size(1 << 40), "1024.00 GiB");
    }

    #[test]
    fn substitutes_exact_tokens_in_order() {
        assert_eq!(
            template("{a} {{b}} {a} {c}", &[("{a}", "猫"), ("{{b}}", "2")]),
            "猫 2 猫 {c}"
        );
    }

    #[test]
    fn missing_expired_and_seven_day_boundary() {
        assert_eq!(expiry_date(-1), "-");
        assert_eq!(datetime(u64::MAX), "-");
        assert_eq!(days_remaining(0, 10), None);
        assert_eq!(expire_state_at(u64::MAX, 0), ExpireState::None);
        assert_eq!(expire_state_at(10, 10), ExpireState::Expired);
        assert_eq!(days_remaining(11, 10), Some(1));
        assert_eq!(expire_state_at(7 * 86400, 0), ExpireState::Soon);
        assert_eq!(expire_state_at(7 * 86400 + 1, 0), ExpireState::Normal);
    }

    #[test]
    fn ages_keep_source_specific_dates_and_missing_values() {
        let time = DateTime::UNIX_EPOCH + TimeDelta::days(1);
        let stamp = time.to_rfc3339();
        assert_eq!(relative_time(time, time + TimeDelta::seconds(59)), "just now");
        assert_eq!(relative_time(time, time + TimeDelta::minutes(1)), "1 minute ago");
        assert_eq!(relative_time(time, time + TimeDelta::hours(2)), "2 hours ago");
        assert_eq!(relative_time(time, time + TimeDelta::days(30)), datetime(DAY));
        assert_eq!(provider_time(None, time), "-");
        assert_eq!(provider_time(Some(" invalid "), time), "invalid");
        assert_eq!(provider_time(Some(&stamp), time), "0s ago");
        assert_eq!(provider_time(Some(&stamp), time - TimeDelta::seconds(1)), datetime(DAY));
        assert_eq!(
            provider_time(Some(&stamp), time + TimeDelta::days(30)),
            expiry_date(DAY)
        );
        assert_eq!(profile_time(0, DAY), "");
        assert_eq!(profile_time(10, 9), "just now");
        assert_eq!(profile_time(10, 190), "3m ago");
        assert_eq!(profile_time(10, DAY + 10), "1d ago");
    }
}
