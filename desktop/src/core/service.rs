use crate::{
    config::{Config, runtime::RuntimeSnapshot},
    core::{
        handle::Handle,
        notify::NoticeStatus,
        owner_identity::current_owner_credentials,
        runstate::{
            CORE_REJECTED_PREFIX, OwnerRecoveryReason, PendingAction, RUN_STATE, ReadyWaitError, RunStateEnv,
            RunStateStore, ServiceHealth,
        },
        tray::Tray,
    },
    utils::dirs,
};
use anyhow::{Context as _, Result, bail};
use clash_verge_service_ipc::{
    MacosProxyConfig, OwnerCredentials, OwnerIdentity, OwnerSessionProof, ProtocolInfo, ProxyApplyOutcome,
    RemoteProvider, RuntimeAsset, RuntimeBundle, ServiceErrorCode, StageRuntimeOutcome, StartClashRequest,
    WriterConfig,
};
use parking_lot::Mutex;
use phoenix_config_render::runtime_bundle::collect_runtime_bundle;
use phoenix_logging::{Type, logging};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

mod coexistence;
mod geo;
mod install;
mod owner;
mod providers;
mod runtime_files;

#[cfg(any(windows, test))]
pub(super) use coexistence::SharedCoreInUse;
pub(crate) use geo::sync_runtime_geo_by_service;
#[cfg(target_os = "windows")]
pub(super) use install::run_maybe_elevated;
#[cfg(windows)]
pub(crate) use install::service_stop_reason;
pub(crate) use install::{
    ensure_approved_core, is_not_auto_started, run_privileged_service_action, stage_approved_core,
    trusted_service_evidence,
};
pub(crate) use owner::owner_monitor_generation;
pub(crate) use providers::{request_runtime_provider_sync, sync_reloaded_providers};

use owner::{
    OWNER_MONITOR_GENERATION, cancel_owner_monitors, capture_generation_before, recover_after_owner_loss,
    recover_after_owner_loss_while_locked, start_owner_monitor,
};
use runtime_files::decode_hex;

static ACTIVE_SERVICE_SESSION: Mutex<Option<ActiveServiceSession>> = Mutex::new(None);
static PENDING_SERVICE_FALLBACK_NOTICE: Mutex<Option<String>> = Mutex::new(None);
static PENDING_SERVICE_REPAIR_NOTICE: AtomicBool = AtomicBool::new(false);
static PENDING_SERVICE_OWNER_NOTICE: Mutex<Option<String>> = Mutex::new(None);

/// Why the Service was unavailable when the core fell back to Sidecar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServiceFallbackNotice {
    Unavailable,
    CoreRejected(String),
    NotAutoStarted,
}

#[cfg(target_os = "windows")]
pub(crate) fn notify_service_fallback(reason: &str) {
    *PENDING_SERVICE_FALLBACK_NOTICE.lock() = Some(reason.to_owned());
    Handle::notice(NoticeStatus::ServiceCoreSidecarFallback, "");
}

pub(crate) fn take_service_fallback_notice() -> Option<ServiceFallbackNotice> {
    let reason = PENDING_SERVICE_FALLBACK_NOTICE.lock().take()?;
    Some(if reason.starts_with(CORE_REJECTED_PREFIX) {
        ServiceFallbackNotice::CoreRejected(reason)
    } else if is_not_auto_started(&reason) {
        ServiceFallbackNotice::NotAutoStarted
    } else {
        ServiceFallbackNotice::Unavailable
    })
}

pub(crate) fn take_service_repair_notice() -> bool {
    PENDING_SERVICE_REPAIR_NOTICE.swap(false, Ordering::Relaxed)
}

/// Returns the command that gives the app data root back to this account.
pub(crate) fn take_service_owner_notice() -> Option<String> {
    PENDING_SERVICE_OWNER_NOTICE.lock().take()
}

fn app_data_owner_command(credentials: &OwnerCredentials) -> Option<String> {
    let OwnerIdentity::Unix { uid, gid } = credentials.identity else {
        return None;
    };
    let path = credentials.app_data_dir.replace('\'', r"'\''");
    Some(format!("sudo chown -R {uid}:{gid} '{path}'"))
}

/// The service session that owns the running Core.
struct ActiveServiceSession {
    proof: Arc<OwnerSessionProof>,
    /// Discarded with the session rather than cached across service upgrades.
    capabilities: ServiceCapabilities,
}

