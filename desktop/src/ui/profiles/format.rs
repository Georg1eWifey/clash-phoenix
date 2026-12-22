use std::net::IpAddr;
use std::path::Path;
use std::str::FromStr as _;

use chrono::{DateTime, Local};
use clash_verge_profile::PrfExtra;
use clash_verge_subscription::parse_subscription_url;

use crate::cmd::CommandFailure;
use crate::ui::kit::tr;

pub(super) const PROFILE_UPDATE_WORKER_LIMIT: usize = 8;

pub(super) fn invalid_links() -> String {
    tr(
        "profiles.modals.nodes.invalid",
        "Check each node link. Use one supported link per line or a Base64 list.",
    )
}

/// Names the operation that failed, because the detail alone is often just a system message.
pub(super) fn describe_command_failure(failure: &CommandFailure) -> String {
    let (name, fallback) = match failure.code.as_deref() {
        Some("PROFILE_INVALID_LINKS") => {
            if failure.detail.is_empty() {
                return invalid_links();
            }
            return tr(
                "profiles.modals.nodes.invalidLine",
                "Line {{line}} is not a supported node link.",
            )
            .replace("{{line}}", &failure.detail);
        }
        Some("PROFILE_NAME_CONFLICT") => {
            return tr(
                "profiles.modals.nodes.conflict",
                "A node or group name is already in use. Give each node a unique name.",
            );
        }
        Some("PROFILE_NO_RULES") => {
            return tr(
                "profiles.modals.nodes.noRules",
                "This profile has no saved rules. Choose another source.",
            );
        }
        Some("PROFILE_NO_NODES") => {
            return tr(
                "profiles.modals.nodes.noNodes",
                "Add nodes or a proxy provider before copying rules.",
            );
        }
        Some("PROFILE_SAVE_FAILED") => {
            return format!(
                "{}: {}",
                tr(
                    "profiles.modals.profileForm.errors.saveFailed",
                    "Failed to save profile"
                ),
                failure.detail
            );
        }
        Some("PROFILE_CREATE_FAILED") => ("createFailed", "Failed to create profile"),
        Some("PROFILE_DELETE_FAILED") => ("deleteFailed", "Failed to delete profile"),
        Some("PROFILE_ENHANCE_FAILED") => ("enhanceFailed", "Failed to reactivate profiles"),
        Some("PROFILE_IMPORT_FAILED") => ("importFailed", "Failed to import profile"),
        Some("PROFILE_OPEN_FAILED") => ("openFailed", "Failed to open profile"),
        Some("PROFILE_READ_FAILED") => ("readFailed", "Failed to read profile"),
        Some("PROFILE_REORDER_FAILED") => ("reorderFailed", "Failed to reorder profiles"),
        Some("PROFILE_SWITCH_FAILED") => ("switchFailed", "Failed to switch profile"),
        Some("PROFILE_UPDATE_FAILED") => ("updateFailed", "Failed to update profile"),
        _ => return failure.detail.clone(),
    };
    let operation = tr(&format!("profiles.page.feedback.errors.{name}"), fallback);
    format!("{operation}: {}", failure.detail)
}

pub(super) fn describe_failure(error: &anyhow::Error) -> String {
    error
        .downcast_ref::<CommandFailure>()
        .map_or_else(|| format!("{error:#}"), describe_command_failure)
}

pub(super) fn invalid_number(field: &str) -> String {
    tr(
        "profiles.modals.profileForm.errors.invalidNumber",
        "{{field}}: enter a whole number",
    )
    .replace("{{field}}", field)
}

pub(super) fn default_user_agent() -> String {
    format!("clash-phoenix/v{}", env!("CARGO_PKG_VERSION"))
}

pub(super) fn validate_subscription_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    let Ok(url) = parse_subscription_url(trimmed) else {
        return false;
    };
    matches!(url.scheme(), "http" | "https") && url.host_str().is_some()
}

pub(super) fn extract_host(url: &str) -> String {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    parse_subscription_url(trimmed).ok().map_or_else(
        || tr("profiles.modals.profileForm.types.local", "Local"),
        |parsed| parsed[url::Position::BeforeHost..url::Position::AfterPort].to_owned(),
    )
}

pub(super) fn is_legacy_tls_error(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("legacy tls") || lower.contains("tls 1.0/1.1")
}

pub(super) fn is_yaml_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("yaml") || ext.eq_ignore_ascii_case("yml"))
}

pub(super) fn format_traffic(bytes: u64) -> String {
    const UNITS: [&str; 7] = ["B", "KB", "MB", "GB", "TB", "PB", "EB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024. && unit + 1 < UNITS.len() {
        value /= 1024.;
        unit += 1;
    }
    let precision = if value >= 99.95 {
        0
    } else if value >= 9.995 {
        1
    } else {
        2
    };
    format!("{value:.precision$}{}", UNITS[unit])
}

