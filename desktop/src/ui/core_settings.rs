mod model;
mod stream;

use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _, button::ButtonVariants as _, progress::Progress,
    scroll::ScrollableElement as _, switch::Switch,
};

use crate::{
    cmd::{self, ServiceInstallOutcome},
    config::{Config, IVerge},
    core::{
        SilentUpdater,
        handle::Handle,
        manager::RunningMode,
        runstate::{RUN_STATE, RunState, ServiceHealth},
        updater::InstallUpdateOutcome,
    },
    desktop,
    ui::kit::{self, tr},
};

use self::model::{
    AppUpdateStatus, CoreConfigSnapshot, CoreInstallStatus, CoreVariant, DOCS_URL, DirectoryKind, DownloadProgress,
    GITHUB_ISSUES_URL, GITHUB_REPO_URL, PendingConfirmation, RuntimeDiagnosticsSnapshot, ServiceOperation,
    can_continue_with_sidecar, can_uninstall_service, format_template, format_uptime, parse_diagnostic_lines,
    primary_service_action, release_tag_url,
};

const VERSION: &str = env!("CARGO_PKG_VERSION");

struct Loaded {
    state: RunState,
    config: CoreConfigSnapshot,
    installed: CoreInstallStatus,
    diagnostics: RuntimeDiagnosticsSnapshot,
}

struct CoreDownload {
    variant: CoreVariant,
    progress: DownloadProgress,
    cancelling: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Section {
    Core,
    Service,
    EnableTun,
    Uninstall,
    Update,
    Graphics,
}

impl Section {
    pub(super) fn title(self) -> String {
        match self {
            Self::Graphics => tr(
                "settings.components.verge.advanced.fields.graphics",
                "Graphics & display",
            ),
            Self::Core => tr("settings.sections.clash.form.fields.clashCore", "Clash Core"),
            Self::Service => tr(
                "home.components.systemInfo.fields.runningMode",
                "Service & running mode",
            ),
            Self::EnableTun => tr(
                "layout.components.sysproxyPrivilege.tunTitle",
                "TUN requires the service",
            ),
            Self::Uninstall => service_label(ServiceOperation::Uninstall),
            Self::Update => tr(
                "settings.components.verge.advanced.fields.checkUpdates",
                "Check for Updates",
            ),
        }
    }