fn generate_service_session_token() -> Result<String> {
    use std::fmt::Write as _;

    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes).context("failed to generate service owner session")?;
    let mut token = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(token, "{byte:02x}");
    }
    Ok(token)
}

pub(crate) fn active_service_session() -> Result<Arc<OwnerSessionProof>> {
    ACTIVE_SERVICE_SESSION
        .lock()
        .as_ref()
        .map(|session| Arc::clone(&session.proof))
        .context("service owner session is not active")
}

/// Nothing is supported without an active session that says so.
pub(super) fn active_service_capabilities() -> ServiceCapabilities {
    ACTIVE_SERVICE_SESSION
        .lock()
        .as_ref()
        .map_or_default(|session| session.capabilities)
}

/// Every client of this account shares the Service's core endpoint, so requests must stop going
/// there as soon as the core behind it may not be ours.
fn clear_active_service_session() {
    ACTIVE_SERVICE_SESSION.lock().take();
    if let Err(error) = dirs::sidecar_ipc_path().and_then(|path| use_core_endpoint(&path)) {
        logging!(
            error,
            Type::Service,
            "failed to leave the shared core endpoint: {error:#}"
        );
    }
}

fn use_core_endpoint(path: &Path) -> Result<()> {
    Handle::mihomo().update_socket_path(dirs::path_to_str(path)?.to_owned())?;
    Ok(())
}

#[derive(Clone, Copy, Default)]
pub(super) struct ServiceCapabilities {
    pub(super) runtime_staging: bool,
    runtime_file_read: bool,
    runtime_geo_read: bool,
}

impl ServiceCapabilities {
    const fn of(info: &ProtocolInfo) -> Self {
        Self {
            runtime_staging: info.supports_runtime_staging(),
            runtime_file_read: info.supports_runtime_file_read(),
            runtime_geo_read: info.supports_runtime_geo_read(),
        }
    }
}

/// Builds the same runtime bundle description for both service start and staging.
async fn collect_service_runtime_bundle(runtime: &RuntimeSnapshot) -> Result<RuntimeBundle> {
    let verge_config = Config::verge().await;
    let clash_core = verge_config.latest_arc().get_valid_clash_core();
    drop(verge_config);

    let bin_path = dirs::clash_core_path(&clash_core)?;
    let plan = collect_runtime_bundle(runtime.config()?, Some(&runtime.yaml), &dirs::app_home_dir()?)?;
    Ok(RuntimeBundle {
        yaml: plan.yaml.into_owned(),
        assets: plan
            .assets
            .into_iter()
            .map(|asset| RuntimeAsset {
                source: asset.source,
                destination: asset.destination.into(),
            })
            .collect(),
        remote_providers: plan
            .remote_providers
            .into_iter()
            .map(|provider| RemoteProvider {
                destination: provider.destination.into(),
                url: provider.url,
            })
            .collect(),
        core_path: bin_path.to_string_lossy().into_owned(),
    })
}

/// A staging response whose refusal code tells callers whether a fresh start can help.
pub(super) enum StageRequest {
    Refused { code: u16, message: String },
    Answered(StageRuntimeOutcome),
}

impl StageRequest {
    /// Whether a refusal is about the bundle, and so would be repeated by starting from it.
    pub(super) const fn is_about_the_bundle(code: u16) -> bool {
        code == ServiceErrorCode::InvalidRuntimeAsset as u16 || code == ServiceErrorCode::InvalidInstallLocation as u16
    }
}

/// Requests in-place staging. `Err` means no answer; refusals are returned for caller policy.
pub(super) async fn stage_runtime_by_service(runtime: &RuntimeSnapshot) -> Result<StageRequest> {
    let session = active_service_session()?;
    let credentials = current_owner_credentials()?;
    let runtime = collect_service_runtime_bundle(runtime).await?;

    let response = clash_verge_service_ipc::stage_runtime(&credentials, &session, &runtime)
        .await
        .context("无法连接到Clash Phoenix Service")?;
    if response.code > 0 {
        return Ok(StageRequest::Refused {
            code: response.code,
            message: response.message,
        });
    }
    response
        .data
        .map(StageRequest::Answered)
        .context("Clash Phoenix Service 未返回运行时暂存结果")
}

#[derive(Debug)]
pub(super) struct ServiceStartRefusal {
    pub code: u16,
    pub core_path: String,
    pub message: String,
}

