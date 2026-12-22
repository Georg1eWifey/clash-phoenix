use chrono::{DateTime, Local, NaiveDateTime, TimeZone as _, Utc};
use tristr::alias::String as TriString;

use crate::{cmd::CommandFailure, config::IVerge, feat::LocalBackupFile, ui::kit};
use reqwest_dav::list_cmd::ListFile;

pub(super) const PAGE_SIZE: usize = 8;
pub(super) const DEFAULT_INTERVAL_HOURS: u64 = 24;
pub(super) const MIN_INTERVAL_HOURS: u64 = 1;
pub(super) const MAX_INTERVAL_HOURS: u64 = 168;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BackupSource {
    Local,
    WebDav,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WebDavStatus {
    Unconfigured,
    Unknown,
    Ready,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ConfirmAction {
    Restore,
    Delete,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PendingConfirmation {
    pub(super) action: ConfirmAction,
    pub(super) source: BackupSource,
    pub(super) filename: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct AutoBackupSnapshot {
    pub(super) schedule_enabled: bool,
    pub(super) interval_hours: u64,
    pub(super) on_change: bool,
}

impl Default for AutoBackupSnapshot {
    fn default() -> Self {
        Self {
            schedule_enabled: false,
            interval_hours: DEFAULT_INTERVAL_HOURS,
            on_change: true,
        }
    }
}

impl AutoBackupSnapshot {
    pub(super) fn from_verge(verge: &IVerge) -> Self {
        let interval_hours = verge
            .auto_backup_interval_hours
            .unwrap_or(DEFAULT_INTERVAL_HOURS)
            .clamp(MIN_INTERVAL_HOURS, MAX_INTERVAL_HOURS);
        Self {
            schedule_enabled: verge.enable_auto_backup_schedule.unwrap_or(false),
            interval_hours,
            on_change: verge.auto_backup_on_change.unwrap_or(true),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct WebDavSnapshot {
    pub(super) url: String,
    pub(super) username: String,
    pub(super) password: String,
    pub(super) accept_invalid_certs: bool,
}

impl WebDavSnapshot {
    pub(super) fn from_verge(verge: &IVerge) -> Self {
        Self {
            url: opt_tristr(verge.webdav_url.as_ref()),
            username: opt_tristr(verge.webdav_username.as_ref()),
            password: opt_tristr(verge.webdav_password.as_ref()),
            accept_invalid_certs: verge.webdav_accept_invalid_certs.unwrap_or_default(),
        }
    }

    pub(super) fn is_configured(&self) -> bool {
        !self.url.trim().is_empty() && !self.username.trim().is_empty() && !self.password.is_empty()
    }

    pub(super) fn signature(&self) -> String {
        let url = self.url.trim();
        let username = self.username.trim();
        if url.is_empty() && username.is_empty() && self.password.is_empty() {
            return String::new();
        }
        format!("{url}\0{username}\0{}\0{}", self.password, self.accept_invalid_certs)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct VergeBackupSnapshot {
    pub(super) auto: AutoBackupSnapshot,
    pub(super) webdav: WebDavSnapshot,
}

impl VergeBackupSnapshot {
    pub(super) fn from_verge(verge: &IVerge) -> Self {
        Self {
            auto: AutoBackupSnapshot::from_verge(verge),
            webdav: WebDavSnapshot::from_verge(verge),
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct BackupRow {
    pub(super) filename: String,
    pub(super) platform: String,
    pub(super) backup_time: Option<DateTime<Utc>>,
    pub(super) display_time: String,
    pub(super) size_label: Option<String>,
    sort_value: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum WebDavValidation {
    Clear,
    Save {
        url: String,
        username: String,
        password: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WebDavFieldError {
    UrlRequired,
    InvalidUrl,
    UsernameRequired,
    PasswordRequired,
}

fn opt_tristr(value: Option<&TriString>) -> String {
    value.map_or_else(String::new, |s| s.as_str().to_owned())
}

pub(super) fn parse_local_rows(
    items: Vec<LocalBackupFile>,
    unknown_platform: &str,
    unknown_time: &str,
) -> Vec<BackupRow> {
    let mut rows: Vec<BackupRow> = items
        .into_iter()
        .filter_map(|item| {
            let filename = item.filename.as_str();
            let modified = DateTime::parse_from_rfc3339(item.last_modified.as_str())
                .ok()
                .map(|dt| dt.to_utc());
            build_row(
                filename,
                modified,
                Some(format_bytes(item.content_length)),
                unknown_platform,
                unknown_time,
            )
        })
        .collect();
    sort_rows(&mut rows);
    rows
}

pub(super) fn parse_webdav_rows(items: Vec<ListFile>, unknown_platform: &str, unknown_time: &str) -> Vec<BackupRow> {
    let mut rows: Vec<BackupRow> = items
        .into_iter()
        .filter_map(|item| {
            let filename = item.href.rsplit('/').next().unwrap_or_default();
            build_row(filename, Some(item.last_modified), None, unknown_platform, unknown_time)
        })
        .collect();
    sort_rows(&mut rows);
    rows
}

fn build_row(
    filename: &str,
    last_modified: Option<DateTime<Utc>>,
    size_label: Option<String>,
    unknown_platform: &str,
    unknown_time: &str,
) -> Option<BackupRow> {
    if !filename.to_ascii_lowercase().ends_with(".zip") {
        return None;
    }

    let platform = extract_platform(filename, unknown_platform);
    let parsed_from_name = find_timestamp_segment(filename)
        .and_then(|segment| NaiveDateTime::parse_from_str(segment, "%Y-%m-%d_%H-%M-%S").ok())
        .and_then(|naive| Local.from_local_datetime(&naive).earliest())
        .map(|local| local.to_utc());

    let backup_time = parsed_from_name.or(last_modified);
    let display_time = backup_time.map_or_else(
        || unknown_time.to_owned(),
        |dt| dt.with_timezone(&Local).format("%Y-%m-%d %H:%M").to_string(),
    );

    Some(BackupRow {
        filename: filename.to_owned(),
        platform,
        backup_time,
        display_time,
        size_label,
        sort_value: backup_time.map(|dt| dt.timestamp_millis()),
    })
}

fn sort_rows(rows: &mut [BackupRow]) {
    rows.sort_by(|a, b| match (a.sort_value, b.sort_value) {
        (Some(av), Some(bv)) if av != bv => bv.cmp(&av),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        _ => b.filename.cmp(&a.filename),
    });
}

fn extract_platform(filename: &str, unknown_platform: &str) -> String {
    match filename.split_once('-') {
        Some((prefix, _)) if !prefix.is_empty() => prefix.to_owned(),
        _ => unknown_platform.to_owned(),
    }
}

/// Find a `YYYY-MM-DD_HH-MM-SS` timestamp substring inside a backup filename.
fn find_timestamp_segment(filename: &str) -> Option<&str> {
    let bytes = filename.as_bytes();
    const LEN: usize = 19;
    if bytes.len() < LEN {
        return None;
    }

    for start in 0..=(bytes.len() - LEN) {
        let slice = &bytes[start..start + LEN];
        if is_timestamp_bytes(slice) {
            return filename.get(start..start + LEN);
        }
    }
    None
}

const fn is_timestamp_bytes(s: &[u8]) -> bool {
    s.len() == 19
        && s[0].is_ascii_digit()
        && s[1].is_ascii_digit()
        && s[2].is_ascii_digit()
        && s[3].is_ascii_digit()
        && s[4] == b'-'
        && s[5].is_ascii_digit()
        && s[6].is_ascii_digit()
        && s[7] == b'-'
        && s[8].is_ascii_digit()
        && s[9].is_ascii_digit()
        && s[10] == b'_'
        && s[11].is_ascii_digit()
        && s[12].is_ascii_digit()
        && s[13] == b'-'
        && s[14].is_ascii_digit()
        && s[15].is_ascii_digit()
        && s[16] == b'-'
        && s[17].is_ascii_digit()
        && s[18].is_ascii_digit()
}

pub(super) fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;

    let size = bytes as f64;
    if size >= GIB {
        format!("{:.2} GiB", size / GIB)
    } else if size >= MIB {
        format!("{:.1} MiB", size / MIB)
    } else if size >= KIB {
        format!("{:.0} KiB", size / KIB)
    } else {
        format!("{bytes} B")
    }
}

pub(super) fn format_relative_time(time: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let secs = (now - time).num_seconds();
    if secs < 0 {
        return time.with_timezone(&Local).format("%Y-%m-%d %H:%M").to_string();
    }
    if secs < 60 {
        return "just now".to_owned();
    }
    let mins = secs / 60;
    if mins < 60 {
        return if mins == 1 {
            "1 minute ago".to_owned()
        } else {
            format!("{mins} minutes ago")
        };
    }
    let hours = mins / 60;
    if hours < 24 {
        return if hours == 1 {
            "1 hour ago".to_owned()
        } else {
            format!("{hours} hours ago")
        };
    }
    let days = hours / 24;
    if days < 30 {
        return if days == 1 {
            "1 day ago".to_owned()
        } else {
            format!("{days} days ago")
        };
    }
    time.with_timezone(&Local).format("%Y-%m-%d %H:%M").to_string()
}

pub(super) fn validate_webdav_credentials(
    url: &str,
    username: &str,
    password: &str,
) -> Result<WebDavValidation, WebDavFieldError> {
    let trimmed_url = url.trim();
    let trimmed_username = username.trim();

    if trimmed_url.is_empty() && trimmed_username.is_empty() && password.is_empty() {
        return Ok(WebDavValidation::Clear);
    }
    if trimmed_url.is_empty() {
        return Err(WebDavFieldError::UrlRequired);
    }
    if !is_valid_http_url(trimmed_url) {
        return Err(WebDavFieldError::InvalidUrl);
    }
    if trimmed_username.is_empty() {
        return Err(WebDavFieldError::UsernameRequired);
    }
    if password.is_empty() {
        return Err(WebDavFieldError::PasswordRequired);
    }

    Ok(WebDavValidation::Save {
        url: trimmed_url.to_owned(),
        username: trimmed_username.to_owned(),
        password: password.to_owned(),
    })
}

fn is_valid_http_url(raw: &str) -> bool {
    let Ok(parsed) = url::Url::parse(raw) else {
        return false;
    };
    matches!(parsed.scheme(), "http" | "https")
        && parsed.has_host()
        && parsed.host_str().is_some_and(|host| !host.is_empty())
}

pub(super) fn parse_interval_hours(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parsed: f64 = trimmed.parse().ok()?;
    if !parsed.is_finite() {
        return None;
    }
    let rounded = parsed
        .round()
        .clamp(MIN_INTERVAL_HOURS as f64, MAX_INTERVAL_HOURS as f64);
    Some(rounded as u64)
}

pub(super) fn describe_webdav_failure(error: &anyhow::Error) -> String {
    let code = error
        .downcast_ref::<CommandFailure>()
        .and_then(|failure| failure.code.as_deref());
    if code == Some("WEBDAV_CERTIFICATE_UNTRUSTED") {
        return kit::tr(
            "settings.modals.backup.webdav.certificateRejected",
            "The server's certificate could not be verified. If this is your own server with a self-signed certificate, turn on \"Allow invalid certificates\" and save.",
        );
    }
    error.to_string()
}

pub(super) fn format_template(template: &str, replacements: &[(&str, &str)]) -> String {
    let mut output = template.to_owned();
    for (needle, value) in replacements {
        output = output.replace(needle, value);
    }
    output
}

pub(super) fn pagination_bounds(total: usize, page: usize) -> (usize, usize, usize, usize) {
    let page_count = total.div_ceil(PAGE_SIZE).max(1);
    let current_page = page.min(page_count - 1);
    let start = current_page * PAGE_SIZE;
    let end = (start + PAGE_SIZE).min(total);
    (current_page, page_count, start, end)
}