pub(super) fn usage_percent(extra: &PrfExtra) -> f32 {
    if extra.total == 0 {
        return 0.0;
    }
    let used = extra.upload.saturating_add(extra.download);
    if used == 0 {
        return 0.0;
    }
    let pct = (used as f64 * 100.0) / extra.total as f64;
    pct.clamp(1.0, 100.0) as f32
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ExpireState {
    None,
    Normal,
    Soon,
    Expired,
}

pub(super) fn expire_state_at(expire: u64, now: i64) -> ExpireState {
    if expire == 0 {
        return ExpireState::None;
    }
    let Ok(secs) = i64::try_from(expire) else {
        return ExpireState::None;
    };
    let remaining = secs.saturating_sub(now);
    if remaining <= 0 {
        ExpireState::Expired
    } else if remaining <= 7 * 86_400 {
        ExpireState::Soon
    } else {
        ExpireState::Normal
    }
}

pub(super) fn format_expire(expire: u64) -> String {
    if expire == 0 {
        return "-".to_owned();
    }
    let Ok(secs) = i64::try_from(expire) else {
        return "-".to_owned();
    };
    DateTime::from_timestamp(secs, 0).map_or_else(
        || "-".to_owned(),
        |utc| utc.with_timezone(&Local).format("%Y-%m-%d").to_string(),
    )
}

pub(super) fn format_datetime(ts: u64) -> String {
    if ts == 0 {
        return "-".to_owned();
    }
    let Ok(secs) = i64::try_from(ts) else {
        return "-".to_owned();
    };
    DateTime::from_timestamp(secs, 0).map_or_else(
        || "-".to_owned(),
        |utc| utc.with_timezone(&Local).format("%Y-%m-%d %H:%M").to_string(),
    )
}

pub(super) fn format_relative_time_at(updated: usize, now: i64) -> String {
    if updated == 0 {
        return String::new();
    }
    let Ok(secs) = i64::try_from(updated) else {
        return String::new();
    };
    let ago = |name: &str, fallback: &str, count: i64| {
        tr(&format!("profiles.components.profileItem.time.{name}"), fallback).replace("{{count}}", &count.to_string())
    };
    let diff = now.saturating_sub(secs);
    if diff < 60 {
        ago("now", "just now", 0)
    } else if diff < 3600 {
        ago("minutes", "{{count}}m ago", diff / 60)
    } else if diff < 86_400 {
        ago("hours", "{{count}}h ago", diff / 3600)
    } else if diff < 86_400 * 30 {
        ago("days", "{{count}}d ago", diff / 86_400)
    } else {
        format_expire(updated as u64)
    }
}

pub(super) fn format_interval_short(minutes: u64) -> String {
    if minutes == 0 {
        return String::new();
    }
    if minutes.is_multiple_of(1440) {
        format!("{}d", minutes / 1440)
    } else if minutes.is_multiple_of(60) {
        format!("{}h", minutes / 60)
    } else {
        format!("{minutes}m")
    }
}

pub(super) fn format_next_update_at(
    next_ts: Option<i64>,
    update_interval: Option<u64>,
    allow_auto_update: Option<bool>,
    now: i64,
) -> String {
    let enabled = allow_auto_update.unwrap_or(true) && update_interval.is_some_and(|mins| mins > 0);
    if !enabled {
        return tr(
            "profiles.components.profileItem.status.autoUpdateDisabled",
            "Auto update disabled",
        );
    }
    let Some(next) = next_ts else {
        return tr("profiles.components.profileItem.status.noSchedule", "No schedule");
    };
    if next < now {
        return tr(
            "profiles.components.profileItem.status.lastUpdateFailed",
            "Last Update failed",
        );
    }
    let prefix = tr("profiles.components.profileItem.status.nextUp", "Next Up");
    let diff_minutes = (next - now) / 60;
    if diff_minutes <= 0 {
        format!("{prefix} <1m")
    } else if diff_minutes < 60 {
        format!("{prefix} {diff_minutes}m")
    } else {
        let hours = diff_minutes / 60;
        let mins = diff_minutes % 60;
        format!("{prefix} {hours}h {mins}m")
    }
}

pub(super) fn validate_port(value: &str) -> bool {
    value.trim().parse::<u16>().is_ok_and(|port| port > 0)
}

pub(super) fn validate_ip_cidr(value: &str) -> bool {
    let Some((ip_part, prefix_part)) = value.trim().split_once('/') else {
        return false;
    };
    let Ok(addr) = IpAddr::from_str(ip_part) else {
        return false;
    };
    let Ok(prefix) = prefix_part.parse::<u8>() else {
        return false;
    };
    match addr {
        IpAddr::V4(_) => prefix <= 32,
        IpAddr::V6(_) => prefix <= 128,
    }
}

pub(super) fn validate_positive_integer(value: &str) -> bool {
    value.trim().parse::<u64>().is_ok_and(|n| n > 0)
}

pub(super) fn validate_network(value: &str) -> bool {
    matches!(value.trim(), "tcp" | "udp" | "TCP" | "UDP")
}

pub(super) fn format_yaml(raw: &str) -> anyhow::Result<String> {
    let value: serde_yaml_ng::Value = serde_yaml_ng::from_str(raw)?;
    // Re-serialization drops comments and expands aliases. Keep those documents intact.
    let formatted = if raw.contains(['#', '&', '*']) {
        raw.lines().map(str::trim_end).collect::<Vec<_>>().join("\n") + "\n"
    } else {
        serde_yaml_ng::to_string(&value)?
    };
    if serde_yaml_ng::from_str::<serde_yaml_ng::Value>(&formatted)? == value {
        Ok(formatted)
    } else {
        Ok(raw.to_owned())
    }
}

pub(super) fn indent_javascript(raw: &str) -> anyhow::Result<String> {
    use gpui_component::{highlighter::SyntaxHighlighter, input::Rope};

    let mut parser = SyntaxHighlighter::new("javascript");
    parser.update(None, &Rope::from_str(raw), None);
    let tree = parser
        .tree()
        .ok_or_else(|| anyhow::anyhow!("Could not parse JavaScript"))?;
    let root = tree.root_node();
    anyhow::ensure!(!root.has_error(), "Cannot format an invalid script");
    let mut output = String::with_capacity(raw.len());
    let mut offset = 0;
    for (row, line) in raw.split_inclusive('\n').enumerate() {
        let trimmed = line.trim_start_matches([' ', '\t']);
        let start = offset + line.len() - trimmed.len();
        offset += line.len();
        let mut node = root.descendant_for_byte_range(start, start);
        let mut depth = 0;
        let mut preserve = false;
        while let Some(current) = node {
            if current.start_position().row < row {
                match current.kind() {
                    "template_string" | "string" | "comment" => {
                        preserve = true;
                        break;
                    }
                    "statement_block" | "class_body" | "object" | "array" | "arguments" | "switch_body"
                        if current.end_byte() > start + 1 =>
                    {
                        depth += 1
                    }
                    _ => {}
                }
            }
            node = current.parent();
        }
        if preserve {
            output.push_str(line);
        } else {
            if !trimmed.trim().is_empty() {
                output.push_str(&"  ".repeat(depth));
            }
            output.push_str(trimmed);
        }
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use clash_verge_profile::PrfExtra;

    use super::{
        CommandFailure, ExpireState, describe_failure, expire_state_at, format_interval_short, format_relative_time_at,
        usage_percent,
    };

    #[test]
    fn usage_percent_handles_zero_and_bounds() {
        assert_eq!(usage_percent(&PrfExtra::default()), 0.0);
        assert_eq!(
            usage_percent(&PrfExtra {
                upload: 0,
                download: 0,
                total: 1000,
                expire: 0,
            }),
            0.0
        );
        assert_eq!(
            usage_percent(&PrfExtra {
                upload: 1,
                download: 0,
                total: 10_000,
                expire: 0,
            }),
            1.0
        );
        assert_eq!(
            usage_percent(&PrfExtra {
                upload: 600,
                download: 600,
                total: 1000,
                expire: 0,
            }),
            100.0
        );
    }

    #[test]
    fn failures_name_the_operation_even_after_crossing_anyhow() {
        let error = anyhow::Error::from(CommandFailure::coded("PROFILE_OPEN_FAILED", "access denied"));
        let text = describe_failure(&error);
        assert!(text.ends_with(": access denied"), "{text}");
        assert_eq!(describe_failure(&anyhow::anyhow!("plain")), "plain");
    }

    #[test]
    fn expire_state_and_interval_formatting() {
        let now = 1_700_000_000;
        assert_eq!(expire_state_at(0, now), ExpireState::None);
        assert_eq!(expire_state_at((now - 10) as u64, now), ExpireState::Expired);
        assert_eq!(expire_state_at((now + 3 * 86_400) as u64, now), ExpireState::Soon);
        assert_eq!(expire_state_at((now + 30 * 86_400) as u64, now), ExpireState::Normal);
        assert_eq!(format_interval_short(0), "");
        assert_eq!(format_interval_short(45), "45m");
        assert_eq!(format_interval_short(120), "2h");
        assert_eq!(format_interval_short(1440), "1d");
        assert_eq!(format_relative_time_at((now - 30) as usize, now), "just now");
        assert_eq!(format_relative_time_at((now - 180) as usize, now), "3m ago");
    }
}