impl std::fmt::Display for ServiceStartRefusal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "failed to start Service core at {} (code {}): {}",
            self.core_path, self.code, self.message
        )
    }
}

impl std::error::Error for ServiceStartRefusal {}

fn record_service_start_refusal<E: RunStateEnv>(
    store: &RunStateStore<E>,
    refusal: ServiceStartRefusal,
) -> anyhow::Error {
    // A proxy clear failure is about the system network settings; repairing the service cannot fix it.
    if store.state().mode == crate::core::manager::RunningMode::NotRunning
        && refusal.code != ServiceErrorCode::ProxyClearFailed as u16
    {
        store.observe(ServiceHealth::Unavailable(refusal.to_string()));
    }
    refusal.into()
}

/// Sidecar stays blocked until a reinstall replaces the residual helper, so ask for repair.
pub(super) fn record_residual_service(error: &anyhow::Error) {
    if let Some(residual) = error.downcast_ref::<clash_verge_service_ipc::execution::ResidualServiceError>() {
        RUN_STATE.observe(ServiceHealth::Unavailable(residual.to_string()));
    }
}

/// 尝试使用服务启动core
#[tracing::instrument(skip_all, level = "info", fields(generation = tracing::field::Empty, staging = tracing::field::Empty, code = tracing::field::Empty, outcome = tracing::field::Empty))]
async fn start_with_existing_service(runtime: &RuntimeSnapshot, capabilities: ServiceCapabilities) -> Result<()> {
    clear_active_service_session();

    let credentials = current_owner_credentials()?;
    let core_endpoint = dirs::ipc_path()?;
    let runtime = collect_service_runtime_bundle(runtime).await?;
    let request = StartClashRequest {
        runtime,
        proposed_session_token: generate_service_session_token()?,
        macos_proxy: None,
    };
    // The Service replaces whatever core it is running, so ask last.
    coexistence::claim_core_start(&credentials, &request.proposed_session_token)
        .await
        .inspect_err(|_| {
            tracing::Span::current().record("outcome", "not-claimed");
        })?;

    let response = match clash_verge_service_ipc::start_clash(&credentials, &request).await {
        Ok(response) => response,
        Err(error) => {
            tracing::Span::current().record("outcome", "ipc-unreachable");
            start_owner_monitor();
            return Err(error).context("无法连接到Clash Phoenix Service");
        }
    };

    if response.code > 0 {
        tracing::Span::current().record("code", response.code);
        tracing::Span::current().record("outcome", "refused");
        let err_msg = response.message;
        logging!(
            error,
            Type::Service,
            "启动核心失败 (code {}): {}",
            response.code,
            err_msg
        );
        #[cfg(target_os = "windows")]
        if response.code == ServiceErrorCode::InvalidInstallLocation as u16 {
            PENDING_SERVICE_REPAIR_NOTICE.store(true, Ordering::Relaxed);
            Handle::notice(NoticeStatus::ServiceCoreRepairRequired, "");
        }
        if response.code == ServiceErrorCode::AppDataRootNotOwned as u16 {
            *PENDING_SERVICE_OWNER_NOTICE.lock() = app_data_owner_command(&credentials);
            Handle::notice(NoticeStatus::ServiceCoreAppDataNotOwned, "");
        }
        start_owner_monitor();
        return Err(record_service_start_refusal(
            &RUN_STATE,
            ServiceStartRefusal {
                code: response.code,
                core_path: request.runtime.core_path,
                message: err_msg,
            },
        ));
    }

    let result = response.data.context("Clash Phoenix Service 未返回会话信息")?;
    tracing::Span::current().record("generation", result.session.generation);
    tracing::Span::current().record("staging", capabilities.runtime_staging);
    *ACTIVE_SERVICE_SESSION.lock() = Some(ActiveServiceSession {
        proof: Arc::new(OwnerSessionProof {
            generation: result.session.generation,
            token: request.proposed_session_token,
        }),
        capabilities,
    });
    use_core_endpoint(&core_endpoint)?;

    // PAC follows the Running Mode; the caller opens it via `core_started(Service)`.
    start_owner_monitor();
    tracing::Span::current().record("outcome", "started");
    PENDING_SERVICE_FALLBACK_NOTICE.lock().take();
    PENDING_SERVICE_REPAIR_NOTICE.store(false, Ordering::Relaxed);
    PENDING_SERVICE_OWNER_NOTICE.lock().take();
    logging!(
        info,
        Type::Service,
        "服务成功启动核心 (session generation {})",
        result.session.generation
    );
    Ok(())
}