    pub(super) const fn dimensions(self) -> (f32, f32) {
        match self {
            Self::Core => (630., 610.),
            Self::Service | Self::EnableTun | Self::Uninstall => (550., 310.),
            Self::Update => (540., 285.),
            Self::Graphics => (540., 320.),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Action {
    Conf,
    CoreDir,
    Logs,
    Update,
    Uwp,
    Exit,
    Diagnostics,
    Version,
}

pub(super) struct UpdateAvailable;
impl gpui::EventEmitter<UpdateAvailable> for CoreSettings {}

pub(crate) struct CoreSettings {
    section: Section,
    state: Option<RunState>,
    config: CoreConfigSnapshot,
    installed: CoreInstallStatus,
    diagnostics: RuntimeDiagnosticsSnapshot,
    load_error: Option<String>,
    load_gen: u64,
    core_version: Option<Result<String, String>>,
    version_gen: u64,

    service_busy: Option<ServiceOperation>,
    service_result: Option<Result<String, String>>,

    changing_core: Option<CoreVariant>,
    core_restarting: bool,
    core_upgrading: bool,
    core_result: Option<Result<String, String>>,
    download: Option<CoreDownload>,
    download_gen: u64,

    app_update: AppUpdateStatus,
    update_gen: u64,
    update_cancelling: bool,
    auto_update_saving: bool,

    pending: Option<PendingConfirmation>,
    confirming: bool,
    misc_busy: bool,
    show_diagnostics: bool,
}

impl CoreSettings {
    pub(crate) fn new(_cx: &mut Context<Self>) -> Self {
        Self {
            section: Section::Core,
            state: None,
            config: CoreConfigSnapshot::default(),
            installed: CoreInstallStatus::default(),
            diagnostics: RuntimeDiagnosticsSnapshot::default(),
            load_error: None,
            load_gen: 0,
            core_version: None,
            version_gen: 0,
            service_busy: None,
            service_result: None,
            changing_core: None,
            core_restarting: false,
            core_upgrading: false,
            core_result: None,
            download: None,
            download_gen: 0,
            app_update: AppUpdateStatus::Idle,
            update_gen: 0,
            update_cancelling: false,
            auto_update_saving: false,
            pending: None,
            confirming: false,
            misc_busy: false,
            show_diagnostics: false,
        }
    }

    pub(super) fn select(&mut self, section: Section, cx: &mut Context<Self>) {
        self.section = section;
        self.pending = if section == Section::Uninstall && !self.busy() {
            Some(PendingConfirmation::Service(ServiceOperation::Uninstall))
        } else {
            None
        };
        cx.notify();
    }

    pub(super) fn version(&self) -> String {
        match &self.core_version {
            Some(Ok(version)) => version.clone(),
            _ if self
                .state
                .as_ref()
                .is_some_and(|state| state.mode == RunningMode::NotRunning) =>
            {
                tr("home.components.systemInfo.badges.notRunning", "Core Not Running")
            }
            _ => String::new(),
        }
    }

    pub(super) fn app_version() -> String {
        format!("v{VERSION}")
    }

    pub(super) const fn action_busy(&self, action: Action) -> bool {
        match action {
            Action::Uwp => self.misc_busy,
            Action::Update => matches!(self.app_update, AppUpdateStatus::Checking),
            Action::Exit => self.confirming,
            _ => false,
        }
    }

    pub(super) fn act(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            Action::Conf => self.open_dir(DirectoryKind::AppConf, cx),
            Action::CoreDir => self.open_dir(DirectoryKind::Core, cx),
            Action::Logs => self.open_dir(DirectoryKind::Logs, cx),
            Action::Uwp => self.open_uwp(cx),
            Action::Update
                if matches!(
                    self.app_update,
                    AppUpdateStatus::Available { .. } | AppUpdateStatus::Downloading { .. }
                ) =>
            {
                cx.emit(UpdateAvailable)
            }
            Action::Update => self.check_update(cx),
            Action::Exit => {
                let owner = cx.weak_entity();
                window.open_alert_dialog(cx, move |dialog, _, _| {
                    let owner = owner.clone();
                    dialog
                        .centered()
                        .entrance(gpui_component::dialog::DialogEntrance::Fade)
                        .show_cancel(true)
                        .title(tr("settings.components.verge.advanced.fields.exit", "Exit"))
                        .description("Clash Phoenix and its core will stop.")
                        .ok_text(tr("shared.actions.confirm", "Confirm"))
                        .cancel_text(tr("shared.actions.cancel", "Cancel"))
                        .on_ok(move |_, _, cx| {
                            let _ = owner.update(cx, |view, cx| view.app_lifecycle(false, cx));
                            true
                        })
                });
            }
            Action::Diagnostics => {
                let success = tr("shared.feedback.notifications.common.copySuccess", "Copied");
                let graphics = graphics_info(window);
                kit::run(
                    cx,
                    async move {
                        let text = tokio::task::spawn_blocking(clash_verge_sysinfo::diagnostic_info).await?;
                        desktop::copy_text(format!("{text}\n{graphics}")).await
                    },
                    move |_, result, _| match result {
                        Ok(()) => kit::notice(success),
                        Err(err) => kit::error(err),
                    },
                );
            }
            Action::Version => self.copy(
                Self::app_version(),
                tr(
                    "settings.components.verge.advanced.notifications.versionCopied",
                    "Version copied to clipboard",
                ),
                cx,
            ),
        }
    }

    pub(super) fn links(&self, cx: &Context<Self>) -> Div {
        kit::row().gap_0().children(
            [
                ("manual", "HelpOutlineRounded", "Manual", DOCS_URL),
                ("github", "GitHub", "Github Repo", GITHUB_REPO_URL),
            ]
            .into_iter()
            .map(|(id, icon, label, url)| {
                kit::icon_button(id, icon, tr(&format!("settings.page.actions.{id}"), label), cx)
                    .h(px(40.))
                    .w(px(40.))
                    .on_click(cx.listener(move |view, _, _, cx| view.open_url(url.to_owned(), cx)))
            }),
        )
    }

    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        self.load_gen = self.load_gen.wrapping_add(1);
        let generation = self.load_gen;
        kit::run(cx, load(), move |view, result, cx| {
            if generation != view.load_gen {
                return;
            }
            match result {
                Ok(loaded) => {
                    view.state = Some(loaded.state);
                    // Keep the optimistic preference while its patch is still in flight.
                    let auto = view.config.auto_check_update;
                    view.config = loaded.config;
                    if view.auto_update_saving {
                        view.config.auto_check_update = auto;
                    }
                    view.installed = loaded.installed;
                    view.diagnostics = loaded.diagnostics;
                    view.load_error = None;
                }
                Err(err) => view.load_error = Some(format!("{err:#}")),
            }
            view.refresh_core_version(cx);
        });
        cx.notify();
    }

    fn refresh_core_version(&mut self, cx: &Context<Self>) {
        self.version_gen = self.version_gen.wrapping_add(1);
        let generation = self.version_gen;
        let running = self
            .state
            .as_ref()
            .is_some_and(|state| state.mode != RunningMode::NotRunning);
        if !running {
            self.core_version = None;
            return;
        }
        kit::run(
            cx,
            async {
                let version = tokio::time::timeout(std::time::Duration::from_secs(5), Handle::mihomo().get_version())
                    .await
                    .map_err(|_| anyhow::anyhow!("core version request timed out"))?
                    .map_err(|err| anyhow::anyhow!("{err}"))?;
                Ok(version.version)
            },
            move |view, result, _| {
                if generation != view.version_gen {
                    return;
                }
                view.core_version = Some(result.map_err(|err| format!("{err:#}")));
            },
        );
    }

    const fn busy(&self) -> bool {
        self.service_busy.is_some()
            || self.changing_core.is_some()
            || self.core_restarting
            || self.core_upgrading
            || self.download.is_some()
            || self.app_update.is_installing()
    }

    // ---- confirmations ----

    fn request(&mut self, confirmation: PendingConfirmation, cx: &mut Context<Self>) {
        if self.confirming {
            return;
        }
        self.pending = Some(confirmation);
        cx.notify();
    }

    fn cancel_confirmation(&mut self, cx: &mut Context<Self>) {
        if self.confirming {
            return;
        }
        self.pending = None;
        cx.notify();
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = self.pending.take() else {
            return;
        };
        match pending {
            PendingConfirmation::Service(op) => self.run_service(op, cx),
            PendingConfirmation::DownloadCore(variant) => self.download_core(variant, cx),
            PendingConfirmation::RestartApp => self.app_lifecycle(true, cx),
        }
        cx.notify();
    }

    // ---- service ----

    fn service_requested(&mut self, op: ServiceOperation, cx: &mut Context<Self>) {
        if matches!(op, ServiceOperation::RestartCore) || self.section == Section::EnableTun && !op.is_destructive() {
            self.run_service(op, cx);
        } else {
            self.request(PendingConfirmation::Service(op), cx);
        }
    }

    fn run_service(&mut self, op: ServiceOperation, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        self.service_busy = Some(op);
        self.service_result = None;
        let enable_tun = self.section == Section::EnableTun
            && !matches!(op, ServiceOperation::ContinueWithSidecar | ServiceOperation::Uninstall);
        kit::run(
            cx,
            async move {
                let message = match op {
                    ServiceOperation::Install | ServiceOperation::Reinstall | ServiceOperation::Repair => {
                        let outcome = match op {
                            ServiceOperation::Install => cmd::install_service().await,
                            ServiceOperation::Reinstall => cmd::reinstall_service().await,
                            _ => cmd::repair_service().await,
                        }
                        .map_err(failure)?;
                        if let ServiceInstallOutcome::Sidecar { reason } = outcome {
                            return Ok(format_template(
                                &tr(
                                    "settings.feedback.notifications.clashService.permissionFallback",
                                    "{{reason}} Switched to normal mode (Sidecar).",
                                ),
                                &[("{{reason}}", &reason)],
                            ));
                        }
                        cmd::restart_core().await.map_err(failure)?;
                        if op == ServiceOperation::Install {
                            tr(
                                "settings.feedback.notifications.clashService.installSuccess",
                                "Service Installed Successfully",
                            )
                        } else {
                            tr(
                                "layout.components.serviceMigration.success",
                                "The Clash Phoenix service was updated successfully",
                            )
                        }
                    }
                    ServiceOperation::Uninstall => {
                        cmd::uninstall_service().await.map_err(failure)?;
                        tr(
                            "settings.feedback.notifications.clashService.uninstallSuccess",
                            "Service Uninstalled Successfully",
                        )
                    }
                    ServiceOperation::ContinueWithSidecar => {
                        cmd::continue_with_sidecar().await.map_err(failure)?;
                        tr("home.components.systemInfo.badges.sidecarMode", "User Mode")
                    }
                    ServiceOperation::RestartCore => {
                        cmd::restart_core().await.map_err(failure)?;
                        tr(
                            "settings.feedback.notifications.clash.restartSuccess",
                            "Clash Core Restarted",
                        )
                    }
                };
                if enable_tun {
                    anyhow::ensure!(
                        RUN_STATE.state().tun_capable(),
                        "{}",
                        tr(
                            "settings.sections.proxyControl.messages.installedCoreNotOnService",
                            "The core is not running through the service."
                        )
                    );
                    cmd::patch_verge_config(IVerge {
                        enable_tun_mode: Some(true),
                        ..Default::default()
                    })
                    .await
                    .map_err(failure)?;
                }
                Ok(message)
            },
            move |view, result, cx| {
                view.service_busy = None;
                if view.section == Section::EnableTun {
                    view.section = Section::Service;
                }
                view.service_result = Some(match result {
                    Ok(message) => {
                        kit::notice(message.clone());
                        Ok(message)
                    }
                    Err(err) => {
                        let text = format!("{}: {err:#}", service_failure_title(op));
                        kit::error(&text);
                        Err(text)
                    }
                });
                view.refresh(cx);
            },
        );
        cx.notify();
    }

    // ---- core ----

    fn select_core(&mut self, variant: CoreVariant, cx: &mut Context<Self>) {
        if variant == self.config.selected_core || self.busy() {
            return;
        }
        self.changing_core = Some(variant);
        self.core_result = None;
        kit::run(
            cx,
            async move { cmd::is_clash_core_installed(variant.core_id().to_owned()).map_err(failure) },
            move |view, result, cx| match result {
                Ok(true) => view.switch_core(variant, cx),
                Ok(false) => {
                    view.changing_core = None;
                    view.installed.set_installed(variant, false);
                    view.request(PendingConfirmation::DownloadCore(variant), cx);
                }
                Err(err) => {
                    view.changing_core = None;
                    view.core_failed(format!("{err:#}"));
                }
            },
        );
        cx.notify();
    }

    fn switch_core(&mut self, variant: CoreVariant, cx: &mut Context<Self>) {
        self.changing_core = Some(variant);
        self.core_result = None;
        kit::run(
            cx,
            async move {
                // Stale connections must not survive a core swap.
                let _ = Handle::mihomo().close_all_connections().await;
                match cmd::change_clash_core(variant.core_id().to_owned())
                    .await
                    .map_err(failure)?
                {
                    None => Ok(()),
                    Some(failure) => Err(anyhow::anyhow!(failure.detail)),
                }
            },
            move |view, result, cx| {
                view.changing_core = None;
                match result {
                    Ok(()) => {
                        view.config.selected_core = variant;
                        view.core_result = Some(Ok(tr(
                            "settings.feedback.notifications.clash.changeSuccess",
                            "Core changed successfully",
                        )));
                    }
                    Err(err) => view.core_failed(format!(
                        "{}: {err:#}",
                        tr(
                            "settings.feedback.notifications.clash.changeFailed",
                            "Failed to change core"
                        )
                    )),
                }
                view.refresh(cx);
            },
        );
        cx.notify();
    }

    fn download_core(&mut self, variant: CoreVariant, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        self.download_gen = self.download_gen.wrapping_add(1);
        let generation = self.download_gen;
        self.download = Some(CoreDownload {
            variant,
            progress: DownloadProgress::default(),
            cancelling: false,
        });
        self.core_result = None;
        stream::run_download_stream(
            cx,
            move |events| async move {
                cmd::download_clash_core(variant.core_id().to_owned(), events)
                    .await
                    .map_err(failure)
            },
            move |view, event, _| {
                if generation != view.download_gen {
                    return;
                }
                if let Some(download) = view.download.as_mut() {
                    download.progress.apply(&event);
                }
            },
            move |view, result, cx| {
                if generation != view.download_gen {
                    return;
                }
                view.download = None;
                match result {
                    Ok(true) => {
                        view.installed.set_installed(variant, true);
                        view.switch_core(variant, cx);
                    }
                    Ok(false) => view.core_result = Some(Ok(tr("shared.actions.cancel", "Cancelled"))),
                    Err(err) => view.core_failed(format!("{err:#}")),
                }
            },
        );
        cx.notify();
    }

    fn cancel_core_download(&mut self, cx: &mut Context<Self>) {
        if let Some(download) = self.download.as_mut().filter(|d| !d.cancelling) {
            download.cancelling = true;
            cmd::cancel_clash_core_download();
            cx.notify();
        }
    }

    fn restart_core(&mut self, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        self.core_restarting = true;
        self.core_result = None;
        kit::run(
            cx,
            async { cmd::restart_core().await.map_err(failure) },
            |view, result, cx| {
                view.core_restarting = false;
                match result {
                    Ok(()) => {
                        view.core_result = Some(Ok(tr(
                            "settings.feedback.notifications.clash.restartSuccess",
                            "Clash Core Restarted",
                        )))
                    }
                    Err(err) => view.core_failed(format!(
                        "{}: {err:#}",
                        tr(
                            "settings.feedback.errors.clash.restartFailed",
                            "Failed to restart the core"
                        )
                    )),
                }
                view.refresh(cx);
            },
        );
        cx.notify();
    }

    fn upgrade_core(&mut self, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        self.core_upgrading = true;
        self.core_result = None;
        kit::run(
            cx,
            async { cmd::upgrade_clash_core(false).await.map_err(failure) },
            |view, result, cx| {
                view.core_upgrading = false;
                match result {
                    Ok(report) => {
                        view.core_result = Some(Ok(if report.upgraded {
                            tr(
                                "settings.feedback.notifications.clash.versionUpdated",
                                "Core Version Updated",
                            )
                        } else {
                            tr(
                                "settings.feedback.notifications.clash.alreadyLatestVersion",
                                "Already Using Latest Core Version",
                            )
                        }))
                    }
                    Err(err) => view.core_failed(format!("{err:#}")),
                }
                view.refresh(cx);
            },
        );
        cx.notify();
    }

    fn core_failed(&mut self, text: String) {
        kit::error(&text);
        self.core_result = Some(Err(text));
    }

    // ---- app updates ----

    fn check_update(&mut self, cx: &mut Context<Self>) {
        if !SilentUpdater::available() {
            cx.open_url(model::GITHUB_RELEASES_URL);
            return;
        }
        if self.app_update.is_busy() {
            return;
        }
        self.update_gen = self.update_gen.wrapping_add(1);
        let generation = self.update_gen;
        self.app_update = AppUpdateStatus::Checking;
        kit::run(
            cx,
            async { SilentUpdater::global().check_update().await },
            move |view, result, cx| {
                if generation != view.update_gen {
                    return;
                }
                view.app_update = match result {
                    Ok(Some(version)) => {
                        cx.emit(UpdateAvailable);
                        AppUpdateStatus::Available { version }
                    }
                    Ok(None) => {
                        kit::notice(tr(
                            "settings.components.verge.advanced.notifications.latestVersion",
                            "Currently on the Latest Version",
                        ));
                        AppUpdateStatus::UpToDate
                    }
                    Err(err) => {
                        let message = format!("{err:#}");
                        kit::error(&message);
                        AppUpdateStatus::Error(message)
                    }
                };
            },
        );
        cx.notify();
    }

    /// Shows a version the background check already found and downloaded.
    pub(super) fn offer_update(&mut self, version: String, cx: &mut Context<Self>) {
        if self.app_update.is_downloading() {
            return;
        }
        self.update_gen = self.update_gen.wrapping_add(1);
        self.app_update = AppUpdateStatus::Available { version };
        cx.notify();
    }

    fn install_update(&mut self, cx: &mut Context<Self>) {
        let AppUpdateStatus::Available { version } = self.app_update.clone() else {
            return;
        };
        if self.busy() {
            return;
        }
        self.update_gen = self.update_gen.wrapping_add(1);
        let generation = self.update_gen;
        self.update_cancelling = false;
        self.app_update = AppUpdateStatus::Downloading {
            version: version.clone(),
            progress: DownloadProgress::default(),
        };
        let requested = version.clone();
        stream::run_download_stream(
            cx,
            move |events| async move { cmd::install_update(requested, events).await.map_err(failure) },
            move |view, event, _| {
                if generation != view.update_gen {
                    return;
                }
                if let AppUpdateStatus::Downloading { progress, .. } = &mut view.app_update {
                    progress.apply(&event);
                }
            },
            move |view, result, cx| {
                if generation != view.update_gen {
                    return;
                }
                view.update_cancelling = false;
                match result {
                    Ok(InstallUpdateOutcome::Installed) => {
                        view.app_update = AppUpdateStatus::Available { version };
                        #[cfg(not(windows))]
                        view.app_lifecycle(true, cx);
                    }
                    Ok(InstallUpdateOutcome::Cancelled) => view.app_update = AppUpdateStatus::Available { version },
                    // The offer changed under us; it must be confirmed again before installing.
                    Ok(InstallUpdateOutcome::UpdateChanged) => {
                        view.app_update = AppUpdateStatus::Idle;
                        view.check_update(cx);
                    }
                    Err(err) => {
                        let text = format!("{err:#}");
                        kit::error(&text);
                        view.app_update = AppUpdateStatus::Error(text);
                    }
                }
            },
        );
        cx.notify();
    }

    fn cancel_update(&mut self, cx: &mut Context<Self>) {
        if self.app_update.is_downloading() && !self.app_update.is_installing() && !self.update_cancelling {
            self.update_cancelling = true;
            cmd::cancel_update_download();
            cx.notify();
        }
    }

    fn set_auto_update(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.auto_update_saving {
            return;
        }
        let previous = self.config.auto_check_update;
        self.config.auto_check_update = enabled;
        self.auto_update_saving = true;
        kit::run(
            cx,
            async move {
                cmd::patch_verge_config(IVerge {
                    auto_check_update: Some(enabled),
                    ..Default::default()
                })
                .await
                .map_err(failure)
            },
            move |view, result, _| {
                view.auto_update_saving = false;
                if let Err(err) = result {
                    view.config.auto_check_update = previous;
                    kit::error(format!("{err:#}"));
                }
            },
        );
        cx.notify();
    }

    // ---- misc ----

    fn app_lifecycle(&mut self, restart: bool, cx: &Context<Self>) {
        if desktop::is_preview() {
            desktop::exit(restart);
            return;
        }
        if self.confirming {
            return;
        }
        self.confirming = true;
        kit::run(
            cx,
            async move {
                if restart {
                    cmd::restart_app().await.map_err(failure)?;
                } else {
                    cmd::exit_app().await;
                }
                Ok(())
            },
            |view, result, _| {
                view.confirming = false;
                if let Err(err) = result {
                    kit::error(format!("{err:#}"));
                }
            },
        );
    }

    fn open_dir(&self, kind: DirectoryKind, cx: &Context<Self>) {
        kit::run(
            cx,
            async move {
                match kind {
                    DirectoryKind::AppConf => cmd::open_app_dir(),
                    DirectoryKind::Core => cmd::open_core_dir().await,
                    DirectoryKind::Logs => cmd::open_logs_dir(),
                }
                .map_err(failure)
            },
            |_, result, _| {
                if let Err(err) = result {
                    kit::error(format!("{err:#}"));
                }
            },
        );
    }

    fn open_url(&self, url: String, cx: &Context<Self>) {
        kit::run(
            cx,
            async move {
                tokio::task::spawn_blocking(move || open::that(url)).await??;
                Ok(())
            },
            |_, result, _| {
                if let Err(err) = result {
                    kit::error(format!("{err:#}"));
                }
            },
        );
    }

    fn copy(&self, text: String, done: String, cx: &Context<Self>) {
        kit::run(cx, desktop::copy_text(text), move |_, result, _| match result {
            Ok(()) => kit::notice(done),
            Err(err) => kit::error(format!("{err:#}")),
        });
    }

    fn open_uwp(&mut self, cx: &mut Context<Self>) {
        if self.misc_busy {
            return;
        }
        self.misc_busy = true;
        kit::run(
            cx,
            async { cmd::invoke_uwp_tool().map_err(failure) },
            |view, result, _| {
                view.misc_busy = false;
                if let Err(err) = result {
                    kit::error(format!("{err:#}"));
                }
            },
        );
        cx.notify();
    }
}

fn failure(err: cmd::CommandFailure) -> anyhow::Error {
    anyhow::anyhow!(err.detail)
}

fn service_failure_title(op: ServiceOperation) -> String {
    match op {
        ServiceOperation::Install => tr(
            "settings.feedback.errors.clashService.installFailed",
            "Failed to install the service",
        ),
        ServiceOperation::Reinstall => tr(
            "settings.feedback.errors.clashService.reinstallFailed",
            "Failed to reinstall the service",
        ),
        ServiceOperation::Repair => tr(
            "settings.feedback.errors.clashService.repairFailed",
            "Failed to repair the service",
        ),
        ServiceOperation::Uninstall => tr(
            "settings.feedback.errors.clashService.uninstallFailed",
            "Failed to uninstall the service",
        ),
        ServiceOperation::ContinueWithSidecar => tr(
            "settings.feedback.errors.clashService.sidecarFailed",
            "Failed to continue with Sidecar",
        ),
        ServiceOperation::RestartCore => tr(
            "settings.feedback.errors.clash.restartFailed",
            "Failed to restart the core",
        ),
    }
}

fn service_label(op: ServiceOperation) -> String {
    match op {
        ServiceOperation::Install => tr(
            "settings.sections.proxyControl.actions.installService",
            "Install Service",
        ),
        ServiceOperation::Reinstall => tr("layout.components.serviceMigration.reinstall", "Reinstall service"),
        ServiceOperation::Repair => tr("layout.components.serviceMigration.repair", "Repair service"),
        ServiceOperation::Uninstall => tr(
            "settings.sections.proxyControl.actions.uninstallService",
            "Uninstall Service",
        ),
        ServiceOperation::ContinueWithSidecar => tr(
            "layout.components.serviceMigration.continueSidecar",
            "Continue with Sidecar",
        ),
        ServiceOperation::RestartCore => tr(
            "settings.sections.proxyControl.actions.switchToServiceMode",
            "Switch to service mode",
        ),
    }
}

fn service_busy_label(op: ServiceOperation) -> String {
    match op {
        ServiceOperation::Install | ServiceOperation::Reinstall | ServiceOperation::Repair => {
            tr("settings.statuses.clashService.installing", "Installing Service...")
        }
        ServiceOperation::Uninstall => tr("settings.statuses.clashService.uninstalling", "Uninstalling Service..."),
        ServiceOperation::ContinueWithSidecar | ServiceOperation::RestartCore => {
            tr("settings.statuses.clash.restarting", "Restarting Core...")
        }
    }
}

fn mode_label(state: &RunState) -> String {
    match (state.mode, state.is_admin) {
        (RunningMode::Service, true) => tr(
            "home.components.systemInfo.badges.adminServiceMode",
            "Admin + Service Mode",
        ),
        (RunningMode::Service, false) => tr("home.components.systemInfo.badges.serviceMode", "Service Mode"),
        (RunningMode::Sidecar, true) => tr("home.components.systemInfo.badges.adminMode", "Administrator Mode"),
        (RunningMode::Sidecar, false) => tr("home.components.systemInfo.badges.sidecarMode", "User Mode"),
        (RunningMode::NotRunning, _) => tr("home.components.systemInfo.badges.notRunning", "Core Not Running"),
    }
}

async fn load() -> anyhow::Result<Loaded> {
    let verge = Config::verge().await.latest_arc();
    let config = CoreConfigSnapshot::from_verge(&verge);
    let mut installed = CoreInstallStatus::default();
    for variant in CoreVariant::ALL {
        let present =
            variant.is_bundled() || cmd::is_clash_core_installed(variant.core_id().to_owned()).unwrap_or(false);
        installed.set_installed(variant, present);
    }
    let diagnostics = tokio::task::spawn_blocking(|| {
        let diagnostic_text = clash_verge_sysinfo::diagnostic_info();
        RuntimeDiagnosticsSnapshot {
            fields: parse_diagnostic_lines(&diagnostic_text),
            diagnostic_text,
            app_dir: cmd::get_app_dir().map_err(|err| err.detail).unwrap_or_else(|err| err),
            uptime_label: format_uptime(clash_verge_sysinfo::get_app_uptime()),
            is_admin: clash_verge_sysinfo::is_admin(),
        }
    })
    .await?;
    Ok(Loaded {
        state: RUN_STATE.state(),
        config,
        installed,
        diagnostics,
    })
}

// ---- rendering ----

fn setting_row(label: impl Into<SharedString>, detail: Option<String>, cx: &Context<CoreSettings>) -> Div {
    let border = cx.theme().border;
    kit::row()
        .justify_between()
        .gap_4()
        .py_2()
        .border_b_1()
        .border_color(border)
        .child(
            div()
                .flex()
                .flex_col()
                .gap_0p5()
                .min_w_0()
                .flex_1()
                .child(div().font_weight(FontWeight::MEDIUM).child(label.into()))
                .when_some(detail, |d, detail| d.child(kit::muted(detail, cx))),
        )
}

fn result_line(result: &Option<Result<String, String>>, cx: &Context<CoreSettings>) -> Option<Div> {
    let (text, color) = match result.as_ref()? {
        Ok(text) => (text.clone(), cx.theme().success),
        Err(text) => (text.clone(), cx.theme().danger),
    };
    Some(
        div()
            .px_3()
            .py_2()
            .rounded(px(8.))
            .bg(color.opacity(0.1))
            .text_color(color)
            .text_size(px(12.))
            .child(text),
    )
}

fn badge(text: impl Into<SharedString>, color: gpui::Hsla) -> Div {
    kit::row()
        .h(px(22.))
        .px_2()
        .rounded_full()
        .bg(color.opacity(0.12))
        .text_color(color)
        .text_size(px(12.))
        .child(div().size(px(6.)).rounded_full().bg(color))
        .child(text.into())
}

fn progress_block(id: &'static str, progress: DownloadProgress, cx: &Context<CoreSettings>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            Progress::new(id)
                .loading(!progress.is_determinate())
                .value(progress.percent()),
        )
        .child(kit::muted(progress.summary_label(), cx))
}

impl CoreSettings {
    fn service_card(&self, cx: &Context<Self>) -> Div {
        let mut card = kit::card(cx).child(kit::heading(tr(
            "home.components.systemInfo.fields.runningMode",
            "Service & running mode",
        )));
        let Some(state) = self.state.as_ref() else {
            return card.child(kit::muted(
                self.load_error.clone().unwrap_or_else(|| {
                    tr(
                        "layout.components.serviceMigration.checkingMessage",
                        "Checking the system service status…",
                    )
                }),
                cx,
            ));
        };
        let theme = cx.theme();
        let (health, color, detail) = match &state.health {
            ServiceHealth::Unknown => (
                "Checking",
                theme.muted_foreground,
                Some(tr(
                    "layout.components.serviceMigration.checkingMessage",
                    "Checking the system service status…",
                )),
            ),
            ServiceHealth::Ready => ("Installed", theme.success, None),
            ServiceHealth::NotInstalled => ("Not installed", theme.muted_foreground, None),
            ServiceHealth::VersionMismatch => (
                "Version mismatch",
                theme.warning,
                Some(tr(
                    "layout.components.serviceMigration.message",
                    "The service version does not match this app.",
                )),
            ),
            ServiceHealth::Unavailable(reason) => ("Unavailable", theme.danger, Some(reason.clone())),
        };
        let mode_color = match state.mode {
            RunningMode::Service => theme.success,
            RunningMode::Sidecar => theme.primary,
            RunningMode::NotRunning => theme.danger,
        };
        card = card
            .child(
                kit::row()
                    .flex_wrap()
                    .child(badge(format!("Service: {health}"), color))
                    .child(badge(mode_label(state), mode_color))
                    .when(state.sidecar_allowed && state.mode != RunningMode::Service, |d| {
                        d.child(badge(
                            tr(
                                "layout.components.serviceMigration.continueSidecar",
                                "Continue with Sidecar",
                            ),
                            theme.warning,
                        ))
                    }),
            )
            .when_some(detail, |d, detail| d.child(kit::muted(detail, cx)));

        let busy = self.busy();
        let mut actions = kit::row().flex_wrap();
        if let Some(op) = self.service_busy {
            actions = actions.child(
                kit::button("service-busy", service_busy_label(op))
                    .loading(true)
                    .disabled(true),
            );
        } else if let Some(op) = primary_service_action(state) {
            actions = actions.child(
                kit::button("service-primary", service_label(op))
                    .primary()
                    .disabled(busy)
                    .on_click(cx.listener(move |view, _, _, cx| view.service_requested(op, cx))),
            );
        }
        if self.service_busy.is_none() {
            if can_continue_with_sidecar(state) {
                actions = actions.child(
                    kit::button("service-sidecar", service_label(ServiceOperation::ContinueWithSidecar))
                        .disabled(busy)
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.service_requested(ServiceOperation::ContinueWithSidecar, cx)
                        })),
                );
            }
            if matches!(state.health, ServiceHealth::Ready) && primary_service_action(state).is_none() {
                actions = actions.child(
                    kit::button("service-repair", service_label(ServiceOperation::Repair))
                        .disabled(busy || state.op_in_flight)
                        .on_click(cx.listener(|view, _, _, cx| view.service_requested(ServiceOperation::Repair, cx))),
                );
            }
            if can_uninstall_service(state) {
                actions = actions.child(
                    kit::button("service-remove", service_label(ServiceOperation::Uninstall))
                        .danger()
                        .disabled(busy)
                        .on_click(
                            cx.listener(|view, _, _, cx| view.service_requested(ServiceOperation::Uninstall, cx)),
                        ),
                );
            }
        }
        if state.op_in_flight && self.service_busy.is_none() {
            actions = actions.child(kit::muted(
                tr(
                    "layout.components.serviceMigration.checkingMessage",
                    "A service operation is in progress…",
                ),
                cx,
            ));
        }
        card.child(actions)
            .when_some(result_line(&self.service_result, cx), |d, line| d.child(line))
    }

    fn core_card(&self, cx: &Context<Self>) -> Div {
        let busy = self.busy();
        let version = match &self.core_version {
            Some(Ok(version)) => version.clone(),
            Some(Err(err)) => format!("unavailable ({err})"),
            None if self.state.as_ref().is_some_and(|s| s.mode != RunningMode::NotRunning) => "…".into(),
            None => tr("home.components.systemInfo.badges.notRunning", "Core Not Running"),
        };
        let header = kit::row()
            .justify_between()
            .child(kit::heading(tr(
                "settings.sections.clash.form.fields.clashCore",
                "Clash Core",
            )))
            .child(
                kit::row()
                    .child(
                        kit::button("core-upgrade", tr("shared.actions.upgrade", "Upgrade"))
                            .loading(self.core_upgrading)
                            .disabled(busy)
                            .on_click(cx.listener(|view, _, _, cx| view.upgrade_core(cx))),
                    )
                    .child(
                        kit::button("core-restart", tr("shared.actions.restart", "Restart"))
                            .loading(self.core_restarting)
                            .disabled(busy)
                            .on_click(cx.listener(|view, _, _, cx| view.restart_core(cx))),
                    ),
            );
        let mut card = kit::card(cx).child(header).child(kit::muted(
            format!(
                "{}: {version}",
                tr("home.components.clashInfo.fields.coreVersion", "Core Version")
            ),
            cx,
        ));
        for (index, variant) in CoreVariant::ALL.into_iter().enumerate() {
            let selected = variant == self.config.selected_core;
            let installed = self.installed.is_installed(variant);
            let accent = cx.theme().primary;
            let hover = cx.theme().muted;
            let detail = if installed {
                format!("/{}", variant.core_id())
            } else {
                format!("/{} · not downloaded", variant.core_id())
            };
            let item = kit::row()
                .id(("core-variant", index))
                .justify_between()
                .px_3()
                .py_2()
                .rounded(px(8.))
                .border_1()
                .border_color(if selected {
                    accent.opacity(0.5)
                } else {
                    cx.theme().border
                })
                .when(selected, |d| d.bg(accent.opacity(0.08)))
                .when(!selected && !busy, |d| {
                    d.cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |view, _, _, cx| view.select_core(variant, cx)))
                })
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .child(div().font_weight(FontWeight::MEDIUM).child(variant.display_name()))
                        .child(kit::muted(detail, cx)),
                )
                .child(if self.changing_core == Some(variant) {
                    kit::muted(tr("settings.statuses.clash.restarting", "Restarting Core..."), cx)
                } else {
                    badge(
                        tr(variant.chip_key(), variant.chip_fallback()),
                        if selected { accent } else { cx.theme().muted_foreground },
                    )
                });
            card = card.child(item);
        }
        if let Some(download) = &self.download {
            card = card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .rounded(px(8.))
                    .bg(cx.theme().muted)
                    .child(format!(
                        "{} · {}",
                        tr("settings.modals.clashCore.download.title", "Download Core"),
                        download.variant.display_name()
                    ))
                    .child(progress_block("core-download-progress", download.progress, cx))
                    .child(
                        kit::row().justify_end().child(
                            kit::button("core-download-cancel", tr("shared.actions.cancel", "Cancel"))
                                .loading(download.cancelling)
                                .disabled(download.cancelling)
                                .on_click(cx.listener(|view, _, _, cx| view.cancel_core_download(cx))),
                        ),
                    ),
            );
        }
        card.when_some(result_line(&self.core_result, cx), |d, line| d.child(line))
    }

    fn update_card(&self, cx: &Context<Self>) -> Div {
        if !SilentUpdater::available() {
            return kit::card(cx)
                .child(kit::heading(format!("Clash Phoenix · v{VERSION}")))
                .child(kit::muted(
                    tr("settings.modals.update.manual", "This build uses manual updates."),
                    cx,
                ))
                .child(
                    kit::button(
                        "project-releases",
                        tr("settings.modals.update.actions.goToRelease", "Go to Release Page"),
                    )
                    .primary()
                    .on_click(|_, _, cx| cx.open_url(model::GITHUB_RELEASES_URL)),
                );
        }
        let status = match &self.app_update {
            AppUpdateStatus::Idle => None,
            AppUpdateStatus::Checking => Some(Ok("Checking for updates…".to_owned())),
            AppUpdateStatus::UpToDate => Some(Ok(tr(
                "settings.components.verge.advanced.notifications.latestVersion",
                "Currently on the Latest Version",
            ))),
            AppUpdateStatus::Available { version } => Some(Ok(format_template(
                &tr("settings.modals.update.title", "New Version v{{version}}"),
                &[("{{version}}", version)],
            ))),
            AppUpdateStatus::Downloading { .. } => None,
            AppUpdateStatus::Error(err) => Some(Err(err.clone())),
        };
        let mut actions = kit::row().flex_wrap().child(
            kit::button(
                "update-check",
                tr(
                    "settings.components.verge.advanced.fields.checkUpdates",
                    "Check for Updates",
                ),
            )
            .loading(matches!(self.app_update, AppUpdateStatus::Checking))
            .disabled(self.app_update.is_busy())
            .on_click(cx.listener(|view, _, _, cx| view.check_update(cx))),
        );
        if let AppUpdateStatus::Available { version } = &self.app_update {
            let url = release_tag_url(version);
            actions = actions
                .child(
                    kit::button("update-install", tr("settings.modals.update.actions.update", "Update"))
                        .primary()
                        .disabled(self.busy())
                        .on_click(cx.listener(|view, _, _, cx| view.install_update(cx))),
                )
                .child(
                    kit::button(
                        "update-release",
                        tr("settings.modals.update.actions.goToRelease", "Go to Release Page"),
                    )
                    .ghost()
                    .on_click(cx.listener(move |view, _, _, cx| view.open_url(url.clone(), cx))),
                );
        }
        let mut card = kit::card(cx)
            .child(kit::heading(tr(
                "settings.components.verge.advanced.fields.checkUpdates",
                "Updates",
            )))
            .child(
                setting_row(
                    tr("settings.modals.misc.fields.autoCheckUpdate", "Auto Check Update"),
                    Some(format!(
                        "{}: v{VERSION}",
                        tr(
                            "settings.components.verge.advanced.fields.vergeVersion",
                            "Phoenix Version"
                        )
                    )),
                    cx,
                )
                .child(
                    Switch::new("auto-check-update")
                        .small()
                        .checked(self.config.auto_check_update)
                        .disabled(self.auto_update_saving)
                        .on_change(cx.listener(|view, checked: &bool, _, cx| view.set_auto_update(*checked, cx))),
                ),
            )
            .child(actions);
        if let AppUpdateStatus::Downloading { version, progress } = &self.app_update {
            card = card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .rounded(px(8.))
                    .bg(cx.theme().muted)
                    .child(format!("v{version}"))
                    .child(progress_block("update-progress", *progress, cx))
                    .when(!progress.installing, |d| {
                        d.child(
                            kit::row().justify_end().child(
                                kit::button("update-cancel", tr("shared.actions.cancel", "Cancel"))
                                    .loading(self.update_cancelling)
                                    .disabled(self.update_cancelling)
                                    .on_click(cx.listener(|view, _, _, cx| view.cancel_update(cx))),
                            ),
                        )
                    }),
            );
        }
        card.when_some(result_line(&status, cx), |d, line| d.child(line))
    }

    fn graphics_card(&self, window: &Window, cx: &Context<Self>) -> Div {
        let mut card = kit::card(cx).child(info_row(
            tr("settings.components.verge.advanced.fields.renderer", "Renderer"),
            renderer_name().into(),
            cx,
        ));
        if let Some(gpu) = window.gpu_specs() {
            card = card.child(info_row("GPU".into(), gpu.device_name, cx));
            let driver = [gpu.driver_name, gpu.driver_info]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            if !driver.is_empty() {
                card = card.child(info_row(
                    tr("settings.components.verge.advanced.fields.driver", "Driver"),
                    driver,
                    cx,
                ));
            }
            if gpu.is_software_emulated {
                card = card.child(div().text_color(cx.theme().warning).child(tr(
                    "settings.components.verge.advanced.fields.softwareRendering",
                    "Software rendering",
                )));
            }
        }
        let actions = kit::row().justify_end().child(
            kit::button("copy-graphics", tr("shared.actions.copy", "Copy")).on_click(cx.listener(
                |view, _, window, cx| {
                    view.copy(
                        graphics_info(window),
                        tr("shared.feedback.notifications.common.copySuccess", "Copied"),
                        cx,
                    )
                },
            )),
        );
        #[cfg(debug_assertions)]
        let actions = actions.child(
            kit::button("gpui-inspector", "GPUI Inspector")
                .ghost()
                .on_click(cx.listener(|_, _, window, cx| window.toggle_inspector(cx))),
        );
        card.child(info_row(
            tr(
                "settings.components.verge.advanced.fields.displayScale",
                "Display scale",
            ),
            format!("{:.0}%", window.scale_factor() * 100.),
            cx,
        ))
        .child(actions)
    }

    fn runtime_card(&self, cx: &Context<Self>) -> Div {
        let diagnostics = &self.diagnostics;
        let admin = if diagnostics.is_admin { "Yes" } else { "No" };
        let mut card = kit::card(cx)
            .child(
                kit::row()
                    .justify_between()
                    .child(kit::heading(tr("home.components.systemInfo.title", "Runtime Info")))
                    .child(
                        kit::row()
                            .child(
                                kit::button(
                                    "diag-toggle",
                                    if self.show_diagnostics {
                                        tr("shared.actions.hideDetails", "Hide Details")
                                    } else {
                                        tr("shared.actions.showDetails", "Show Details")
                                    },
                                )
                                .ghost()
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.show_diagnostics ^= true;
                                    cx.notify();
                                })),
                            )
                            .child(
                                kit::button(
                                    "diag-copy",
                                    tr(
                                        "settings.components.verge.advanced.fields.exportDiagnostics",
                                        "Export Diagnostic Info",
                                    ),
                                )
                                .disabled(diagnostics.diagnostic_text.is_empty())
                                .on_click(cx.listener(|view, _, window, cx| {
                                    let text =
                                        format!("{}\n{}", view.diagnostics.diagnostic_text, graphics_info(window));
                                    view.copy(
                                        text,
                                        tr("shared.feedback.notifications.common.copySuccess", "Copied"),
                                        cx,
                                    );
                                })),
                            ),
                    ),
            )
            .child(info_row(
                tr("home.components.clashInfo.fields.uptime", "Uptime"),
                diagnostics.uptime_label.clone(),
                cx,
            ))
            .child(info_row("Administrator".into(), admin.into(), cx))
            .child(info_row("App directory".into(), diagnostics.app_dir.clone(), cx));
        if self.show_diagnostics {
            card = card.children(
                diagnostics
                    .fields
                    .iter()
                    .map(|(key, value)| info_row(key.clone(), value.clone(), cx)),
            );
        }
        card
    }

    fn management_actions(&self, cx: &Context<Self>) -> Div {
        kit::row()
            .justify_end()
            .child(
                kit::button("link-issues", "Report an issue")
                    .ghost()
                    .on_click(cx.listener(|view, _, _, cx| view.open_url(GITHUB_ISSUES_URL.to_owned(), cx))),
            )
            .child(
                kit::button("app-restart", "Restart app")
                    .disabled(self.confirming)
                    .on_click(cx.listener(|view, _, _, cx| view.request(PendingConfirmation::RestartApp, cx))),
            )
    }

    fn confirmation(&self, pending: PendingConfirmation, cx: &Context<Self>) -> AnyElement {
        let (title, message, danger) = match pending {
            PendingConfirmation::Service(op) => {
                let message = match op {
                    ServiceOperation::Uninstall => "The core will continue in user mode (Sidecar). TUN mode requires the service or administrator privileges.".to_owned(),
                    ServiceOperation::ContinueWithSidecar => tr("layout.components.serviceMigration.unavailableMessage",
                        "Continue with Sidecar for this session."),
                    _ => "This changes the system service and may ask for administrator permission.".to_owned(),
                };
                (service_label(op), message, op.is_destructive())
            }
            PendingConfirmation::DownloadCore(variant) => (
                tr("settings.modals.clashCore.download.title", "Download Core"),
                format_template(
                    &tr(
                        "settings.modals.clashCore.download.message",
                        "{{name}} is not bundled with the app and must be downloaded before it can be used.",
                    ),
                    &[("{{name}}", variant.display_name())],
                ),
                false,
            ),
            PendingConfirmation::RestartApp => (
                "Restart app".to_owned(),
                "Clash Phoenix will close and start again.".to_owned(),
                false,
            ),
        };
        let ok_label = match pending {
            PendingConfirmation::DownloadCore(_) => tr("settings.modals.clashCore.download.confirm", "Download"),
            _ => tr("shared.actions.confirm", "Confirm"),
        };
        let ok = kit::button("confirm-ok", ok_label)
            .loading(self.confirming)
            .disabled(self.confirming)
            .on_click(cx.listener(|view, _, _, cx| view.confirm(cx)));
        let ok = if danger { ok.danger() } else { ok.primary() };
        let theme = cx.theme();
        div()
            .id("core-confirm-backdrop")
            .absolute()
            .inset_0()
            .bg(theme.overlay)
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, _, _, cx| view.cancel_confirmation(cx)),
            )
            .child(
                div()
                    .id("core-confirm-card")
                    .w(px(420.))
                    .max_w_full()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_5()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.background)
                    .shadow_lg()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(kit::heading(title))
                    .child(div().child(message))
                    .child(
                        kit::row()
                            .justify_end()
                            .pt_1()
                            .child(
                                kit::button("confirm-cancel", tr("shared.actions.cancel", "Cancel"))
                                    .ghost()
                                    .disabled(self.confirming)
                                    .on_click(cx.listener(|view, _, _, cx| view.cancel_confirmation(cx))),
                            )
                            .child(ok),
                    ),
            )
            .into_any_element()
    }
}

