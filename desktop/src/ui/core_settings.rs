mod model;
mod stream;

use gpui::{
    AnyElement, Context, Div, FocusHandle, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _, button::ButtonVariants as _, progress::Progress,
    scroll::ScrollableElement as _, switch::Switch,
};

use crate::{
    config::{Config, IVerge},
    core::{
        CoreManager, SilentUpdater,
        handle::Handle,
        manager::RunningMode,
        runstate::{PendingAction, RUN_STATE, RunState, ServiceHealth},
        updater::InstallUpdateOutcome,
    },
    desktop,
    feat::{self, ServiceInstallOutcome},
    ui::{
        format,
        kit::{self, AsyncJob, Modal, ModalAction, Tone},
        locale::t,
        style,
    },
};

use self::model::{
    AppUpdateStatus, CoreConfigSnapshot, CoreInstallStatus, CoreVariant, DOCS_URL, DirectoryKind, DownloadProgress,
    GITHUB_ISSUES_URL, GITHUB_REPO_URL, PendingConfirmation, RuntimeDiagnosticsSnapshot, ServiceOperation,
    can_continue_with_sidecar, can_uninstall_service, format_uptime, parse_diagnostic_lines, primary_service_action,
    release_tag_url,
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
    pub(super) fn title(self) -> SharedString {
        match self {
            Self::Graphics => t!("settings.components.verge.advanced.fields.graphics"),
            Self::Core => t!("settings.sections.clash.form.fields.clashCore"),
            Self::Service => t!("home.components.systemInfo.fields.runningMode"),
            Self::EnableTun => t!("layout.components.sysproxyPrivilege.tunTitle"),
            Self::Uninstall => service_label(ServiceOperation::Uninstall),
            Self::Update => t!("settings.components.verge.advanced.fields.checkUpdates"),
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
    load_job: AsyncJob,
    core_version: Option<Result<String, String>>,
    version_job: AsyncJob,

    service_busy: Option<ServiceOperation>,
    service_result: Option<Result<SharedString, SharedString>>,

    changing_core: Option<CoreVariant>,
    core_restart_job: AsyncJob,
    core_upgrade_job: AsyncJob,
    core_result: Option<Result<SharedString, SharedString>>,
    download: Option<CoreDownload>,
    download_gen: u64,

    app_update: AppUpdateStatus,
    update_gen: u64,
    update_cancelling: bool,
    auto_update_job: AsyncJob,

    pending: Option<PendingConfirmation>,
    confirm_focus: FocusHandle,
    lifecycle_job: AsyncJob,
    uwp_job: AsyncJob,
    show_diagnostics: bool,
}

impl CoreSettings {
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        Self {
            section: Section::Core,
            state: None,
            config: CoreConfigSnapshot::default(),
            installed: CoreInstallStatus::default(),
            diagnostics: RuntimeDiagnosticsSnapshot::default(),
            load_error: None,
            load_job: AsyncJob::default(),
            core_version: None,
            version_job: AsyncJob::default(),
            service_busy: None,
            service_result: None,
            changing_core: None,
            core_restart_job: AsyncJob::default(),
            core_upgrade_job: AsyncJob::default(),
            core_result: None,
            download: None,
            download_gen: 0,
            app_update: AppUpdateStatus::Idle,
            update_gen: 0,
            update_cancelling: false,
            auto_update_job: AsyncJob::default(),
            pending: None,
            confirm_focus: cx.focus_handle(),
            lifecycle_job: AsyncJob::default(),
            uwp_job: AsyncJob::default(),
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

    pub(super) fn version(&self) -> SharedString {
        match &self.core_version {
            Some(Ok(version)) => version.clone().into(),
            _ if self
                .state
                .as_ref()
                .is_some_and(|state| state.mode == RunningMode::NotRunning) =>
            {
                t!("home.components.systemInfo.badges.notRunning")
            }
            _ => SharedString::default(),
        }
    }

    pub(super) fn app_version() -> String {
        format!("v{VERSION}")
    }

    pub(super) fn action_busy(&self, action: Action) -> bool {
        match action {
            Action::Uwp => self.uwp_job.busy(),
            Action::Update => matches!(self.app_update, AppUpdateStatus::Checking),
            Action::Exit => self.lifecycle_job.busy(),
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
                        .title(t!("settings.components.verge.advanced.fields.exit"))
                        .description("Clash Phoenix and its core will stop.")
                        .ok_text(t!("shared.actions.confirm"))
                        .cancel_text(t!("shared.actions.cancel"))
                        .on_ok(move |_, _, cx| {
                            let _ = owner.update(cx, |view, cx| view.app_lifecycle(false, cx));
                            true
                        })
                });
            }
            Action::Diagnostics => {
                let success = t!("shared.feedback.notifications.common.copySuccess");
                let graphics = graphics_info(window);
                kit::run(
                    cx,
                    async move {
                        let text = tokio::task::spawn_blocking(crate::core::sysinfo::diagnostic_info).await?;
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
                t!("settings.components.verge.advanced.notifications.versionCopied"),
                cx,
            ),
        }
    }

    pub(super) fn links(&self, cx: &Context<Self>) -> Div {
        kit::row().gap_0().children(
            [
                (
                    "manual",
                    "HelpOutlineRounded",
                    t!("settings.page.actions.manual"),
                    DOCS_URL,
                ),
                ("github", "GitHub", t!("settings.page.actions.github"), GITHUB_REPO_URL),
            ]
            .into_iter()
            .map(|(id, icon, label, url)| {
                kit::icon_button(id, icon, label, cx)
                    .h(px(40.))
                    .w(px(40.))
                    .on_click(cx.listener(move |view, _, _, cx| view.open_url(url.to_owned(), cx)))
            }),
        )
    }

    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        self.load_job.start(cx, load(), |view, result, cx| {
            match result {
                Ok(loaded) => {
                    view.state = Some(loaded.state);
                    // Keep the optimistic preference while its patch is still in flight.
                    let auto = view.config.auto_check_update;
                    view.config = loaded.config;
                    if view.auto_update_job.busy() {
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
    }

    fn refresh_core_version(&mut self, cx: &mut Context<Self>) {
        let running = self
            .state
            .as_ref()
            .is_some_and(|state| state.mode != RunningMode::NotRunning);
        if !running {
            self.version_job.cancel();
            self.core_version = None;
            return;
        }
        self.version_job.start(
            cx,
            async {
                let version = tokio::time::timeout(std::time::Duration::from_secs(5), Handle::mihomo().get_version())
                    .await
                    .map_err(|_| anyhow::anyhow!("core version request timed out"))?
                    .map_err(|err| anyhow::anyhow!("{err}"))?;
                Ok(version.version)
            },
            |view, result, _| {
                view.core_version = Some(result.map_err(|err| format!("{err:#}")));
            },
        );
    }

    fn busy(&self) -> bool {
        self.service_busy.is_some()
            || self.changing_core.is_some()
            || self.core_restart_job.busy()
            || self.core_upgrade_job.busy()
            || self.download.is_some()
            || self.app_update.is_installing()
    }

    // ---- confirmations ----

    fn request(&mut self, confirmation: PendingConfirmation, cx: &mut Context<Self>) {
        if self.lifecycle_job.busy() {
            return;
        }
        self.pending = Some(confirmation);
        cx.notify();
    }

    fn cancel_confirmation(&mut self, cx: &mut Context<Self>) {
        if self.lifecycle_job.busy() {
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
                        let action = match op {
                            ServiceOperation::Install => PendingAction::Install,
                            ServiceOperation::Reinstall => PendingAction::Reinstall,
                            _ => PendingAction::ForceReinstall,
                        };
                        if let ServiceInstallOutcome::Sidecar { reason } = feat::install_service(action).await? {
                            return Ok(SharedString::from(format::template(
                                &t!("settings.feedback.notifications.clashService.permissionFallback"),
                                &[("{{reason}}", &reason)],
                            )));
                        }
                        feat::restart_core().await?;
                        if op == ServiceOperation::Install {
                            t!("settings.feedback.notifications.clashService.installSuccess")
                        } else {
                            t!("layout.components.serviceMigration.success")
                        }
                    }
                    ServiceOperation::Uninstall => {
                        CoreManager::global().uninstall_service_and_start_sidecar().await?;
                        t!("settings.feedback.notifications.clashService.uninstallSuccess")
                    }
                    ServiceOperation::ContinueWithSidecar => {
                        CoreManager::global().continue_with_sidecar(None).await?;
                        t!("home.components.systemInfo.badges.sidecarMode")
                    }
                    ServiceOperation::RestartCore => {
                        feat::restart_core().await?;
                        t!("settings.feedback.notifications.clash.restartSuccess")
                    }
                };
                if enable_tun {
                    anyhow::ensure!(
                        RUN_STATE.state().tun_capable(),
                        "{}",
                        t!("settings.sections.proxyControl.messages.installedCoreNotOnService")
                    );
                    feat::patch_verge_config(IVerge {
                        enable_tun_mode: Some(true),
                        ..Default::default()
                    })
                    .await?;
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
                        let text: SharedString = format!("{}: {err:#}", service_failure_title(op)).into();
                        kit::error(text.clone());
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
            async move { feat::is_core_installed(variant.core_id()) },
            move |view, result, cx| match result {
                Ok(true) => view.switch_core(variant, cx),
                Ok(false) => {
                    view.changing_core = None;
                    view.installed.set_installed(variant, false);
                    view.request(PendingConfirmation::DownloadCore(variant), cx);
                }
                Err(err) => {
                    view.changing_core = None;
                    view.core_failed(format!("{err:#}").into());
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
                feat::change_clash_core(variant.core_id()).await
            },
            move |view, result, cx| {
                view.changing_core = None;
                match result {
                    Ok(()) => {
                        view.config.selected_core = variant;
                        view.core_result = Some(Ok(t!("settings.feedback.notifications.clash.changeSuccess")));
                    }
                    Err(err) => view.core_failed(
                        format!("{}: {err:#}", t!("settings.feedback.notifications.clash.changeFailed")).into(),
                    ),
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
                feat::download_core(variant.core_id(), |event| {
                    let _ = events.send(event);
                })
                .await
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
                    Ok(false) => view.core_result = Some(Ok(t!("shared.actions.cancel"))),
                    Err(err) => view.core_failed(format!("{err:#}").into()),
                }
            },
        );
        cx.notify();
    }

    fn cancel_core_download(&mut self, cx: &mut Context<Self>) {
        if let Some(download) = self.download.as_mut().filter(|d| !d.cancelling) {
            download.cancelling = true;
            feat::cancel_core_download();
            cx.notify();
        }
    }

    fn restart_core(&mut self, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        self.core_result = None;
        self.core_restart_job
            .start(cx, async { Ok(feat::restart_core().await?) }, |view, result, cx| {
                match result {
                    Ok(()) => view.core_result = Some(Ok(t!("settings.feedback.notifications.clash.restartSuccess"))),
                    Err(err) => view
                        .core_failed(format!("{}: {err:#}", t!("settings.feedback.errors.clash.restartFailed")).into()),
                }
                view.refresh(cx);
            });
    }

    fn upgrade_core(&mut self, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        self.core_result = None;
        self.core_upgrade_job
            .start(cx, feat::upgrade_core(false), |view, result, cx| {
                match result {
                    Ok(report) => {
                        view.core_result = Some(Ok(if report.upgraded {
                            t!("settings.feedback.notifications.clash.versionUpdated")
                        } else {
                            t!("settings.feedback.notifications.clash.alreadyLatestVersion")
                        }))
                    }
                    Err(err) => view.core_failed(format!("{err:#}").into()),
                }
                view.refresh(cx);
            });
    }

    fn core_failed(&mut self, text: SharedString) {
        kit::error(text.clone());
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
                        kit::notice(t!("settings.components.verge.advanced.notifications.latestVersion"));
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
            move |events| async move {
                SilentUpdater::global()
                    .install_update(&requested, |event| {
                        let _ = events.send(event);
                    })
                    .await
            },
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
            SilentUpdater::global().cancel_download();
            cx.notify();
        }
    }

    fn set_auto_update(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.auto_update_job.busy() {
            return;
        }
        let previous = self.config.auto_check_update;
        self.config.auto_check_update = enabled;
        self.auto_update_job.start(
            cx,
            async move {
                feat::patch_verge_config(IVerge {
                    auto_check_update: Some(enabled),
                    ..Default::default()
                })
                .await?;
                Ok(())
            },
            move |view, result, _| {
                if let Err(err) = result {
                    view.config.auto_check_update = previous;
                    kit::error(format!("{err:#}"));
                }
            },
        );
    }

    // ---- misc ----

    fn app_lifecycle(&self, restart: bool, cx: &mut Context<Self>) {
        if desktop::is_preview() {
            desktop::exit(restart);
            return;
        }
        if self.lifecycle_job.busy() {
            return;
        }
        self.lifecycle_job.start(
            cx,
            async move {
                if restart {
                    feat::restart_app().await;
                } else {
                    feat::quit().await;
                }
                Ok(())
            },
            |_view, result, _| {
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
                    DirectoryKind::AppConf => feat::open_app_dir(),
                    DirectoryKind::Core => feat::open_core_dir().await,
                    DirectoryKind::Logs => feat::open_logs_dir(),
                }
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

    fn copy(&self, text: String, done: SharedString, cx: &Context<Self>) {
        kit::run(cx, desktop::copy_text(text), move |_, result, _| match result {
            Ok(()) => kit::notice(done),
            Err(err) => kit::error(format!("{err:#}")),
        });
    }

    fn open_uwp(&self, cx: &mut Context<Self>) {
        if self.uwp_job.busy() {
            return;
        }
        self.uwp_job
            .start(cx, async { crate::core::win_uwp::invoke_uwptools() }, |_, result, _| {
                if let Err(err) = result {
                    kit::error(format!("{err:#}"));
                }
            });
    }
}

fn service_failure_title(op: ServiceOperation) -> SharedString {
    match op {
        ServiceOperation::Install => t!("settings.feedback.errors.clashService.installFailed"),
        ServiceOperation::Reinstall => t!("settings.feedback.errors.clashService.reinstallFailed"),
        ServiceOperation::Repair => t!("settings.feedback.errors.clashService.repairFailed"),
        ServiceOperation::Uninstall => t!("settings.feedback.errors.clashService.uninstallFailed"),
        ServiceOperation::ContinueWithSidecar => t!("settings.feedback.errors.clashService.sidecarFailed"),
        ServiceOperation::RestartCore => t!("settings.feedback.errors.clash.restartFailed"),
    }
}

fn service_label(op: ServiceOperation) -> SharedString {
    match op {
        ServiceOperation::Install => t!("settings.sections.proxyControl.actions.installService"),
        ServiceOperation::Reinstall => t!("layout.components.serviceMigration.reinstall"),
        ServiceOperation::Repair => t!("layout.components.serviceMigration.repair"),
        ServiceOperation::Uninstall => t!("settings.sections.proxyControl.actions.uninstallService"),
        ServiceOperation::ContinueWithSidecar => t!("layout.components.serviceMigration.continueSidecar"),
        ServiceOperation::RestartCore => t!("settings.sections.proxyControl.actions.switchToServiceMode"),
    }
}

fn service_busy_label(op: ServiceOperation) -> SharedString {
    match op {
        ServiceOperation::Install | ServiceOperation::Reinstall | ServiceOperation::Repair => {
            t!("settings.statuses.clashService.installing")
        }
        ServiceOperation::Uninstall => t!("settings.statuses.clashService.uninstalling"),
        ServiceOperation::ContinueWithSidecar | ServiceOperation::RestartCore => {
            t!("settings.statuses.clash.restarting")
        }
    }
}

fn mode_label(state: &RunState) -> SharedString {
    match (state.mode, state.is_admin) {
        (RunningMode::Service, true) => t!("home.components.systemInfo.badges.adminServiceMode"),
        (RunningMode::Service, false) => t!("home.components.systemInfo.badges.serviceMode"),
        (RunningMode::Sidecar, true) => t!("home.components.systemInfo.badges.adminMode"),
        (RunningMode::Sidecar, false) => t!("home.components.systemInfo.badges.sidecarMode"),
        (RunningMode::NotRunning, _) => t!("home.components.systemInfo.badges.notRunning"),
    }
}

async fn load() -> anyhow::Result<Loaded> {
    let verge = Config::verge().await.latest_arc();
    let config = CoreConfigSnapshot::from_verge(&verge);
    let mut installed = CoreInstallStatus::default();
    for variant in CoreVariant::ALL {
        let present = variant.is_bundled() || feat::is_core_installed(variant.core_id()).unwrap_or(false);
        installed.set_installed(variant, present);
    }
    let diagnostics = tokio::task::spawn_blocking(|| {
        let diagnostic_text = crate::core::sysinfo::diagnostic_info();
        RuntimeDiagnosticsSnapshot {
            fields: parse_diagnostic_lines(&diagnostic_text),
            diagnostic_text,
            app_dir: crate::utils::dirs::app_home_dir()
                .map_or_else(|err| err.to_string(), |dir| dir.to_string_lossy().into_owned()),
            uptime_label: format_uptime(crate::core::sysinfo::get_app_uptime()),
            is_admin: crate::core::sysinfo::is_admin(),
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

fn result_line(result: &Option<Result<SharedString, SharedString>>, cx: &Context<CoreSettings>) -> Option<Div> {
    let (tone, text) = match result.as_ref()? {
        Ok(text) => (Tone::Success, text.clone()),
        Err(text) => (Tone::Error, text.clone()),
    };
    Some(kit::banner(tone, None, text, None, cx))
}

fn badge(text: impl Into<SharedString>, color: gpui::Hsla) -> Div {
    kit::row()
        .h(px(22.))
        .px_2()
        .rounded(px(style::RADIUS_PILL))
        .bg(color.opacity(0.12))
        .text_color(color)
        .text_size(px(style::TEXT_SM))
        .child(
            div()
                .size(px(style::RADIUS_SM))
                .rounded(px(style::RADIUS_PILL))
                .bg(color),
        )
        .child(text.into())
}

fn progress_block(id: &'static str, progress: DownloadProgress, cx: &Context<CoreSettings>) -> Div {
    let label = progress.summary_label();
    if progress.is_determinate() {
        kit::column()
            .gap_1()
            .child(Progress::new(id).value(progress.percent()))
            .child(kit::muted(label, cx))
    } else {
        div().child(
            kit::row()
                .id(id)
                .role(gpui::Role::ProgressIndicator)
                .aria_label(label.clone())
                .child(kit::spinner(cx.theme().primary).size_3p5())
                .child(kit::muted(label, cx)),
        )
    }
}

impl CoreSettings {
    fn service_card(&self, cx: &Context<Self>) -> Div {
        let mut card = kit::card(cx).child(kit::heading(t!("home.components.systemInfo.fields.runningMode")));
        let Some(state) = self.state.as_ref() else {
            return card.child(kit::muted(
                self.load_error.clone().map_or_else(
                    || t!("layout.components.serviceMigration.checkingMessage"),
                    SharedString::from,
                ),
                cx,
            ));
        };
        let theme = cx.theme();
        let (health, color, detail) = match &state.health {
            ServiceHealth::Unknown => (
                "Checking",
                theme.muted_foreground,
                Some(t!("layout.components.serviceMigration.checkingMessage")),
            ),
            ServiceHealth::Ready => ("Installed", theme.success, None),
            ServiceHealth::NotInstalled => ("Not installed", theme.muted_foreground, None),
            ServiceHealth::VersionMismatch => (
                "Version mismatch",
                theme.warning,
                Some(t!("layout.components.serviceMigration.message")),
            ),
            ServiceHealth::Unavailable(reason) => ("Unavailable", theme.danger, Some(reason.clone().into())),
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
                            t!("layout.components.serviceMigration.continueSidecar"),
                            theme.warning,
                        ))
                    }),
            )
            .when_some(detail, |d, detail| d.child(kit::muted(detail, cx)));

        let busy = self.busy();
        let mut actions = kit::row().flex_wrap();
        if let Some(op) = self.service_busy {
            actions = actions.child(kit::loading_button(kit::button("service-busy", service_busy_label(op))));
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
            actions = actions.child(kit::muted(t!("layout.components.serviceMigration.checkingMessage"), cx));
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
            None => t!("home.components.systemInfo.badges.notRunning").to_string(),
        };
        let header = kit::row()
            .justify_between()
            .child(kit::heading(t!("settings.sections.clash.form.fields.clashCore")))
            .child(
                kit::row()
                    .child(
                        kit::button("core-upgrade", t!("shared.actions.upgrade"))
                            .disabled(busy)
                            .when(self.core_upgrade_job.busy(), kit::loading_button)
                            .on_click(cx.listener(|view, _, _, cx| view.upgrade_core(cx))),
                    )
                    .child(
                        kit::button("core-restart", t!("shared.actions.restart"))
                            .disabled(busy)
                            .when(self.core_restart_job.busy(), kit::loading_button)
                            .on_click(cx.listener(|view, _, _, cx| view.restart_core(cx))),
                    ),
            );
        let mut card = kit::card(cx).child(header).child(kit::muted(
            format!("{}: {version}", t!("home.components.clashInfo.fields.coreVersion")),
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
                .rounded(px(style::RADIUS_MD))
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
                    kit::muted(t!("settings.statuses.clash.restarting"), cx)
                } else {
                    badge(
                        variant.chip_label(),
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
                    .rounded(px(style::RADIUS_MD))
                    .bg(cx.theme().muted)
                    .child(format!(
                        "{} · {}",
                        t!("settings.modals.clashCore.download.title"),
                        download.variant.display_name()
                    ))
                    .child(progress_block("core-download-progress", download.progress, cx))
                    .child(
                        kit::row().justify_end().child(
                            kit::button("core-download-cancel", t!("shared.actions.cancel"))
                                .when(download.cancelling, kit::loading_button)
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
                .child(kit::muted(t!("settings.modals.update.manual"), cx))
                .child(
                    kit::button("project-releases", t!("settings.modals.update.actions.goToRelease"))
                        .primary()
                        .on_click(|_, _, cx| cx.open_url(model::GITHUB_RELEASES_URL)),
                );
        }
        let status = match &self.app_update {
            AppUpdateStatus::Idle => None,
            AppUpdateStatus::Checking => Some(Ok(SharedString::from("Checking for updates…"))),
            AppUpdateStatus::UpToDate => Some(Ok(t!("settings.components.verge.advanced.notifications.latestVersion"))),
            AppUpdateStatus::Available { version } => Some(Ok(format::template(
                &t!("settings.modals.update.title"),
                &[("{{version}}", version)],
            )
            .into())),
            AppUpdateStatus::Downloading { .. } => None,
            AppUpdateStatus::Error(err) => Some(Err(err.clone().into())),
        };
        let mut actions = kit::row().flex_wrap().child(
            kit::button(
                "update-check",
                t!("settings.components.verge.advanced.fields.checkUpdates"),
            )
            .disabled(self.app_update.is_busy())
            .when(
                matches!(self.app_update, AppUpdateStatus::Checking),
                kit::loading_button,
            )
            .on_click(cx.listener(|view, _, _, cx| view.check_update(cx))),
        );
        if let AppUpdateStatus::Available { version } = &self.app_update {
            let url = release_tag_url(version);
            actions = actions
                .child(
                    kit::button("update-install", t!("settings.modals.update.actions.update"))
                        .primary()
                        .disabled(self.busy())
                        .on_click(cx.listener(|view, _, _, cx| view.install_update(cx))),
                )
                .child(
                    kit::button("update-release", t!("settings.modals.update.actions.goToRelease"))
                        .ghost()
                        .on_click(cx.listener(move |view, _, _, cx| view.open_url(url.clone(), cx))),
                );
        }
        let auto_checked = self.config.auto_check_update;
        let auto_view = cx.entity().downgrade();
        let mut card = kit::card(cx)
            .child(kit::heading(t!(
                "settings.components.verge.advanced.fields.checkUpdates"
            )))
            .child(
                kit::setting_row(
                    t!("settings.modals.misc.fields.autoCheckUpdate"),
                    Some(
                        format!(
                            "{}: v{VERSION}",
                            t!("settings.components.verge.advanced.fields.vergeVersion")
                        )
                        .into(),
                    ),
                    self.auto_update_job.busy(),
                    move |disabled| {
                        Switch::new("auto-check-update")
                            .small()
                            .checked(auto_checked)
                            .disabled(disabled)
                            .on_change(move |checked: &bool, _, cx| {
                                let _ = auto_view.update(cx, |view, cx| view.set_auto_update(*checked, cx));
                            })
                    },
                    cx,
                )
                .border_b_1()
                .border_color(cx.theme().border),
            )
            .child(actions);
        if let AppUpdateStatus::Downloading { version, progress } = &self.app_update {
            card = card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .rounded(px(style::RADIUS_MD))
                    .bg(cx.theme().muted)
                    .child(format!("v{version}"))
                    .child(progress_block("update-progress", *progress, cx))
                    .when(!progress.installing, |d| {
                        d.child(
                            kit::row().justify_end().child(
                                kit::button("update-cancel", t!("shared.actions.cancel"))
                                    .when(self.update_cancelling, kit::loading_button)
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
            t!("settings.components.verge.advanced.fields.renderer"),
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
                    t!("settings.components.verge.advanced.fields.driver"),
                    driver,
                    cx,
                ));
            }
            if gpu.is_software_emulated {
                card = card.child(
                    div()
                        .text_color(cx.theme().warning)
                        .child(t!("settings.components.verge.advanced.fields.softwareRendering")),
                );
            }
        }
        let actions = kit::row()
            .justify_end()
            .child(
                kit::button("copy-graphics", t!("shared.actions.copy")).on_click(cx.listener(|view, _, window, cx| {
                    view.copy(
                        graphics_info(window),
                        t!("shared.feedback.notifications.common.copySuccess"),
                        cx,
                    )
                })),
            );
        #[cfg(debug_assertions)]
        let actions = actions.child(
            kit::button("gpui-inspector", "GPUI Inspector")
                .ghost()
                .on_click(cx.listener(|_, _, window, cx| window.toggle_inspector(cx))),
        );
        card.child(info_row(
            t!("settings.components.verge.advanced.fields.displayScale"),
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
                    .child(kit::heading(t!("home.components.systemInfo.title")))
                    .child(
                        kit::row()
                            .child(
                                kit::button(
                                    "diag-toggle",
                                    if self.show_diagnostics {
                                        t!("shared.actions.hideDetails")
                                    } else {
                                        t!("shared.actions.showDetails")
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
                                    t!("settings.components.verge.advanced.fields.exportDiagnostics"),
                                )
                                .disabled(diagnostics.diagnostic_text.is_empty())
                                .on_click(cx.listener(|view, _, window, cx| {
                                    let text =
                                        format!("{}\n{}", view.diagnostics.diagnostic_text, graphics_info(window));
                                    view.copy(text, t!("shared.feedback.notifications.common.copySuccess"), cx);
                                })),
                            ),
                    ),
            )
            .child(info_row(
                t!("home.components.clashInfo.fields.uptime"),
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
                    .map(|(key, value)| info_row(key.clone().into(), value.clone(), cx)),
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
                    .disabled(self.lifecycle_job.busy())
                    .on_click(cx.listener(|view, _, _, cx| view.request(PendingConfirmation::RestartApp, cx))),
            )
    }

    fn confirmation(&self, pending: PendingConfirmation, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (title, message, danger) = match pending {
            PendingConfirmation::Service(op) => {
                let message = match op {
                    ServiceOperation::Uninstall => SharedString::from(
                        "The core will continue in user mode (Sidecar). TUN mode requires the service or administrator privileges.",
                    ),
                    ServiceOperation::ContinueWithSidecar => {
                        t!("layout.components.serviceMigration.unavailableMessage")
                    }
                    _ => {
                        SharedString::from("This changes the system service and may ask for administrator permission.")
                    }
                };
                (service_label(op), message, op.is_destructive())
            }
            PendingConfirmation::DownloadCore(variant) => (
                t!("settings.modals.clashCore.download.title"),
                format::template(
                    &t!("settings.modals.clashCore.download.message"),
                    &[("{{name}}", variant.display_name())],
                )
                .into(),
                false,
            ),
            PendingConfirmation::RestartApp => (
                SharedString::from("Restart app"),
                SharedString::from("Clash Phoenix will close and start again."),
                false,
            ),
        };
        let ok_label = match pending {
            PendingConfirmation::DownloadCore(_) => t!("settings.modals.clashCore.download.confirm"),
            _ => t!("shared.actions.confirm"),
        };
        let view = cx.entity().downgrade();
        kit::confirm_dialog(
            Modal {
                id: "core-confirm",
                focus: &self.confirm_focus,
                title,
                width: 420.,
                busy: self.lifecycle_job.busy(),
            },
            div().child(message),
            ok_label,
            danger,
            move |command, _window, cx| {
                let _ = view.update(cx, |view, cx| match command {
                    ModalAction::Cancel => view.cancel_confirmation(cx),
                    ModalAction::Confirm => view.confirm(cx),
                });
            },
            window,
            cx,
        )
    }
}

fn info_row(label: SharedString, value: String, cx: &Context<CoreSettings>) -> Div {
    kit::row()
        .justify_between()
        .gap_4()
        .text_size(px(style::TEXT_SM))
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
                .child(div().child(t!("layout.components.sysproxyPrivilege.tunMessage")))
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
                        d.child(kit::banner(Tone::Error, None, err, None, cx))
                    })
                    .child(section),
            );
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .text_size(px(style::TEXT_MD))
            .text_color(cx.theme().foreground)
            .child(content)
            .when_some(self.pending, |d, pending| {
                d.child(self.confirmation(pending, window, cx))
            })
    }
}