// 以服务启动core
pub(super) async fn run_core_by_service(runtime: &RuntimeSnapshot) -> Result<()> {
    let capabilities = confirm_for_core_start().await?;

    let state = RUN_STATE.settled().await;
    if state.deciding_health() != Some(&ServiceHealth::Ready) {
        bail!("service is not ready after refresh: {}", state.describe_service());
    }

    logging!(info, Type::Service, "服务已运行且版本匹配，直接使用");
    let started = start_with_existing_service(runtime, capabilities).await;
    if started.is_err() {
        // No selection restore follows to redraw the menu for the new service state.
        Tray::global().request_menu_update();
    }
    started
}

pub(super) async fn get_clash_logs_by_service() -> Result<Vec<String>> {
    // Frontend-polled: no per-call logging here.
    let credentials = current_owner_credentials()?;
    let (generation, response) = capture_generation_before(&OWNER_MONITOR_GENERATION, || {
        clash_verge_service_ipc::get_clash_logs(&credentials)
    })
    .await;
    let response = response.context("无法连接到Clash Phoenix Service")?;

    if response.code > 0 {
        if response.code == clash_verge_service_ipc::ServiceErrorCode::NotActive as u16 {
            recover_after_owner_loss(generation, OwnerRecoveryReason::Displaced, None).await;
        }
        let err_msg = response.message;
        bail!(err_msg);
    }

    Ok(response.data.unwrap_or_default())
}

pub(crate) async fn get_clash_log_snapshot_by_service() -> Result<String> {
    let credentials = current_owner_credentials()?;
    let (generation, response) = capture_generation_before(&OWNER_MONITOR_GENERATION, || {
        clash_verge_service_ipc::get_clash_log_snapshot(&credentials)
    })
    .await;
    let response = response.context("无法连接到Clash Phoenix Service")?;
    if response.code > 0 {
        if response.code == clash_verge_service_ipc::ServiceErrorCode::NotActive as u16 {
            recover_after_owner_loss(generation, OwnerRecoveryReason::Displaced, None).await;
        }
        bail!(response.message);
    }
    let encoded = response.data.context("服务未返回核心日志快照")?;
    let content = decode_hex(&encoded).context("服务返回了无效的核心日志快照")?;
    Ok(String::from_utf8_lossy_owned(content))
}

/// 通过服务停止core
#[tracing::instrument(skip_all, level = "info", fields(code = tracing::field::Empty, outcome = tracing::field::Empty))]
pub(super) async fn stop_core_by_service() -> Result<()> {
    cancel_owner_monitors();

    let credentials = match current_owner_credentials() {
        Ok(credentials) => credentials,
        Err(error) => {
            start_owner_monitor();
            return Err(error);
        }
    };
    let session = match active_service_session() {
        Ok(session) => session,
        Err(error) => {
            start_owner_monitor();
            return Err(error);
        }
    };
    let response = match clash_verge_service_ipc::stop_clash(&credentials, &session).await {
        Ok(response) => response,
        Err(error) => {
            start_owner_monitor();
            return Err(error).context("无法连接到Clash Phoenix Service");
        }
    };

    if response.code > 0 {
        if matches!(
            response.code,
            code if code == clash_verge_service_ipc::ServiceErrorCode::NotActive as u16
                || code == clash_verge_service_ipc::ServiceErrorCode::StaleOwnerSession as u16
        ) {
            recover_after_owner_loss_while_locked(OwnerRecoveryReason::Displaced).await;
        } else {
            start_owner_monitor();
        }
        let err_msg = response.message;
        tracing::Span::current().record("code", response.code);
        tracing::Span::current().record("outcome", "refused");
        logging!(
            error,
            Type::Service,
            "停止核心失败 (code {}): {}",
            response.code,
            err_msg
        );
        bail!(err_msg);
    }

    clear_active_service_session();
    coexistence::forget_session().await;
    tracing::Span::current().record("outcome", "stopped");
    logging!(info, Type::Service, "服务成功停止核心");
    Ok(())
}

