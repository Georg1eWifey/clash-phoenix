use super::{CoreManager, RunningMode};
use crate::config::{
    Config, IVerge,
    runtime::RuntimeSnapshot,
    snapshot::capture_config_files,
    transaction::{ConfigTransaction, TransactionEnv},
};
use crate::core::handle::Handle;
use crate::core::manager::CLASH_LOGGER;
use crate::core::proxy_control::{self, SysproxyFailure};
use crate::core::runstate::{PendingAction, RUN_STATE, RunState, ServiceHealth};
use anyhow::Result;
use phoenix_logging::{Type, logging};
use phoenix_task::draft::Draft;
use std::time::Instant;
use tristr::alias::String;

#[cfg(any(target_os = "windows", test))]
const fn should_wait_for_service(tun_enabled: bool, service_ready: bool, is_admin: bool) -> bool {
    tun_enabled && !service_ready && !is_admin
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StartupDecision {
    Service,
    Sidecar,
    Wait,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProxyStopIntent {
    Clear,
    HandOverToService,
}

const fn proxy_stop_intent(is_macos: bool, running_mode: RunningMode, decision: StartupDecision) -> ProxyStopIntent {
    match (is_macos, running_mode, decision) {
        (true, RunningMode::Sidecar, StartupDecision::Service) => ProxyStopIntent::HandOverToService,
        _ => ProxyStopIntent::Clear,
    }
}

const fn startup_decision(state: &RunState, service_required: bool) -> StartupDecision {
    match state.deciding_health() {
        Some(ServiceHealth::Ready) => StartupDecision::Service,
        Some(ServiceHealth::NotInstalled) if !service_required => StartupDecision::Sidecar,
        None if state.pending.is_none() => StartupDecision::Sidecar,
        _ => StartupDecision::Wait,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ProxyRestoreExpectation {
    mode: RunningMode,
    core_readiness_generation: u64,
    service_owner_generation: Option<u64>,
}

impl ProxyRestoreExpectation {
    const fn capture(
        mode: RunningMode,
        core_readiness_generation: Option<u64>,
        service_owner_generation: u64,
    ) -> Option<Self> {
        let Some(core_readiness_generation) = core_readiness_generation else {
            return None;
        };
        match mode {
            RunningMode::Service => Some(Self {
                mode,
                core_readiness_generation,
                service_owner_generation: Some(service_owner_generation),
            }),
            RunningMode::Sidecar => Some(Self {
                mode,
                core_readiness_generation,
                service_owner_generation: None,
            }),
            RunningMode::NotRunning => None,
        }
    }

    fn is_valid(
        self,
        current_mode: &RunningMode,
        current_core_readiness_generation: Option<u64>,
        current_service_owner_generation: u64,
    ) -> bool {
        self.mode == *current_mode
            && Some(self.core_readiness_generation) == current_core_readiness_generation
            && self
                .service_owner_generation
                .is_none_or(|expected| expected == current_service_owner_generation)
    }
}

async fn run_controlled_stop_transition(
    is_macos: bool,
    running_mode: RunningMode,
    proxy_intent: ProxyStopIntent,
    stop_guard: impl AsyncFnOnce() -> bool,
    clear_proxy: impl AsyncFnOnce() -> Result<()>,
    stop_core: impl AsyncFnOnce() -> Result<()>,
) -> Result<()> {
    match (running_mode, proxy_intent) {
        (RunningMode::NotRunning, _) => {}
        // A guard that will not stop must not block the core from stopping.
        (RunningMode::Sidecar, ProxyStopIntent::HandOverToService) => warn_if_guard_lingers(stop_guard().await),
        (RunningMode::Service, _) if is_macos => warn_if_guard_lingers(stop_guard().await),
        (RunningMode::Service | RunningMode::Sidecar, _) => clear_proxy().await?,
    }
    stop_core().await
}

fn warn_if_guard_lingers(stopped: bool) {
    if !stopped {
        logging!(
            warn,
            Type::Core,
            "the system proxy guard did not stop in time; stopping the core anyway"
        );
    }
}

async fn run_core_start_transition(
    start_core: impl AsyncFnOnce() -> Result<()>,
    core_is_ready: impl FnOnce() -> bool,
    apply_proxy: impl AsyncFnOnce() -> Result<()>,
) -> Result<()> {
    start_core().await?;
    if core_is_ready() {
        apply_proxy().await?;
    }
    Ok(())
}

async fn run_ready_core_start_transition(
    start_core: impl AsyncFnOnce() -> Result<()>,
    core_is_ready: impl FnOnce() -> bool,
    apply_proxy: impl AsyncFnOnce() -> Result<()>,
) -> Result<()> {
    start_core().await?;
    if !core_is_ready() {
        anyhow::bail!("core did not become ready after start");
    }
    apply_proxy().await
}

#[cfg(any(target_os = "windows", test))]
async fn run_service_start_with_sidecar_fallback(
    start_service: impl AsyncFnOnce() -> Result<()>,
    confirm_idle: impl AsyncFnOnce() -> Result<()>,
    start_sidecar: impl AsyncFnOnce(anyhow::Error) -> Result<()>,
    record_unavailable: impl FnOnce(std::string::String),
) -> Result<()> {
    let Err(error) = start_service().await else {
        return Ok(());
    };
    // Another client's core is no service fault: a Sidecar would clash with it and a repair stop it.
    if error.is::<crate::core::service::SharedCoreInUse>() {
        return Err(error);
    }
    let refusal = error.downcast_ref::<crate::core::service::ServiceStartRefusal>();
    let location_refused = refusal.is_some_and(|refusal| {
        refusal.code == clash_verge_service_ipc::ServiceErrorCode::InvalidInstallLocation as u16
    });
    if refusal.is_some() && !location_refused {
        return Err(error);
    }
    // A lost start response can hide a running core; the shared check must resolve occupancy.
    if let Err(probe_error) = confirm_idle().await {
        let error = error.context(format!("Sidecar fallback was not safe: {probe_error:#}"));
        record_unavailable(format!("{error:#}"));
        return Err(error);
    }
    logging!(
        warn,
        Type::Core,
        "Service could not start the core; falling back to Sidecar: {error:#}"
    );
    let reason = format!("{error:#}");
    start_sidecar(error)
        .await
        .map_err(|error| error.context(format!("Sidecar fallback failed after Service failure: {reason}")))
}

async fn run_sidecar_termination_transition(
    clear_proxy: impl AsyncFnOnce() -> Result<()>,
    terminate_sidecar: impl AsyncFnOnce() -> Result<()>,
) -> Result<()> {
    clear_proxy().await?;
    terminate_sidecar().await
}

async fn run_service_config_replacement_transition(
    is_macos: bool,
    stop_guard: impl AsyncFnOnce() -> bool,
    clear_proxy: impl AsyncFnOnce() -> Result<()>,
    stop_core: impl AsyncFnOnce() -> Result<()>,
    start_core: impl AsyncFnOnce() -> Result<()>,
    core_is_ready: impl FnOnce() -> bool,
    restore_proxy: impl AsyncFnOnce() -> Result<()>,
) -> Result<()> {
    run_controlled_stop_transition(
        is_macos,
        RunningMode::Service,
        ProxyStopIntent::Clear,
        stop_guard,
        clear_proxy,
        stop_core,
    )
    .await?;
    run_ready_core_start_transition(start_core, core_is_ready, restore_proxy).await
}

async fn run_core_replacement_transition(
    stop_core: impl AsyncFnOnce() -> Result<()>,
    start_core: impl AsyncFnOnce() -> Result<()>,
    restore_proxy: impl AsyncFnOnce() -> Result<()>,
) -> Result<()> {
    stop_core().await?;
    start_core().await?;
    restore_proxy().await
}

/// The core change itself worked. Only a step after it, which restores the system proxy, failed.
#[derive(Debug)]
struct CoreChanged(String);

impl std::fmt::Display for CoreChanged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the core was switched to {}, but the system proxy could not be restored",
            self.0
        )
    }
}

/// Commits the core choice only once that core serves, and recovers from the committed one otherwise.
async fn run_core_change_transition<E: TransactionEnv>(
    transaction: ConfigTransaction<'_, E>,
    verge: &Draft<IVerge>,
    clash_core: &String,
    persist: impl AsyncFnOnce() -> Result<()>,
    restart: impl AsyncFnOnce() -> Result<()>,
    recover: impl AsyncFnOnce() -> Result<()>,
) -> Result<()> {
    verge.edit_draft(|draft| draft.clash_core = Some(clash_core.to_owned()));
    // The staged core checks the runtime itself.
    transaction.render(None).await?;
    if let Err(rejected) = transaction.check().await? {
        anyhow::bail!("{rejected}");
    }
    persist().await?;
    match transaction.activate(restart()).await {
        Err(error) if !transaction.runtime_was_applied() => Err(transaction.fail(error, recover).await),
        // An error now is about a later step, such as the system proxy. The new core serves, so the
        // choice stands, and the caller still learns about the failure.
        result => {
            transaction.commit();
            result.map_err(|error| error.context(CoreChanged(clash_core.to_owned())))
        }
    }
}

async fn run_uninstall_transition(
    uninstall: impl AsyncFnOnce() -> Result<()>,
    prepare_sidecar: impl AsyncFnOnce() -> Result<()>,
    start_sidecar: impl AsyncFnOnce() -> Result<()>,
) -> Result<()> {
    uninstall().await?;
    prepare_sidecar().await?;
    start_sidecar().await
}

fn report_sidecar_failure(error: anyhow::Error, service_rejection: Option<&str>) -> anyhow::Error {
    let error = match service_rejection {
        Some(reason) => error.context(format!("Service core rejected: {reason}; Sidecar fallback failed")),
        None => error,
    };
    // Proxy failures have their own pending state and recovery dialog.
    if SysproxyFailure::from_chain(&error).is_none() {
        crate::core::notification::record_sidecar_failure(format!("{error:#}").into());
    }
    error
}

impl CoreManager {
    async fn rollback_failed_start(&self) {
        proxy_control::stop_guard().await;
        self.core_stopped();
    }

    pub async fn start_core(&self) -> Result<()> {
        let _config_update = self.claim_update()?;
        self.start_core_during_config_update().await
    }

    pub(crate) async fn start_core_during_config_update(&self) -> Result<()> {
        let _life = self.lifecycle_lock.lock().await;
        run_core_start_transition(
            || self.start_core_inner(),
            || {
                !matches!(*self.get_running_mode(), RunningMode::NotRunning)
                    && self.current_core_readiness_generation().is_some()
            },
            || self.apply_proxy_after_start(),
        )
        .await
    }

    #[tracing::instrument(skip_all, level = "info", fields(status = tracing::field::Empty, tun_disabled = false, readiness_generation = tracing::field::Empty))]
    pub async fn continue_with_sidecar(&self, service_rejection: Option<&str>) -> Result<()> {
        let _config_update = self
            .claim_update()
            .map_err(|busy| report_sidecar_failure(busy.into(), service_rejection))?;
        // Lock order is config then lifecycle. disable_tun_and_persist commits the shared Verge
        // draft without claiming it, so without this it can commit another transaction's staged patch.
        let config_write = Config::lock_config_write().await;
        let _life = self.lifecycle_lock.lock().await;
        // Record failures before releasing the lifecycle lock, including preparation and rollback errors.
        let result = async {
            let state = RUN_STATE.settled().await;
            tracing::Span::current().record("status", state.describe_service());
            let mode = state.mode;
            if !state.sidecar_may_continue() {
                anyhow::bail!(
                    "Sidecar continuation is not allowed from {mode:?} / {}",
                    state.describe_service()
                );
            }
            #[cfg(target_os = "windows")]
            if matches!(mode, RunningMode::NotRunning) {
                clash_verge_service_ipc::execution::check_sidecar_available()
                    .await
                    .map_err(super::state::explain_core_occupancy)?;
            }
            if !state.sidecar_allowed {
                RUN_STATE.allow_sidecar_for_session()?;
            }
            // Settling on Sidecar is what makes the verdict final, so ask only once it is recorded.
            // Elevation alone carries TUN on Sidecar; a Sidecar that cannot must write it off.
            let prepared = async {
                let tun_enabled = Config::verge().await.latest_arc().enable_tun_mode.unwrap_or(false);
                if RUN_STATE.state().tun_should_be_disabled(tun_enabled) {
                    tracing::Span::current().record("tun_disabled", true);
                    Config::disable_tun_and_persist().await?;
                }
                Config::generate().await
            }
            .await;
            drop(config_write);
            if let Err(error) = prepared {
                RUN_STATE.withdraw_sidecar_allowance();
                return Err(error);
            }
            // Drop the guard last so an earlier failure cannot leave a running Sidecar unguarded.
            proxy_control::stop_guard().await;
            let result = async {
                self.start_core_inner().await?;
                if !matches!(*self.get_running_mode(), RunningMode::Sidecar)
                    || self.current_core_readiness_generation().is_none()
                {
                    anyhow::bail!("Sidecar did not become ready");
                }
                // A Sidecar that was already running never loaded this generation.
                if matches!(mode, RunningMode::NotRunning) {
                    Config::runtime().await.apply();
                }
                tracing::Span::current().record("readiness_generation", self.current_core_readiness_generation());
                self.apply_proxy_after_start().await
            }
            .await;
            if let Err(error) = result {
                // Revoke only the failed Sidecar allowance; its startup says nothing about Service health.
                RUN_STATE.withdraw_sidecar_allowance();
                if let Err(cleanup_error) = self.rollback_failed_sidecar_transition().await {
                    return Err(proxy_control::rollback_failure(error, cleanup_error)
                        .context("failed to clear the proxy before rolling back"));
                }
                return Err(error);
            }
            Ok(())
        }
        .await;
        result.map_err(|error| report_sidecar_failure(error, service_rejection))
    }

    #[tracing::instrument(skip_all, level = "info", fields(readiness_generation = tracing::field::Empty))]
    pub async fn uninstall_service_and_start_sidecar(&self) -> Result<()> {
        let _config_update = self.claim_update()?;
        // Lock order is config then lifecycle, for the unclaimed draft write below.
        let _config_write = Config::lock_config_write().await;
        let _life = self.lifecycle_lock.lock().await;

        crate::core::service::ensure_uninstall_allowed().await?;
        self.controlled_stop_core_inner().await?;

        let result = run_uninstall_transition(
            || crate::core::service::change_service(PendingAction::Uninstall),
            async || {
                // Must be asked after the uninstall: until then the Service still makes TUN capable.
                let tun_enabled = Config::verge().await.latest_arc().enable_tun_mode.unwrap_or(false);
                if RUN_STATE.state().tun_should_be_disabled(tun_enabled) {
                    Config::disable_tun_and_persist().await?;
                }
                Config::generate().await
            },
            async || {
                self.start_core_inner().await?;
                if !matches!(*self.get_running_mode(), RunningMode::Sidecar)
                    || self.current_core_readiness_generation().is_none()
                {
                    anyhow::bail!("Sidecar did not become ready after service uninstall");
                }
                Config::runtime().await.apply();
                tracing::Span::current().record("readiness_generation", self.current_core_readiness_generation());
                self.apply_proxy_after_start().await
            },
        )
        .await;

        if let Err(error) = result {
            if let Err(cleanup_error) = self.rollback_failed_sidecar_transition().await {
                return Err(proxy_control::rollback_failure(error, cleanup_error)
                    .context("failed to clear the proxy before rolling back"));
            }
            return Err(error);
        }
        Ok(())
    }

    async fn rollback_failed_sidecar_transition(&self) -> Result<()> {
        if matches!(*self.get_running_mode(), RunningMode::Sidecar) {
            self.stop_sidecar_after_proxy_clear().await?;
        }
        self.rollback_failed_start().await;
        Ok(())
    }

    async fn stop_sidecar_after_proxy_clear(&self) -> Result<()> {
        let result =
            run_sidecar_termination_transition(proxy_control::clear, || self.stop_core_by_sidecar_unprepared()).await;
        #[cfg(target_os = "macos")]
        if matches!(*self.get_running_mode(), RunningMode::NotRunning) {
            crate::utils::resolve::dns::sync_public_dns().await;
        }
        result
    }

    pub(super) async fn replace_service_core_with_config(&self, runtime: &RuntimeSnapshot) -> Result<()> {
        run_service_config_replacement_transition(
            cfg!(target_os = "macos"),
            proxy_control::stop_guard,
            proxy_control::clear,
            || self.stop_core_unprepared_inner(),
            || self.start_core_by_service_with_config(runtime),
            || {
                matches!(*self.get_running_mode(), RunningMode::Service)
                    && self.current_core_readiness_generation().is_some()
            },
            || self.apply_proxy_after_start(),
        )
        .await
    }

    #[tracing::instrument(skip_all, level = "info", fields(mode = ?*self.get_running_mode(), readiness_generation = self.current_core_readiness_generation(), owner_generation = crate::core::service::owner_monitor_generation()))]
    pub(crate) async fn apply_proxy_after_start(&self) -> Result<()> {
        let expectation = ProxyRestoreExpectation::capture(
            *self.get_running_mode(),
            self.current_core_readiness_generation(),
            crate::core::service::owner_monitor_generation(),
        )
        .ok_or_else(|| {
            anyhow::anyhow!("cannot apply system proxy before core readiness").context(SysproxyFailure::CoreNotReady)
        })?;
        #[cfg(target_os = "macos")]
        crate::utils::resolve::dns::sync_public_dns().await;
        // Only automatic restores can wait for the watcher; explicit requests must report failure.
        #[cfg(target_os = "macos")]
        let defer_until_network = crate::core::network_watch::is_armed()
            && crate::core::notification::what_was_asked()
                == crate::core::notification::FailedOperation::SystemProxyRestore;
        #[cfg(target_os = "macos")]
        if defer_until_network
            && Config::verge()
                .await
                .latest_arc()
                .enable_system_proxy
                .unwrap_or_default()
            && !proxy_control::has_network_service().await
        {
            logging!(
                info,
                Type::Core,
                "no network service yet; the system proxy is applied once one appears"
            );
            return Ok(());
        }
        #[cfg(not(target_os = "macos"))]
        proxy_control::apply().await?;
        #[cfg(target_os = "macos")]
        if let Err(error) = proxy_control::apply().await {
            if defer_until_network && proxy_control::is_missing_network_service_failure(&error) {
                logging!(
                    debug,
                    Type::Core,
                    "network service disappeared; the system proxy waits for its return"
                );
                return Ok(());
            }
            return Err(error);
        }
        if !expectation.is_valid(
            self.get_running_mode().as_ref(),
            self.current_core_readiness_generation(),
            crate::core::service::owner_monitor_generation(),
        ) {
            let clear_result = proxy_control::clear().await;
            proxy_control::stop_guard().await;
            clear_result?;
            return Err(anyhow::anyhow!("core readiness changed while applying system proxy")
                .context(SysproxyFailure::CoreNotReady));
        }
        proxy_control::refresh_guard().await?;
        if !expectation.is_valid(
            self.get_running_mode().as_ref(),
            self.current_core_readiness_generation(),
            crate::core::service::owner_monitor_generation(),
        ) {
            let clear_result = proxy_control::clear().await;
            proxy_control::stop_guard().await;
            clear_result?;
            return Err(
                anyhow::anyhow!("core readiness changed while refreshing the system proxy guard")
                    .context(SysproxyFailure::CoreNotReady),
            );
        }
        // tell the window when a background apply lands
        Handle::refresh_verge();
        crate::core::notification::retire_sidecar_failure();
        Ok(())
    }

    #[tracing::instrument(skip_all, level = "info", fields(decision = tracing::field::Empty))]
    async fn start_core_inner(&self) -> Result<()> {
        if Handle::global().is_exiting() {
            return Ok(());
        }

        if !matches!(*self.get_running_mode(), RunningMode::NotRunning) {
            logging!(
                debug,
                Type::Core,
                "start_core called while a core is running; treated as no-op"
            );
            return Ok(());
        }

        let startup = self.prepare_startup().await;
        tracing::Span::current().record("decision", tracing::field::debug(&startup));
        if matches!(startup, StartupDecision::Wait) {
            self.rollback_failed_start().await;
            #[cfg(target_os = "macos")]
            crate::utils::resolve::dns::sync_public_dns().await;
            #[cfg(target_os = "windows")]
            self.try_sidecar_after_service_unavailable().await?;
            return Ok(());
        }
        if Handle::global().is_exiting() {
            self.core_stopped();
            return Ok(());
        }

        let result = match startup {
            StartupDecision::Service => {
                #[cfg(target_os = "windows")]
                {
                    run_service_start_with_sidecar_fallback(
                        || self.start_core_by_service(),
                        async || {
                            clash_verge_service_ipc::execution::check_sidecar_available()
                                .await
                                .map_err(super::state::explain_core_occupancy)
                        },
                        |error| self.start_sidecar_after_service_failure(error),
                        |reason| RUN_STATE.observe(ServiceHealth::Unavailable(reason)),
                    )
                    .await
                }
                #[cfg(not(target_os = "windows"))]
                self.start_core_by_service().await
            }
            StartupDecision::Sidecar => self.start_core_by_sidecar().await,
            StartupDecision::Wait => Ok(()),
        };

        // A failed start must not leave a locally reported running mode.
        if result.is_err() {
            self.rollback_failed_start().await;
            #[cfg(target_os = "macos")]
            crate::utils::resolve::dns::sync_public_dns().await;
            return result;
        }

        result
    }

    #[cfg(target_os = "windows")]
    async fn try_sidecar_after_service_unavailable(&self) -> Result<()> {
        let state = RUN_STATE.state();
        if state.pending.is_some() || state.op_in_flight || Handle::global().is_exiting() {
            return Ok(());
        }
        let reason = match state.health {
            ServiceHealth::Unavailable(reason) => reason,
            ServiceHealth::VersionMismatch => "registered service is unavailable or incompatible".to_owned(),
            _ => return Ok(()),
        };
        if let Err(error) = clash_verge_service_ipc::execution::check_sidecar_available()
            .await
            .map_err(super::state::explain_core_occupancy)
        {
            logging!(
                warn,
                Type::Core,
                "Service unavailable ({reason}); Sidecar fallback withheld: {error:#}"
            );
            return Ok(());
        }
        self.start_sidecar_after_service_failure(anyhow::anyhow!(reason)).await
    }

    #[cfg(target_os = "windows")]
    async fn start_sidecar_after_service_failure(&self, error: anyhow::Error) -> Result<()> {
        if Handle::global().is_exiting() {
            return Err(error.context("application exited before Sidecar fallback"));
        }
        let reason = format!("{error:#}");
        RUN_STATE.allow_sidecar_after_service_refusal(reason.clone())?;
        logging!(warn, Type::Core, "Starting Sidecar with Service unavailable: {reason}");
        let result = self.start_core_by_sidecar().await;
        if result.is_err() {
            RUN_STATE.withdraw_sidecar_allowance();
            self.rollback_failed_start().await;
        } else {
            crate::core::service::notify_service_fallback(&reason);
        }
        result.map_err(|error| error.context(format!("Service failure before Sidecar startup: {reason}")))
    }

    #[tracing::instrument(skip_all, level = "info", fields(mode = ?*self.get_running_mode()))]
    pub async fn stop_core(&self) -> Result<()> {
        let _life = self.lifecycle_lock.lock().await;
        self.controlled_stop_core_inner().await
    }

    pub(crate) async fn controlled_stop_core_inner(&self) -> Result<()> {
        self.controlled_stop_core_with_intent(ProxyStopIntent::Clear).await
    }

    async fn controlled_stop_core_with_intent(&self, proxy_intent: ProxyStopIntent) -> Result<()> {
        let running_mode = *self.get_running_mode();
        run_controlled_stop_transition(
            cfg!(target_os = "macos"),
            running_mode,
            proxy_intent,
            proxy_control::stop_guard,
            proxy_control::clear,
            || self.stop_core_unprepared_inner(),
        )
        .await
    }

    async fn proxy_stop_intent(&self) -> ProxyStopIntent {
        let running_mode = *self.get_running_mode();
        if !cfg!(target_os = "macos") || !matches!(running_mode, RunningMode::Sidecar) {
            return ProxyStopIntent::Clear;
        }
        proxy_stop_intent(cfg!(target_os = "macos"), running_mode, self.prepare_startup().await)
    }

    async fn stop_core_unprepared_inner(&self) -> Result<()> {
        CLASH_LOGGER.clear_logs();
        let result = match *self.get_running_mode() {
            RunningMode::Service => self.stop_core_by_service().await,
            RunningMode::Sidecar => self.stop_core_by_sidecar_unprepared().await,
            RunningMode::NotRunning => Ok(()),
        };
        // A Sidecar whose exit wait failed is already marked stopped; a core still running keeps its DNS.
        #[cfg(target_os = "macos")]
        if matches!(*self.get_running_mode(), RunningMode::NotRunning) {
            crate::utils::resolve::dns::sync_public_dns().await;
        }
        result
    }

    #[tracing::instrument(skip_all, level = "info")]
    pub async fn restart_core(&self) -> Result<()> {
        let _config_update = self.claim_update()?;
        self.restart_core_during_config_update().await
    }

    pub(crate) async fn restart_core_during_config_update(&self) -> Result<()> {
        let _life = self.lifecycle_lock.lock().await;
        let proxy_intent = self.proxy_stop_intent().await;
        run_core_replacement_transition(
            || self.controlled_stop_core_with_intent(proxy_intent),
            async || {
                self.start_core_inner().await?;
                if matches!(*self.get_running_mode(), RunningMode::NotRunning)
                    || self.current_core_readiness_generation().is_none()
                {
                    anyhow::bail!("core did not become ready after restart");
                }
                Ok(())
            },
            || self.apply_proxy_after_start(),
        )
        .await
    }

    /// Whether an error of [`Self::change_core`] left the new core selected and running.
    pub fn core_was_changed(error: &anyhow::Error) -> bool {
        error.is::<CoreChanged>()
    }

    #[tracing::instrument(skip_all, level = "info", fields(core = %clash_core))]
    pub async fn change_core(&self, clash_core: &String) -> Result<()> {
        if !IVerge::VALID_CLASH_CORES.contains(&clash_core.as_str()) {
            anyhow::bail!("invalid clash core: {clash_core}");
        }
        let core_path = crate::utils::dirs::clash_core_path(clash_core)?;
        if !core_path.is_file() {
            anyhow::bail!("clash core {clash_core} is not installed");
        }
        // The Service only runs approved copies, which a freshly downloaded core does not have yet.
        if clash_core != IVerge::BUNDLED_CLASH_CORE
            && RUN_STATE.settled().await.deciding_health() == Some(&ServiceHealth::Ready)
        {
            crate::core::service::ensure_approved_core(&core_path).await?;
        }

        let config_write = Config::lock_config_write().await;
        let update = self.claim_config_update(&config_write)?;
        let was_running = !matches!(*self.get_running_mode(), RunningMode::NotRunning);
        let verge = Config::verge().await;
        let runtime = Config::runtime().await;
        if Handle::global().is_exiting() {
            anyhow::bail!("application is exiting");
        }
        self.set_last_update(Instant::now());
        let mut transaction = ConfigTransaction::begin(&runtime, vec![&verge])?;
        transaction.restore_on_failure(capture_config_files().await?);
        let result = Box::pin(run_core_change_transition(
            transaction,
            &verge,
            clash_core,
            async || verge.latest_arc().save_file().await,
            || self.restart_core_during_config_update(),
            async || {
                if was_running && self.current_core_readiness_generation().is_none() {
                    self.restart_core_during_config_update().await?;
                }
                Ok(())
            },
        ))
        .await;
        drop(update);
        drop(config_write);
        Handle::refresh_verge();
        Handle::refresh_clash();
        result
    }

    async fn prepare_startup(&self) -> StartupDecision {
        #[cfg(target_os = "windows")]
        self.wait_for_service_if_needed().await;

        let service_required = Config::verge().await.latest_arc().enable_tun_mode.unwrap_or(false);
        if service_required
            && RUN_STATE.settled().await.deciding_health() == Some(&ServiceHealth::NotInstalled)
            && RUN_STATE.require_install_for_session().is_err()
        {
            return StartupDecision::Wait;
        }
        startup_decision(&RUN_STATE.settled().await, service_required)
    }

    #[cfg(target_os = "windows")]
    async fn wait_for_service_if_needed(&self) {
        use crate::constants::timing;

        let tun_enabled = Config::verge().await.latest_arc().enable_tun_mode.unwrap_or(false);
        let service_ready = RUN_STATE.settled().await.deciding_health() == Some(&ServiceHealth::Ready);
        let state = RUN_STATE.state();
        let is_admin = state.is_admin;

        if !should_wait_for_service(tun_enabled, service_ready, is_admin) {
            if tun_enabled && !service_ready && is_admin {
                logging!(
                    info,
                    Type::Core,
                    "service unavailable while app is elevated; starting sidecar immediately"
                );
            }
            return;
        }

        // Waiting cannot bring up a service nothing will start.
        if state.service_usable()
            || matches!(&state.health, ServiceHealth::Unavailable(reason)
                if crate::core::service::is_not_auto_started(reason))
        {
            return;
        }

        // Failing to become ready is not fatal here: the caller falls back to Sidecar, and a
        // transient transport failure must not overwrite the last confirmed install state.
        let attempts = (timing::SERVICE_WAIT_MAX.as_millis() / timing::SERVICE_WAIT_INTERVAL.as_millis()) as usize;
        let wait = RUN_STATE.await_ready(attempts, timing::SERVICE_WAIT_INTERVAL);
        let _ = tokio::time::timeout(timing::SERVICE_WAIT_MAX, wait).await;
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CoreManager, ProxyRestoreExpectation, ProxyStopIntent, StartupDecision, run_controlled_stop_transition,
        run_core_change_transition, run_core_replacement_transition, run_core_start_transition,
        run_ready_core_start_transition, run_service_config_replacement_transition, run_sidecar_termination_transition,
        run_uninstall_transition, should_wait_for_service, startup_decision,
    };
    use crate::core::{
        manager::RunningMode,
        runstate::{PendingAction, RunState, ServiceHealth},
    };
    use parking_lot::Mutex;
    use std::{
        future,
        sync::{
            Arc,
            atomic::{AtomicBool, AtomicU64, Ordering},
        },
        task::Poll,
    };
    use tokio::sync::{Barrier, Mutex as AsyncMutex};

    struct FakeGuardCoordinator {
        generation: AtomicU64,
        operation_lock: AsyncMutex<()>,
    }

    impl FakeGuardCoordinator {
        const fn new() -> Self {
            Self {
                generation: AtomicU64::new(1),
                operation_lock: AsyncMutex::const_new(()),
            }
        }

        async fn run_guard_request(&self, captured_generation: u64, calls: &Mutex<Vec<&'static str>>) -> bool {
            let _operation = self.operation_lock.lock().await;
            if self.generation.load(Ordering::Acquire) != captured_generation {
                return false;
            }
            calls.lock().push("guard-reapply");
            true
        }

        async fn stop_guard(&self, calls: &Mutex<Vec<&'static str>>) -> bool {
            self.generation.fetch_add(1, Ordering::AcqRel);
            let _operation = self.operation_lock.lock().await;
            calls.lock().push("guard-stopped");
            true
        }
    }

    fn transition_step(
        calls: &Arc<Mutex<Vec<&'static str>>>,
        step: &'static str,
        fail_at: Option<&'static str>,
    ) -> future::Ready<anyhow::Result<()>> {
        calls.lock().push(step);
        future::ready(if fail_at == Some(step) {
            Err(anyhow::anyhow!("{step} failed"))
        } else {
            Ok(())
        })
    }

    #[tokio::test]
    async fn uninstall_transition_is_ordered_and_short_circuits_at_every_failure() {
        let steps = ["uninstall", "prepare-sidecar", "start-sidecar"];

        for fail_at in std::iter::once(None).chain(steps.map(Some)) {
            let calls = Arc::new(Mutex::new(Vec::new()));
            let result = run_uninstall_transition(
                || transition_step(&calls, steps[0], fail_at),
                || transition_step(&calls, steps[1], fail_at),
                || transition_step(&calls, steps[2], fail_at),
            )
            .await;

            let expected_len = fail_at
                .and_then(|failed| steps.iter().position(|step| *step == failed).map(|index| index + 1))
                .unwrap_or(steps.len());
            assert_eq!(&*calls.lock(), &steps[..expected_len]);
            assert_eq!(result.is_err(), fail_at.is_some());
        }
    }

    #[test]
    fn only_a_macos_sidecar_on_its_way_to_the_service_leaves_the_proxy_alone() {
        use super::proxy_stop_intent;

        assert_eq!(
            proxy_stop_intent(true, RunningMode::Sidecar, StartupDecision::Service),
            ProxyStopIntent::HandOverToService
        );

        for (is_macos, mode, decision) in [
            (true, RunningMode::Sidecar, StartupDecision::Sidecar),
            (true, RunningMode::Sidecar, StartupDecision::Wait),
            (true, RunningMode::Service, StartupDecision::Service),
            (true, RunningMode::NotRunning, StartupDecision::Service),
            (false, RunningMode::Sidecar, StartupDecision::Service),
        ] {
            assert_eq!(
                proxy_stop_intent(is_macos, mode, decision),
                ProxyStopIntent::Clear,
                "{is_macos} {mode:?} {decision:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_sidecar_handed_to_the_service_stops_its_guard_and_leaves_the_proxy_alone() {
        let calls = Arc::new(Mutex::new(Vec::new()));

        let result = run_controlled_stop_transition(
            true,
            RunningMode::Sidecar,
            ProxyStopIntent::HandOverToService,
            || {
                calls.lock().push("guard-stopped");
                future::ready(true)
            },
            || transition_step(&calls, "unexpected-proxy-clear", None),
            || transition_step(&calls, "core_stop", None),
        )
        .await;

        assert!(result.is_ok());
        assert_eq!(&*calls.lock(), &["guard-stopped", "core_stop"]);
    }

    #[tokio::test]
    async fn a_guard_that_would_not_stop_does_not_block_the_core_from_stopping() {
        for (mode, intent) in [
            (RunningMode::Sidecar, ProxyStopIntent::HandOverToService),
            (RunningMode::Service, ProxyStopIntent::Clear),
        ] {
            let calls = Arc::new(Mutex::new(Vec::new()));

            let result = run_controlled_stop_transition(
                true,
                mode,
                intent,
                || future::ready(false),
                || transition_step(&calls, "proxy_clear", None),
                || transition_step(&calls, "core_stop", None),
            )
            .await;

            assert!(result.is_ok(), "{mode:?} {intent:?}");
            assert_eq!(&*calls.lock(), &["core_stop"], "{mode:?} {intent:?}");
        }
    }

    #[tokio::test]
    async fn an_ordinary_sidecar_stop_still_clears_even_off_macos() {
        for is_macos in [true, false] {
            let calls = Arc::new(Mutex::new(Vec::new()));

            let result = run_controlled_stop_transition(
                is_macos,
                RunningMode::Sidecar,
                ProxyStopIntent::Clear,
                || future::ready(true),
                || transition_step(&calls, "proxy_clear", None),
                || transition_step(&calls, "core_stop", None),
            )
            .await;

            assert!(result.is_ok());
            assert_eq!(&*calls.lock(), &["proxy_clear", "core_stop"]);
        }
    }

    #[tokio::test]
    async fn controlled_macos_service_stop_drains_guard_before_one_helper_transaction() {
        let calls = Arc::new(Mutex::new(Vec::new()));

        let result = run_controlled_stop_transition(
            true,
            RunningMode::Service,
            ProxyStopIntent::Clear,
            || {
                calls.lock().push("guard-stopped");
                future::ready(true)
            },
            || transition_step(&calls, "unexpected-proxy-clear", None),
            || transition_step(&calls, "service_stop_with_proxy_clear", None),
        )
        .await;

        assert!(result.is_ok());
        assert_eq!(&*calls.lock(), &["guard-stopped", "service_stop_with_proxy_clear"]);
    }

    #[tokio::test]
    async fn failed_macos_service_stop_cannot_be_followed_by_a_stale_guard_write() {
        let coordinator = Arc::new(FakeGuardCoordinator::new());
        let calls = Arc::new(Mutex::new(Vec::new()));
        let guard_started = Arc::new(Barrier::new(2));
        let release_guard = Arc::new(Barrier::new(2));
        let captured_generation = coordinator.generation.load(Ordering::Acquire);

        let in_flight_guard = {
            let coordinator = Arc::clone(&coordinator);
            let calls = Arc::clone(&calls);
            let guard_started = Arc::clone(&guard_started);
            let release_guard = Arc::clone(&release_guard);
            tokio::spawn(async move {
                let _operation = coordinator.operation_lock.lock().await;
                calls.lock().push("guard-started");
                guard_started.wait().await;
                release_guard.wait().await;
                calls.lock().push("guard-finished");
            })
        };
        guard_started.wait().await;

        let mut stop = Box::pin(run_controlled_stop_transition(
            true,
            RunningMode::Service,
            ProxyStopIntent::Clear,
            || coordinator.stop_guard(&calls),
            || transition_step(&calls, "unexpected-proxy-clear", None),
            || transition_step(&calls, "service-stop-failed", Some("service-stop-failed")),
        ));
        assert!(matches!(futures::poll!(stop.as_mut()), Poll::Pending));
        release_guard.wait().await;

        assert!(in_flight_guard.await.is_ok());
        assert!(stop.await.is_err());
        assert!(!coordinator.run_guard_request(captured_generation, &calls).await);
        assert_eq!(
            &*calls.lock(),
            &[
                "guard-started",
                "guard-finished",
                "guard-stopped",
                "service-stop-failed"
            ]
        );
    }

    #[tokio::test]
    async fn handoff_sidecar_cleanup_is_clear_gated_and_ordered() {
        for fail_at in [None, Some("handoff-proxy-clear")] {
            let calls = Arc::new(Mutex::new(Vec::new()));
            let sidecar_alive = AtomicBool::new(true);

            let result = run_sidecar_termination_transition(
                || transition_step(&calls, "handoff-proxy-clear", fail_at),
                || async {
                    sidecar_alive.store(false, Ordering::Release);
                    calls.lock().push("handoff-sidecar-stop");
                    Ok(())
                },
            )
            .await;

            if fail_at.is_some() {
                assert!(result.is_err());
                assert!(sidecar_alive.load(Ordering::Acquire));
                assert_eq!(&*calls.lock(), &["handoff-proxy-clear"]);
            } else {
                assert!(result.is_ok());
                assert!(!sidecar_alive.load(Ordering::Acquire));
                assert_eq!(&*calls.lock(), &["handoff-proxy-clear", "handoff-sidecar-stop"]);
            }
        }
    }

    #[tokio::test]
    async fn handoff_chosen_core_applies_proxy_only_after_required_readiness() {
        let calls = Arc::new(Mutex::new(Vec::new()));

        let result = run_ready_core_start_transition(
            || transition_step(&calls, "core-start", None),
            || {
                calls.lock().push("core-ready");
                true
            },
            || transition_step(&calls, "proxy-apply", None),
        )
        .await;

        assert!(result.is_ok());
        assert_eq!(&*calls.lock(), &["core-start", "core-ready", "proxy-apply"]);
    }

    #[tokio::test]
    async fn handoff_chosen_core_without_readiness_never_applies_proxy() {
        let calls = Arc::new(Mutex::new(Vec::new()));

        let result = run_ready_core_start_transition(
            || transition_step(&calls, "core-start", None),
            || {
                calls.lock().push("core-not-ready");
                false
            },
            || transition_step(&calls, "unexpected-proxy-apply", None),
        )
        .await;

        assert!(result.is_err());
        assert_eq!(&*calls.lock(), &["core-start", "core-not-ready"]);
    }

    #[tokio::test]
    async fn handoff_cleanup_failure_aborts_fallback_and_leaves_service_alive() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let service_alive = AtomicBool::new(true);

        let result = run_controlled_stop_transition(
            false,
            RunningMode::Service,
            ProxyStopIntent::Clear,
            || future::ready(true),
            || transition_step(&calls, "service-proxy-clear", Some("service-proxy-clear")),
            || {
                service_alive.store(false, Ordering::Release);
                transition_step(&calls, "service-stop", None)
            },
        )
        .await;

        assert!(result.is_err());
        assert!(service_alive.load(Ordering::Acquire));
        assert_eq!(&*calls.lock(), &["service-proxy-clear"]);
    }

    #[tokio::test]
    async fn controlled_start_applies_proxy_only_after_core_is_ready() {
        let calls = Arc::new(Mutex::new(Vec::new()));

        let result = run_core_start_transition(
            || transition_step(&calls, "core_start", None),
            || true,
            || transition_step(&calls, "proxy_apply", None),
        )
        .await;

        assert!(result.is_ok());
        assert_eq!(&*calls.lock(), &["core_start", "proxy_apply"]);
    }

    #[tokio::test]
    async fn controlled_start_does_not_apply_proxy_without_a_ready_core() {
        let calls = Arc::new(Mutex::new(Vec::new()));

        let result = run_core_start_transition(
            || transition_step(&calls, "core_start", None),
            || false,
            || transition_step(&calls, "proxy_apply", None),
        )
        .await;

        assert!(result.is_ok());
        assert_eq!(&*calls.lock(), &["core_start"]);
    }

    #[tokio::test]
    async fn restart_start_failure_keeps_proxy_direct_guard_stopped_and_pac_unavailable() {
        let proxy_is_direct = AtomicBool::new(false);
        let guard_stopped = AtomicBool::new(false);
        let pac_available = AtomicBool::new(true);
        let restored_new_core = AtomicBool::new(false);

        let result = run_core_replacement_transition(
            || {
                proxy_is_direct.store(true, Ordering::Release);
                guard_stopped.store(true, Ordering::Release);
                pac_available.store(false, Ordering::Release);
                future::ready(Ok(()))
            },
            || future::ready(Err(anyhow::anyhow!("new core failed to start"))),
            || {
                restored_new_core.store(true, Ordering::Release);
                future::ready(Ok(()))
            },
        )
        .await;

        assert!(result.is_err());
        assert!(proxy_is_direct.load(Ordering::Acquire));
        assert!(guard_stopped.load(Ordering::Acquire));
        assert!(!pac_available.load(Ordering::Acquire));
        assert!(!restored_new_core.load(Ordering::Acquire));
    }

    #[tokio::test]
    async fn a_failed_core_change_leaves_the_previous_core_selected() -> anyhow::Result<()> {
        use crate::config::{
            IVerge,
            transaction::{ConfigTransaction, FakeEnv},
        };
        use phoenix_task::draft::Draft;

        let served = ["render", "validate", "persist", "restart", "proxy"];
        for (fail_at, expected_steps, expected_core) in [
            (None, &served[..], "verge-mihomo-alpha"),
            // The new core already serves, so a failed system proxy does not undo the choice.
            (Some("proxy"), &served[..], "verge-mihomo-alpha"),
            (Some("validate"), &served[..2], "verge-mihomo"),
            (Some("persist"), &served[..3], "verge-mihomo"),
            (
                Some("restart"),
                &["render", "validate", "persist", "restart", "recover"][..],
                "verge-mihomo",
            ),
        ] {
            let verge = Draft::new(IVerge {
                clash_core: Some("verge-mihomo".into()),
                ..IVerge::default()
            });
            let runtime = Draft::new(FakeEnv::runtime("old"));
            let env = FakeEnv::failing_at(fail_at);
            let core = || verge.latest_arc().clash_core.clone();

            let result = run_core_change_transition(
                ConfigTransaction::begin_in(env.clone(), &runtime, vec![&verge])?,
                &verge,
                &"verge-mihomo-alpha".into(),
                async || {
                    assert_eq!(core().as_deref(), Some("verge-mihomo-alpha"));
                    assert_eq!(verge.data_arc().clash_core.as_deref(), Some("verge-mihomo"));
                    env.step("persist")
                },
                async || {
                    env.step("restart")?;
                    env.restart_core();
                    env.step("proxy")
                },
                async || {
                    assert_eq!(core().as_deref(), Some("verge-mihomo"), "recovery starts the old core");
                    env.step("recover")
                },
            )
            .await;

            assert_eq!(result.is_err(), fail_at.is_some(), "{fail_at:?}");
            if let Err(error) = &result {
                let changed = CoreManager::core_was_changed(error);
                assert_eq!(changed, fail_at == Some("proxy"), "{fail_at:?}");
                if changed {
                    assert_eq!(
                        format!("{error:#}"),
                        "the core was switched to verge-mihomo-alpha, but the system proxy could not be restored: \
                         proxy failed"
                    );
                }
            }
            assert_eq!(env.steps(), expected_steps, "{fail_at:?}");
            // Neither layer may keep a draft that a later change would commit.
            assert_eq!(core().as_deref(), Some(expected_core), "{fail_at:?}");
            assert_eq!(
                verge.data_arc().clash_core.as_deref(),
                Some(expected_core),
                "{fail_at:?}"
            );
            let mode = runtime
                .latest_arc()
                .config
                .as_ref()
                .and_then(|config| config.get("mode").cloned());
            let expected_mode = if expected_core == "verge-mihomo-alpha" {
                "new"
            } else {
                "old"
            };
            assert_eq!(mode, Some(expected_mode.into()), "{fail_at:?}");
        }
        Ok(())
    }

    #[tokio::test]
    async fn service_config_replacement_is_controlled_and_generation_safe_on_every_platform() {
        for is_macos in [false, true] {
            let calls = Arc::new(Mutex::new(Vec::new()));
            let manager = CoreManager::isolated();
            let old_readiness_generation = manager.mark_core_ready();
            manager.core_started(RunningMode::Service);
            let owner_monitor_generation = AtomicU64::new(1);
            let old_owner_monitor_generation = owner_monitor_generation.load(Ordering::Acquire);

            let result = run_service_config_replacement_transition(
                is_macos,
                || {
                    calls.lock().push("guard-stopped");
                    future::ready(true)
                },
                || transition_step(&calls, "proxy-clear", None),
                || {
                    calls.lock().push("helper-stop");
                    owner_monitor_generation.fetch_add(1, Ordering::AcqRel);
                    manager.core_stopped();
                    future::ready(Ok(()))
                },
                || {
                    calls.lock().push("service-start");
                    owner_monitor_generation.fetch_add(1, Ordering::AcqRel);
                    manager.mark_core_ready();
                    manager.core_started(RunningMode::Service);
                    if owner_monitor_generation
                        .compare_exchange(
                            old_owner_monitor_generation,
                            old_owner_monitor_generation.wrapping_add(1),
                            Ordering::AcqRel,
                            Ordering::Acquire,
                        )
                        .is_ok()
                    {
                        calls.lock().push("old-monitor-invalidated-readiness");
                        manager.invalidate_core_readiness();
                    } else {
                        calls.lock().push("old-monitor-rejected");
                    }
                    future::ready(Ok(()))
                },
                || {
                    calls.lock().push("readiness-checked");
                    matches!(*manager.get_running_mode(), RunningMode::Service)
                        && manager.current_core_readiness_generation().is_some()
                        && manager.current_core_readiness_generation() != Some(old_readiness_generation)
                },
                || transition_step(&calls, "proxy-apply", None),
            )
            .await;

            assert!(result.is_ok());
            let expected_preparation = if is_macos { "guard-stopped" } else { "proxy-clear" };
            assert_eq!(
                &*calls.lock(),
                &[
                    expected_preparation,
                    "helper-stop",
                    "service-start",
                    "old-monitor-rejected",
                    "readiness-checked",
                    "proxy-apply",
                ]
            );
        }
    }

    #[test]
    fn startup_follows_the_service_and_never_falls_back_silently() {
        use StartupDecision::{Service, Sidecar, Wait};

        let state = |health, pending, sidecar_allowed| RunState {
            health,
            pending,
            sidecar_allowed,
            mode: RunningMode::NotRunning,
            is_admin: false,
            op_in_flight: false,
        };
        // (state, with TUN off, with TUN asking for the Service)
        for (state, optional, required) in [
            (state(ServiceHealth::Ready, None, false), Service, Service),
            (state(ServiceHealth::NotInstalled, None, false), Sidecar, Wait),
            (state(ServiceHealth::NotInstalled, None, true), Sidecar, Sidecar),
            (state(ServiceHealth::VersionMismatch, None, false), Wait, Wait),
            (state(ServiceHealth::VersionMismatch, None, true), Sidecar, Sidecar),
            (
                state(ServiceHealth::Unavailable("broken".into()), None, false),
                Wait,
                Wait,
            ),
            (state(ServiceHealth::Unknown, None, false), Wait, Wait),
            (
                state(ServiceHealth::NotInstalled, Some(PendingAction::Install), false),
                Wait,
                Wait,
            ),
            (
                state(ServiceHealth::Ready, Some(PendingAction::Reinstall), false),
                Wait,
                Wait,
            ),
        ] {
            assert_eq!(startup_decision(&state, false), optional, "{state:?}");
            assert_eq!(startup_decision(&state, true), required, "{state:?}");
        }
    }

    #[test]
    fn service_wait_is_only_required_for_non_admin_tun() {
        assert!(should_wait_for_service(true, false, false));
        assert!(!should_wait_for_service(true, false, true));
        assert!(!should_wait_for_service(true, true, false));
        assert!(!should_wait_for_service(false, false, false));
    }

    #[tokio::test]
    async fn blocked_windows_fallback_records_failure_without_starting_sidecar() {
        use crate::core::runstate::{FakeEnv, RunStateStore, ServiceHealth};

        for idle in [false, true] {
            let store = RunStateStore::new(FakeEnv::new());
            store.observe(ServiceHealth::Ready);
            let started = AtomicBool::new(false);
            let result = super::run_service_start_with_sidecar_fallback(
                || async {
                    Err(crate::core::service::ServiceStartRefusal {
                        code: clash_verge_service_ipc::ServiceErrorCode::InvalidInstallLocation as u16,
                        core_path: "verge-mihomo.exe".into(),
                        message: "no administrator-approved copy is installed".into(),
                    }
                    .into())
                },
                || async move {
                    anyhow::ensure!(idle, "another core is running");
                    Ok(())
                },
                |_| async {
                    started.store(true, Ordering::SeqCst);
                    Ok(())
                },
                |reason| store.observe(ServiceHealth::Unavailable(reason)),
            )
            .await;

            assert_eq!(started.load(Ordering::SeqCst), idle);
            assert_eq!(result.is_ok(), idle);
            assert!(!store.state().sidecar_allowed);
            if !idle {
                assert!(store.state().service_needs_attention());
                assert!(!store.state().service_usable());
                assert!(result.is_err_and(|error| format!("{error:#}").contains("another core is running")));
            }
        }
    }

    #[tokio::test]
    async fn another_clients_core_neither_starts_a_sidecar_nor_asks_for_a_repair() {
        let result = super::run_service_start_with_sidecar_fallback(
            || async { Err(anyhow::Error::from(crate::core::service::SharedCoreInUse).context("already running")) },
            || async { unreachable!("the service was already asked") },
            |_| async { unreachable!("a second core would clash") },
            |_| unreachable!("a repair would stop the other client's core"),
        )
        .await;

        assert!(result.is_err_and(|error| error.is::<crate::core::service::SharedCoreInUse>()));
    }

    #[test]
    fn proxy_restore_requires_the_same_ready_core_generation() {
        let sidecar =
            ProxyRestoreExpectation::capture(RunningMode::Sidecar, Some(20), 8).unwrap_or_else(|| unreachable!());
        assert!(sidecar.is_valid(&RunningMode::Sidecar, Some(20), 8));
        assert!(!sidecar.is_valid(&RunningMode::Sidecar, Some(21), 8));
        assert!(!sidecar.is_valid(&RunningMode::Sidecar, None, 8));
        assert!(ProxyRestoreExpectation::capture(RunningMode::Sidecar, None, 8).is_none());

        let service =
            ProxyRestoreExpectation::capture(RunningMode::Service, Some(20), 8).unwrap_or_else(|| unreachable!());
        assert!(service.is_valid(&RunningMode::Service, Some(20), 8));
        assert!(!service.is_valid(&RunningMode::Service, Some(20), 9));
        assert!(!service.is_valid(&RunningMode::NotRunning, Some(20), 8));
        assert!(ProxyRestoreExpectation::capture(RunningMode::Service, None, 8).is_none());
        assert!(ProxyRestoreExpectation::capture(RunningMode::NotRunning, Some(20), 8).is_none());
    }

    #[tokio::test]
    async fn failed_start_rolls_back_even_from_service_mode() {
        let manager = CoreManager::isolated();
        manager.core_started(RunningMode::Service);
        manager.rollback_failed_start().await;
        assert_eq!(*manager.get_running_mode(), RunningMode::NotRunning);

        manager.core_started(RunningMode::Sidecar);
        manager.rollback_failed_start().await;
        assert_eq!(*manager.get_running_mode(), RunningMode::NotRunning);
    }
}
