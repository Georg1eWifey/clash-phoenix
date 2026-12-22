use std::time::Duration;

use crate::{
    config::IVerge,
    core::{
        manager::RunningMode,
        runstate::{PendingAction, RunState, ServiceHealth},
        updater::DownloadEvent,
    },
};

pub(super) const GITHUB_REPO_URL: &str = "https://github.com/Georg1eWifey/clash-phoenix";
pub(super) const GITHUB_RELEASES_URL: &str = "https://github.com/Georg1eWifey/clash-phoenix/releases";
pub(super) const GITHUB_ISSUES_URL: &str = "https://github.com/Georg1eWifey/clash-phoenix/issues";
pub(super) const DOCS_URL: &str = "https://github.com/Georg1eWifey/clash-phoenix#readme";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CoreVariant {
    Release,
    Alpha,
}

impl CoreVariant {
    pub(super) const ALL: [Self; 2] = [Self::Release, Self::Alpha];

    pub(super) const fn core_id(self) -> &'static str {
        match self {
            Self::Release => "verge-mihomo",
            Self::Alpha => "verge-mihomo-alpha",
        }
    }

    pub(super) const fn display_name(self) -> &'static str {
        match self {
            Self::Release => "Mihomo",
            Self::Alpha => "Mihomo Alpha",
        }
    }

    pub(super) const fn chip_key(self) -> &'static str {
        match self {
            Self::Release => "settings.modals.clashCore.variants.release",
            Self::Alpha => "settings.modals.clashCore.variants.alpha",
        }
    }

    pub(super) const fn chip_fallback(self) -> &'static str {
        match self {
            Self::Release => "Release Version",
            Self::Alpha => "Alpha Version",
        }
    }

    pub(super) const fn is_bundled(self) -> bool {
        matches!(self, Self::Release)
    }

    pub(super) fn from_core_id(id: &str) -> Self {
        if id.trim() == Self::Alpha.core_id() {
            Self::Alpha
        } else {
            Self::Release
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct CoreInstallStatus {
    pub(super) release: bool,
    pub(super) alpha: bool,
}

impl Default for CoreInstallStatus {
    fn default() -> Self {
        Self {
            release: true,
            alpha: false,
        }
    }
}

impl CoreInstallStatus {
    pub(super) const fn is_installed(self, variant: CoreVariant) -> bool {
        match variant {
            CoreVariant::Release => self.release,
            CoreVariant::Alpha => self.alpha,
        }
    }

    pub(super) const fn set_installed(&mut self, variant: CoreVariant, installed: bool) {
        match variant {
            CoreVariant::Release => self.release = installed,
            CoreVariant::Alpha => self.alpha = installed,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct CoreConfigSnapshot {
    pub(super) selected_core: CoreVariant,
    pub(super) auto_check_update: bool,
}

impl Default for CoreConfigSnapshot {
    fn default() -> Self {
        Self {
            selected_core: CoreVariant::Release,
            auto_check_update: true,
        }
    }
}

impl CoreConfigSnapshot {
    pub(super) fn from_verge(verge: &IVerge) -> Self {
        let core = verge.get_valid_clash_core();
        Self {
            selected_core: CoreVariant::from_core_id(core.as_str()),
            auto_check_update: verge.auto_check_update.unwrap_or(true),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct DownloadProgress {
    pub(super) downloaded: u64,
    pub(super) total: u64,
    pub(super) finished: bool,
    pub(super) installing: bool,
}

impl DownloadProgress {
    pub(super) const fn apply(&mut self, event: &DownloadEvent) {
        match event {
            DownloadEvent::Started { content_length } => {
                self.downloaded = 0;
                self.total = match *content_length {
                    Some(length) => length,
                    None => 0,
                };
                self.finished = false;
                self.installing = false;
            }
            DownloadEvent::Progress { chunk_length } => {
                self.downloaded = self.downloaded.saturating_add(*chunk_length as u64);
            }
            DownloadEvent::Finished => {
                self.finished = true;
                if self.total == 0 {
                    self.total = self.downloaded;
                }
            }
            DownloadEvent::Installing => {
                self.installing = true;
            }
        }
    }

    pub(super) const fn is_determinate(self) -> bool {
        self.total > 0 && !self.installing
    }

    pub(super) fn percent(self) -> f32 {
        if self.total == 0 {
            return 0.0;
        }
        let ratio = (self.downloaded as f64 / self.total as f64) * 100.0;
        (ratio as f32).clamp(0.0, 100.0)
    }

    pub(super) fn summary_label(self) -> String {
        if self.installing {
            return "Installing update...".to_owned();
        }
        if self.total > 0 {
            format!(
                "{} / {} ({:.0}%)",
                format_bytes(self.downloaded),
                format_bytes(self.total),
                self.percent()
            )
        } else if self.downloaded > 0 {
            format!("{} downloaded", format_bytes(self.downloaded))
        } else {
            "Connecting...".to_owned()
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) enum AppUpdateStatus {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available {
        version: String,
    },
    Downloading {
        version: String,
        progress: DownloadProgress,
    },
    Error(String),
}

impl AppUpdateStatus {
    pub(super) const fn is_busy(&self) -> bool {
        matches!(self, Self::Checking | Self::Downloading { .. })
    }

    pub(super) const fn is_installing(&self) -> bool {
        matches!(self, Self::Downloading { progress, .. } if progress.installing)
    }

    pub(super) const fn is_downloading(&self) -> bool {
        matches!(self, Self::Downloading { .. })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ServiceOperation {
    Install,
    Reinstall,
    Repair,
    Uninstall,
    ContinueWithSidecar,
    RestartCore,
}

impl ServiceOperation {
    pub(super) const fn is_destructive(self) -> bool {
        matches!(self, Self::Uninstall)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PendingConfirmation {
    Service(ServiceOperation),
    DownloadCore(CoreVariant),
    RestartApp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DirectoryKind {
    AppConf,
    Core,
    Logs,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct RuntimeDiagnosticsSnapshot {
    pub(super) diagnostic_text: String,
    pub(super) app_dir: String,
    pub(super) uptime_label: String,
    pub(super) is_admin: bool,
    pub(super) fields: Vec<(String, String)>,
}

/// Mirrors `RunStateStore::allow_sidecar_for_session` so UI affordances match backend policy.
pub(super) const fn can_continue_with_sidecar(state: &RunState) -> bool {
    if state.op_in_flight {
        return false;
    }
    match state.pending {
        Some(PendingAction::Install) => {
            matches!(state.mode, RunningMode::NotRunning | RunningMode::Sidecar)
        }
        Some(_) => false,
        None => {
            !state.sidecar_allowed
                && !matches!(state.mode, RunningMode::Service)
                && matches!(
                    state.health,
                    ServiceHealth::NotInstalled | ServiceHealth::VersionMismatch | ServiceHealth::Unavailable(_)
                )
        }
    }
}

pub(super) const fn can_uninstall_service(state: &RunState) -> bool {
    !state.op_in_flight
        && matches!(
            state.health,
            ServiceHealth::Ready | ServiceHealth::VersionMismatch | ServiceHealth::Unavailable(_)
        )
}

pub(super) const fn primary_service_action(state: &RunState) -> Option<ServiceOperation> {
    if state.op_in_flight {
        return None;
    }
    if let Some(pending) = state.pending {
        return Some(match pending {
            PendingAction::Install => ServiceOperation::Install,
            PendingAction::Reinstall => ServiceOperation::Reinstall,
            PendingAction::ForceReinstall => ServiceOperation::Repair,
            PendingAction::Uninstall => ServiceOperation::Uninstall,
        });
    }
    match &state.health {
        ServiceHealth::NotInstalled => Some(ServiceOperation::Install),
        ServiceHealth::VersionMismatch => Some(ServiceOperation::Reinstall),
        ServiceHealth::Unavailable(_) => Some(ServiceOperation::Repair),
        ServiceHealth::Ready if !matches!(state.mode, RunningMode::Service) => Some(ServiceOperation::RestartCore),
        ServiceHealth::Ready | ServiceHealth::Unknown => None,
    }
}

pub(super) fn parse_diagnostic_lines(raw: &str) -> Vec<(String, String)> {
    raw.lines()
        .filter_map(|line| {
            let (key, value) = line.split_once(':')?;
            let key = key.trim();
            let value = value.trim();
            if key.is_empty() || value.is_empty() {
                return None;
            }
            Some((key.to_owned(), value.to_owned()))
        })
        .collect()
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

pub(super) fn format_uptime(duration: Duration) -> String {
    let total_secs = duration.as_secs();
    let days = total_secs / 86_400;
    let hours = (total_secs % 86_400) / 3_600;
    let mins = (total_secs % 3_600) / 60;
    let secs = total_secs % 60;

    if days > 0 {
        format!("{days}d {hours}h {mins}m")
    } else if hours > 0 {
        format!("{hours}h {mins}m")
    } else if mins > 0 {
        format!("{mins}m {secs}s")
    } else {
        format!("{secs}s")
    }
}

pub(super) fn format_template(template: &str, replacements: &[(&str, &str)]) -> String {
    let mut output = template.to_owned();
    for (needle, value) in replacements {
        output = output.replace(needle, value);
    }
    output
}

pub(super) fn release_tag_url(version: &str) -> String {
    let clean = version.trim().trim_start_matches('v');
    format!("{GITHUB_RELEASES_URL}/tag/v{clean}")
}

#[cfg(test)]
mod tests {
    use super::{
        CoreVariant, DownloadProgress, ServiceOperation, can_continue_with_sidecar, can_uninstall_service,
        format_bytes, format_template, format_uptime, parse_diagnostic_lines, primary_service_action, release_tag_url,
    };
    use crate::core::{
        manager::RunningMode,
        runstate::{PendingAction, RunState, ServiceHealth},
        updater::DownloadEvent,
    };
    use std::time::Duration;

    fn run_state(health: ServiceHealth, mode: RunningMode) -> RunState {
        RunState {
            health,
            pending: None,
            sidecar_allowed: false,
            mode,
            is_admin: false,
            op_in_flight: false,
        }
    }

    #[test]
    fn download_progress_tracks_events_and_transitions() {
        let mut progress = DownloadProgress::default();
        assert!(!progress.is_determinate());

        progress.apply(&DownloadEvent::Started {
            content_length: Some(1_000),
        });
        assert!(progress.is_determinate());
        assert_eq!(progress.downloaded, 0);
        assert_eq!(progress.total, 1_000);

        progress.apply(&DownloadEvent::Progress { chunk_length: 250 });
        progress.apply(&DownloadEvent::Progress { chunk_length: 250 });
        assert_eq!(progress.downloaded, 500);
        assert!((progress.percent() - 50.0).abs() < 0.01);

        progress.apply(&DownloadEvent::Finished);
        assert!(progress.finished);

        progress.apply(&DownloadEvent::Installing);
        assert!(progress.installing);
        assert!(!progress.is_determinate());
    }

    #[test]
    fn service_affordances_follow_run_state_contract() {
        let absent = run_state(ServiceHealth::NotInstalled, RunningMode::NotRunning);
        assert!(can_continue_with_sidecar(&absent));
        assert!(!can_uninstall_service(&absent));
        assert_eq!(primary_service_action(&absent), Some(ServiceOperation::Install));

        let ready_sidecar = run_state(ServiceHealth::Ready, RunningMode::Sidecar);
        assert!(!can_continue_with_sidecar(&ready_sidecar));
        assert!(can_uninstall_service(&ready_sidecar));
        assert_eq!(
            primary_service_action(&ready_sidecar),
            Some(ServiceOperation::RestartCore)
        );

        let ready_service = run_state(ServiceHealth::Ready, RunningMode::Service);
        assert!(!can_continue_with_sidecar(&ready_service));
        assert!(can_uninstall_service(&ready_service));
        assert_eq!(primary_service_action(&ready_service), None);

        let mut mismatch = run_state(ServiceHealth::VersionMismatch, RunningMode::NotRunning);
        assert!(can_continue_with_sidecar(&mismatch));
        assert!(can_uninstall_service(&mismatch));
        assert_eq!(primary_service_action(&mismatch), Some(ServiceOperation::Reinstall));

        mismatch.sidecar_allowed = true;
        assert!(!can_continue_with_sidecar(&mismatch));

        let mut pending_install = run_state(ServiceHealth::NotInstalled, RunningMode::Sidecar);
        pending_install.pending = Some(PendingAction::Install);
        assert!(can_continue_with_sidecar(&pending_install));
        assert_eq!(
            primary_service_action(&pending_install),
            Some(ServiceOperation::Install)
        );

        let mut in_flight = run_state(ServiceHealth::Unavailable("boom".into()), RunningMode::NotRunning);
        in_flight.op_in_flight = true;
        assert!(!can_continue_with_sidecar(&in_flight));
        assert!(!can_uninstall_service(&in_flight));
        assert_eq!(primary_service_action(&in_flight), None);
    }

    #[test]
    fn formatting_and_parsing_helpers_handle_expected_inputs() {
        assert_eq!(CoreVariant::from_core_id("verge-mihomo-alpha"), CoreVariant::Alpha);
        assert_eq!(CoreVariant::from_core_id("verge-mihomo"), CoreVariant::Release);
        assert_eq!(CoreVariant::from_core_id("unknown"), CoreVariant::Release);

        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2 KiB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MiB");

        assert_eq!(format_uptime(Duration::from_secs(42)), "42s");
        assert_eq!(format_uptime(Duration::from_secs(125)), "2m 5s");
        assert_eq!(format_uptime(Duration::from_secs(7_260)), "2h 1m");
        assert_eq!(format_uptime(Duration::from_secs(90_060)), "1d 1h 1m");

        assert_eq!(
            format_template("New Version v{{version}}", &[("{{version}}", "2.7.0")]),
            "New Version v2.7.0"
        );
        assert_eq!(
            release_tag_url("v2.7.0"),
            "https://github.com/Georg1eWifey/clash-phoenix/releases/tag/v2.7.0"
        );

        let parsed = parse_diagnostic_lines("System Name: Windows\nSystem Arch: x86_64\nmalformed\nEmpty:   \n");
        assert_eq!(
            parsed,
            vec![
                ("System Name".to_owned(), "Windows".to_owned()),
                ("System Arch".to_owned(), "x86_64".to_owned()),
            ]
        );
    }
}