pub(crate) async fn update_writer_by_service(writer: &WriterConfig) -> Result<()> {
    let credentials = current_owner_credentials()?;
    let session = active_service_session()?;
    let response = clash_verge_service_ipc::update_writer(&credentials, &session, writer)
        .await
        .context("无法连接到Clash Phoenix Service")?;
    if response.code > 0 {
        logging!(
            warn,
            Type::Service,
            "update writer rejected by service: code={}, {}",
            response.code,
            response.message
        );
        bail!(response.message);
    }
    Ok(())
}

pub(super) async fn set_system_proxy_by_service(proxy: &MacosProxyConfig) -> Result<ProxyApplyOutcome> {
    let session = active_service_session()?;
    set_system_proxy_by_service_with_session(proxy, &session).await
}

pub(super) async fn set_system_proxy_by_service_with_session(
    proxy: &MacosProxyConfig,
    session: &OwnerSessionProof,
) -> Result<ProxyApplyOutcome> {
    let credentials = current_owner_credentials()?;
    let response = clash_verge_service_ipc::set_system_proxy(&credentials, session, proxy)
        .await
        .context("无法连接到Clash Phoenix Service")?;
    if response.code > 0 {
        logging!(
            warn,
            Type::Service,
            "set system proxy rejected by service: code={}, {}",
            response.code,
            response.message
        );
        bail!(response.message);
    }
    response.data.context("Clash Phoenix Service 未返回系统代理结果")
}

/// Waits for a repaired service, preserving readable rejection details but classifying sustained
/// silence as unavailable.
#[tracing::instrument(skip_all, level = "info", fields(attempts = tracing::field::Empty, interval_ms = tracing::field::Empty, outcome = tracing::field::Empty))]
async fn wait_for_service_ipc() -> Result<()> {
    const CONTEXT: &str = "service IPC did not become available";
    const READY_ATTEMPTS: usize = 61;
    const READY_INTERVAL: Duration = Duration::from_millis(500);
    let span = tracing::Span::current();
    span.record("attempts", READY_ATTEMPTS);
    span.record("interval_ms", READY_INTERVAL.as_millis() as u64);

    match RUN_STATE.await_ready(READY_ATTEMPTS, READY_INTERVAL).await {
        Ok(_) => {
            tracing::Span::current().record("outcome", "ready");
            Ok(())
        }
        Err(ReadyWaitError::Unreachable(error)) => {
            tracing::Span::current().record("outcome", "unreachable");
            RUN_STATE.observe(ServiceHealth::Unavailable(format!("{CONTEXT}: {error:#}")));
            Err(error).context(CONTEXT)
        }
        Err(ReadyWaitError::Rejected(error)) => {
            tracing::Span::current().record("outcome", "rejected");
            Err(error).context(CONTEXT)
        }
    }
}

pub(crate) const fn ipc_config() -> clash_verge_service_ipc::IpcConfig {
    clash_verge_service_ipc::IpcConfig {
        default_timeout: Duration::from_millis(1000),
        retry_delay: Duration::from_millis(500),
        max_retries: 20,
    }
}

/// Lets callers refuse before they stop a core for an uninstall that will not happen.
pub(super) async fn ensure_uninstall_allowed() -> Result<()> {
    coexistence::ensure_change_allowed(PendingAction::Uninstall).await
}

/// Returns what the Service said it supports, so that its session need not ask again.
/// Leaves the tray menu alone: the selection restore after a start redraws it with its groups.
async fn confirm_for_core_start() -> Result<ServiceCapabilities> {
    let confirm = async {
        let reply = RUN_STATE.probe_reply().await?;
        Ok(reply
            .protocol
            .as_ref()
            .map_or_else(ServiceCapabilities::default, ServiceCapabilities::of))
    };
    run_operation_and_then(&RUN_STATE, confirm, async || {
        if let Err(error) = Tray::global().update_indicators().await {
            logging!(
                warn,
                Type::Service,
                "failed to refresh tray after confirming the service: {error:#}"
            );
        }
    })
    .await
}