fn info_row(label: String, value: String, cx: &Context<CoreSettings>) -> Div {
    kit::row()
        .justify_between()
        .gap_4()
        .text_size(px(12.))
        .child(
            div()
                .flex_shrink_0()
                .text_color(cx.theme().muted_foreground)
                .child(label),
        )
        .child(div().min_w_0().truncate().child(value))
}

const fn renderer_name() -> &'static str {
    if cfg!(windows) {
        "GPUI · Direct3D 11"
    } else if cfg!(target_os = "macos") {
        "GPUI · Metal"
    } else {
        "GPUI · wgpu (Vulkan / OpenGL)"
    }
}

fn graphics_info(window: &Window) -> String {
    let mut info = format!(
        "Renderer: {}\nScale: {:.0}%",
        renderer_name(),
        window.scale_factor() * 100.
    );
    if let Some(gpu) = window.gpu_specs() {
        info.push_str(&format!(
            "\nGPU: {}\nDriver: {} {}\nSoftware: {}",
            gpu.device_name, gpu.driver_name, gpu.driver_info, gpu.is_software_emulated
        ));
    }
    info
}

impl Render for CoreSettings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let section = match self.section {
            Section::Core => kit::column()
                .child(self.core_card(cx))
                .child(self.service_card(cx))
                .child(self.runtime_card(cx))
                .child(self.management_actions(cx)),
            Section::Graphics => self.graphics_card(window, cx),
            Section::Update => self.update_card(cx),
            Section::Service | Section::Uninstall => self.service_card(cx),
            Section::EnableTun => kit::column()
                .child(div().child(tr(
                    "layout.components.sysproxyPrivilege.tunMessage",
                    "Install or repair the service, restart the core and enable TUN mode.",
                )))
                .child(self.service_card(cx)),
        };
        let content = div()
            .id(("core-settings-scroll", self.section as usize))
            .size_full()
            .overflow_y_scrollbar()
            .child(
                kit::column()
                    .px(px(4.))
                    .when_some(self.load_error.clone().filter(|_| self.state.is_some()), |d, err| {
                        d.child(result_line(&Some(Err(err)), cx).unwrap_or_else(div))
                    })
                    .child(section),
            );
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .text_size(px(13.))
            .text_color(cx.theme().foreground)
            .child(content)
            .when_some(self.pending, |d, pending| d.child(self.confirmation(pending, cx)))
    }
}