/// Runs a privileged change of the Service and waits until it answers again.
pub(crate) async fn change_service(action: PendingAction) -> Result<()> {
    // Box the large operation future once instead of carrying it in every caller.
    let change = Box::pin(async move {
        coexistence::ensure_change_allowed(action).await?;
        // Atomically record the request and capture the Sidecar allowance it clears.
        let sidecar_allowed_before = RUN_STATE.request_action(action);

        logging!(info, Type::Service, "running privileged service action {action:?}");
        run_action_restoring_sidecar(&RUN_STATE, sidecar_allowed_before, async move {
            RUN_STATE.perform(action).await?;
            if !matches!(action, PendingAction::Uninstall) {
                wait_for_service_ipc().await?;
            }
            Ok(())
        })
        .await
    });
    run_operation_and_then(&RUN_STATE, change, async || {
        if let Err(error) = Tray::global().update_part().await {
            logging!(
                warn,
                Type::Service,
                "failed to refresh tray after service operation: {error:#}"
            );
        }
    })
    .await
}

/// Runs through readiness and restores a displaced Sidecar allowance on failure.
async fn run_action_restoring_sidecar<E: RunStateEnv>(
    store: &RunStateStore<E>,
    was_allowed: bool,
    action: impl Future<Output = Result<()>>,
) -> Result<()> {
    let outcome = action.await;
    if outcome.is_err() && was_allowed && store.restore_sidecar_allowance() {
        logging!(
            info,
            Type::Service,
            "restored the Sidecar this session had already settled on"
        );
    }
    outcome
}

/// Releases the Run State operation slot before post-operation observers refresh.
async fn run_operation_and_then<E: RunStateEnv, T>(
    store: &RunStateStore<E>,
    operation: impl Future<Output = Result<T>>,
    post_operation: impl AsyncFnOnce(),
) -> Result<T> {
    let result = {
        let _operation = store.begin_operation()?;
        operation.await
    };
    let value = result?;
    post_operation().await;
    Ok(value)
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic, reason = "tests assert by panicking")]
mod tests {
    use super::{ServiceHealth, generate_service_session_token};
    use crate::core::runstate::{FakeEnv, PendingAction, RunStateStore};
    use anyhow::bail;

    /// A Run State backed by a scripted environment, so these tests never touch the global.
    fn fake_store() -> RunStateStore<FakeEnv> {
        RunStateStore::new(FakeEnv::new())
    }

    #[test]
    fn generated_service_session_token_is_lower_hex() -> anyhow::Result<()> {
        let token = generate_service_session_token()?;
        assert_eq!(token.len(), 64);
        assert!(
            token
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
        );
        Ok(())
    }

    #[test]
    fn cached_readiness_reflects_confirmed_state_without_mutating_it() {
        let store = fake_store();
        store.observe(ServiceHealth::Ready);
        let generation = store.generation_count();

        assert!(store.state().service_usable());
        assert_eq!(store.state().deciding_health(), Some(&ServiceHealth::Ready));
        assert_eq!(store.generation_count(), generation, "reading must not change state");

        store.observe(ServiceHealth::NotInstalled);
        assert!(!store.state().service_usable());
        assert_eq!(store.state().deciding_health(), Some(&ServiceHealth::NotInstalled));
        assert_eq!(store.generation_count(), generation + 1);
    }

    #[tokio::test]
    async fn refused_core_start_can_continue_with_sidecar() -> anyhow::Result<()> {
        use clash_verge_service_ipc::ServiceErrorCode;
        for code in [
            ServiceErrorCode::InvalidInstallLocation,
            ServiceErrorCode::InvalidRuntimeAsset,
            ServiceErrorCode::OwnerSwitchFailed,
        ] {
            let store = fake_store();
            store.observe(ServiceHealth::Ready);
            let error = super::record_service_start_refusal(
                &store,
                super::ServiceStartRefusal {
                    code: code as u16,
                    core_path: "/fixture/service-core/verge-mihomo".into(),
                    message: "no administrator-approved copy is installed".into(),
                },
            );

            assert!(error.downcast_ref::<super::ServiceStartRefusal>().is_some());
            let state = store.settled().await;
            assert_eq!(state.mode, crate::core::manager::RunningMode::NotRunning);
            assert!(state.service_needs_attention());
            assert!(!state.service_usable());
            assert!(matches!(store.state().health, ServiceHealth::Unavailable(_)));
            store.allow_sidecar_for_session()?;
            assert!(store.state().sidecar_allowed);
            assert!(store.state().tun_should_be_disabled(true));
        }
        Ok(())
    }

    #[test]
    fn proxy_clear_refusal_does_not_ask_for_service_repair() {
        let store = fake_store();
        store.observe(ServiceHealth::Ready);
        let _ = super::record_service_start_refusal(
            &store,
            super::ServiceStartRefusal {
                code: clash_verge_service_ipc::ServiceErrorCode::ProxyClearFailed as u16,
                core_path: "/fixture/service-core/verge-mihomo".into(),
                message: "SystemConfiguration operation failed: lock preferences (status 3002)".into(),
            },
        );

        assert!(store.state().service_usable());
        assert!(!store.state().service_needs_attention());
    }

    #[test]
    fn cached_readiness_is_false_while_a_service_operation_is_running() {
        let store = fake_store();
        store.observe(ServiceHealth::Ready);
        let _operation = store.begin_operation().expect("slot should be free");

        assert!(!store.state().service_usable());
        // The confirmed observation survives — only usability is withheld.
        assert_eq!(store.state().deciding_health(), Some(&ServiceHealth::Ready));
    }

    #[tokio::test]
    async fn service_operation_finishes_before_post_operation_refresh() {
        let store = fake_store();

        let result = super::run_operation_and_then(
            &store,
            async {
                store.observe(ServiceHealth::Ready);
                Ok(())
            },
            async || {
                assert!(!store.operation_in_flight());
                assert_eq!(store.settled().await.deciding_health(), Some(&ServiceHealth::Ready));
            },
        )
        .await;

        assert!(result.is_ok());
    }

    #[test]
    fn failed_install_status_can_be_replaced_with_sidecar_allowance() {
        let store = fake_store();
        store.request_action(PendingAction::Install);
        assert_eq!(store.state().pending, Some(PendingAction::Install));
        let generation = store.generation_count();

        assert!(store.allow_sidecar_for_session().is_ok());

        assert!(store.state().sidecar_allowed);
        assert_eq!(store.generation_count(), generation + 1);
    }

    #[tokio::test]
    async fn a_failed_uninstall_asks_the_machine_rather_than_condemning_the_service() {
        // A cancelled uninstall may leave the Service healthy; use the fresh probe result.
        let store = RunStateStore::new(
            FakeEnv::new()
                .service_ready()
                .privileged_operations_fail("no authorization"),
        );
        store.observe(ServiceHealth::Ready);

        let error = store
            .perform(PendingAction::Uninstall)
            .await
            .expect_err("an unauthorized uninstall should fail");

        assert!(error.to_string().contains("no authorization"));
        assert_eq!(store.state().deciding_health(), Some(&ServiceHealth::Ready));
        assert!(!store.state().service_needs_attention());
    }

    #[tokio::test]
    async fn a_failed_uninstall_still_reports_a_service_the_uninstaller_broke() {
        // A failed uninstaller can still leave the Service registered but unreachable.
        let store = RunStateStore::new(
            FakeEnv::new()
                .service_unreachable()
                .privileged_operations_fail("uninstaller exited with 1"),
        );
        store.observe(ServiceHealth::Ready);

        store
            .perform(PendingAction::Uninstall)
            .await
            .expect_err("a broken uninstall should fail");

        assert!(matches!(store.state().health, ServiceHealth::Unavailable(_)));
        assert!(store.state().service_needs_attention());
    }

    #[tokio::test]
    async fn a_successful_uninstall_records_an_absent_service() {
        let store = fake_store();
        store.observe(ServiceHealth::Ready);

        store
            .perform(PendingAction::Uninstall)
            .await
            .expect("uninstall should succeed");

        assert_eq!(store.state().deciding_health(), Some(&ServiceHealth::NotInstalled));
        assert_eq!(store.env().privileged_actions(), vec![PendingAction::Uninstall]);
    }

    #[tokio::test]
    async fn a_cancelled_install_leaves_no_question_for_the_user() {
        // A cancelled action must retire its request or the attention dialog reopens.
        let store = RunStateStore::new(FakeEnv::new().privileged_operations_fail("User canceled. (-128)"));
        store.observe(ServiceHealth::NotInstalled);
        store.request_action(PendingAction::Install);

        store
            .perform(PendingAction::Install)
            .await
            .expect_err("a cancelled install should fail");

        assert_eq!(store.state().deciding_health(), Some(&ServiceHealth::NotInstalled));
        assert!(
            !store.state().service_needs_attention(),
            "a service that is merely absent asks the user nothing"
        );
    }

    #[tokio::test]
    async fn a_failed_install_still_reports_a_service_that_really_is_broken() {
        // A fresh probe must preserve a real fault left by a failed installer.
        let store = RunStateStore::new(
            FakeEnv::new()
                .service_unreachable()
                .privileged_operations_fail("installer exited with 1"),
        );
        store.request_action(PendingAction::ForceReinstall);

        store
            .perform(PendingAction::ForceReinstall)
            .await
            .expect_err("a broken repair should fail");

        assert!(matches!(store.state().health, ServiceHealth::Unavailable(_)));
        assert!(store.state().service_needs_attention());
    }

    /// Build a session where the user already accepted Sidecar for an unhealthy Service.
    fn store_settled_on_sidecar(env: FakeEnv) -> RunStateStore<FakeEnv> {
        let store = RunStateStore::new(env);
        store.observe(ServiceHealth::VersionMismatch);
        store
            .allow_sidecar_for_session()
            .expect("the Service cannot take the core");
        assert!(!store.state().service_needs_attention(), "the question was answered");
        store
    }

    #[tokio::test]
    async fn a_cancelled_action_gives_back_the_sidecar_the_session_had_settled_on() {
        // A failed action must restore the Sidecar decision displaced by its request.
        let store = store_settled_on_sidecar(
            FakeEnv::new()
                .service_version_mismatch()
                .privileged_operations_fail("User canceled. (-128)"),
        );
        // Recording the request returns the allowance it displaced.
        let was_allowed = store.request_action(PendingAction::Install);
        assert!(was_allowed, "the request displaced the session's answer");
        assert!(!store.state().sidecar_allowed);

        let outcome = super::run_action_restoring_sidecar(&store, was_allowed, async {
            store.perform(PendingAction::Install).await
        })
        .await;

        assert!(outcome.is_err(), "the failure is still reported to the caller");
        assert!(store.state().sidecar_allowed);
        assert!(!store.state().service_needs_attention());
    }

    #[tokio::test]
    async fn an_authorised_action_that_never_became_ready_also_gives_the_sidecar_back() {
        // Roll back the full workflow, including readiness failures after the action succeeds.
        let store = store_settled_on_sidecar(FakeEnv::new().service_version_mismatch());
        let was_allowed = store.request_action(PendingAction::Install);

        let outcome = super::run_action_restoring_sidecar(&store, was_allowed, async {
            store.perform(PendingAction::Install).await?;
            // Simulate `wait_for_service_ipc` recording health before it fails.
            store.observe(ServiceHealth::Unavailable("service never answered".to_owned()));
            bail!("service IPC did not become available")
        })
        .await;

        assert!(outcome.is_err());
        assert!(store.state().sidecar_allowed);
        assert!(!store.state().service_needs_attention());
    }

    #[tokio::test]
    async fn an_action_that_lands_keeps_the_session_on_the_service() {
        let store = RunStateStore::new(FakeEnv::new().service_ready());
        store.observe(ServiceHealth::NotInstalled);
        store.request_action(PendingAction::Install);

        super::run_action_restoring_sidecar(&store, true, async {
            store.perform(PendingAction::Install).await?;
            store.observe(ServiceHealth::Ready);
            Ok(())
        })
        .await
        .expect("the install landed");

        assert!(
            !store.state().sidecar_allowed,
            "no fallback is owed to a working Service"
        );
        assert_eq!(store.state().deciding_health(), Some(&ServiceHealth::Ready));
    }

    #[tokio::test]
    async fn a_session_that_never_chose_sidecar_is_not_given_one() {
        let store = RunStateStore::new(FakeEnv::new().service_version_mismatch());
        store.observe(ServiceHealth::VersionMismatch);

        super::run_action_restoring_sidecar(&store, false, async { bail!("refused") })
            .await
            .expect_err("the failure is reported");

        assert!(!store.state().sidecar_allowed);
        assert!(store.state().service_needs_attention());
    }

    #[test]
    fn a_service_that_came_back_ready_is_never_shadowed_by_a_restored_sidecar() {
        // The atomic ready check prevents Sidecar from shadowing a ready Service.
        let store = RunStateStore::new(FakeEnv::new().service_ready());
        store.observe(ServiceHealth::Ready);

        assert!(!store.restore_sidecar_allowance());
        assert!(!store.state().sidecar_allowed);
        assert_eq!(store.state().deciding_health(), Some(&ServiceHealth::Ready));
    }
}
