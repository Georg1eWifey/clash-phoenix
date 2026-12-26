#[cfg(test)]
use super::claim_core_readiness_generation;
use super::{CoreManager, PROFILE_SELECTIONS_PENDING_COMMIT, RunningMode};
use crate::{
    AsyncHandler,
    config::{Config, runtime::RuntimeSnapshot},
    core::{handle, logger::Logger, manager::CLASH_LOGGER, proxy_control, service},
    logging,
    utils::dirs,
};
use anyhow::{Context as _, Result};
use futures::{
    FutureExt as _,
    future::{Map, Shared},
};
use log::Level;
use phoenix_logging::Type;
use phoenix_task::retry::{RetryError, RetryPolicy, retry};
use std::num::NonZeroUsize;
#[cfg(unix)]
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt as _, AsyncRead, BufReader};
use tokio::sync::oneshot;
use tokio::task::{JoinError, JoinHandle};

pub(super) fn explain_core_occupancy(error: anyhow::Error) -> anyhow::Error {
    let detail = error.to_string();
    if detail.starts_with("process verge-mihomo") && detail.ends_with("; refusing a second core") {
        error.context(phoenix_i18n::t!("core.alreadyRunning").into_owned())
    } else {
        error
    }
}

/// The runtime with TUN off. `yaml` is the serialized `config`, returned as it is when TUN is already off.
#[cfg(target_os = "windows")]
fn sidecar_config_without_tun<'a>(config: &serde_yaml_ng::Mapping, yaml: &'a str) -> Result<std::borrow::Cow<'a, str>> {
    use serde_yaml_ng::{Mapping, Value};

    let tun = config.get("tun").and_then(Value::as_mapping);
    if tun.and_then(|tun| tun.get("enable")).and_then(Value::as_bool) == Some(false) {
        return Ok(yaml.into());
    }
    let mut tun = tun.cloned().unwrap_or_else(Mapping::new);
    tun.insert("enable".into(), Value::Bool(false));
    let mut config = config.clone();
    config.insert("tun".into(), Value::Mapping(tun));
    Ok(crate::config::mihomo_yaml::serialize(&config)?.into())
}

const SIDECAR_READINESS_ATTEMPTS: usize = 30;

#[cfg(target_os = "windows")]
async fn retry_service_start<Start, StartFuture>(
    attempts: usize,
    retry_delay: std::time::Duration,
    mut start: Start,
) -> Result<()>
where
    Start: FnMut() -> StartFuture + Send,
    StartFuture: std::future::Future<Output = Result<()>> + Send,
{
    let attempts = NonZeroUsize::new(attempts).ok_or_else(|| anyhow::anyhow!("service start failed"))?;
    retry(RetryPolicy::fixed(attempts, retry_delay), |attempt| {
        // The Windows Service IPC future would otherwise inflate every enclosing lifecycle future.
        let future = Box::pin(start());
        async move {
            future.await.map_err(|error| {
                logging!(
                    warn,
                    Type::Core,
                    "service start attempt {}/{} failed: {error:#}",
                    attempt + 1,
                    attempts
                );
                if error
                    .downcast_ref::<service::ServiceStartRefusal>()
                    .is_some_and(|refusal| service::StageRequest::is_about_the_bundle(refusal.code))
                {
                    RetryError::Stop(error)
                } else {
                    RetryError::Retry(error)
                }
            })
        }
    })
    .await
}

impl CoreManager {
    /// Restores profile selections before callers enable the system proxy.
    /// The bounded first pass continues in the background, and later calls supersede earlier ones.
    pub(super) async fn restore_selected_nodes(&self) {
        if PROFILE_SELECTIONS_PENDING_COMMIT
            .try_with(|pending| *pending)
            .unwrap_or(false)
        {
            return;
        }
        crate::config::profiles::restore_selected_nodes().await;
    }
}

const SIDECAR_READINESS_INTERVAL: std::time::Duration = std::time::Duration::from_millis(100);
const SIDECAR_READINESS_PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(400);
const SIDECAR_OUTPUT_DRAIN_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(200);

async fn poll_sidecar_readiness<F, Fut>(
    max_attempts: usize,
    retry_delay: std::time::Duration,
    mut probe: F,
) -> Result<()>
where
    F: FnMut() -> Fut + Send,
    Fut: std::future::Future<Output = Result<()>> + Send,
{
    let attempts = NonZeroUsize::new(max_attempts)
        .context("sidecar readiness was configured with no attempts")
        .context("Mihomo API did not become ready")?;
    retry(RetryPolicy::fixed(attempts, retry_delay), |attempt| {
        let future = probe();
        async move {
            future.await.map_err(|error| {
                logging!(
                    debug,
                    Type::Core,
                    "sidecar readiness probe {}/{} failed: {error:#}",
                    attempt + 1,
                    max_attempts
                );
                RetryError::Retry(error)
            })
        }
    })
    .await
    .context("Mihomo API did not become ready")
}

fn should_clear_terminated_sidecar(
    running_mode: &RunningMode,
    current_generation: Option<u64>,
    terminated_generation: u64,
) -> bool {
    matches!(running_mode, RunningMode::Sidecar) && current_generation == Some(terminated_generation)
}

type ShareExitResult = fn(Result<(), JoinError>) -> Result<(), Arc<JoinError>>;
type SidecarExit = Shared<Map<JoinHandle<()>, ShareExitResult>>;

fn share_exit(exit: JoinHandle<()>) -> SidecarExit {
    let share_error: ShareExitResult = |result| result.map_err(Arc::new);
    exit.map(share_error).shared()
}

#[derive(Debug, Default)]
pub(super) struct SidecarSession {
    process: Option<SidecarProcess>,
    exit: Option<SidecarExit>,
}

type KillReply = oneshot::Sender<std::io::Result<()>>;
type KillRequest = oneshot::Sender<KillReply>;

#[derive(Debug)]
struct SidecarKillHandle {
    pid: u32,
    sender: parking_lot::Mutex<Option<KillRequest>>,
}

impl SidecarKillHandle {
    const fn new(pid: u32, sender: KillRequest) -> Self {
        Self {
            pid,
            sender: parking_lot::Mutex::new(Some(sender)),
        }
    }

    const fn pid(&self) -> u32 {
        self.pid
    }

    async fn kill(&self) -> Result<()> {
        let sender = self.sender.lock().take();
        let Some(sender) = sender else {
            return Ok(());
        };
        let (result_tx, result_rx) = oneshot::channel();
        if sender.send(result_tx).is_err() {
            return Ok(());
        }
        match result_rx.await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(error)) => Err(error.into()),
            Err(_) => Ok(()),
        }
    }
}

#[derive(Debug)]
struct SidecarProcess {
    generation: u64,
    kill: SidecarKillHandle,
    #[cfg(target_os = "windows")]
    job: OwnedHandle,
}

async fn drain_sidecar_output<R>(reader: R)
where
    R: AsyncRead + Unpin,
{
    let mut reader = BufReader::new(reader);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf).await {
            Ok(0) => break,
            Ok(_) => {
                if buf.last() == Some(&b'\n') {
                    buf.pop();
                    if buf.last() == Some(&b'\r') {
                        buf.pop();
                    }
                }
                let message = String::from_utf8_lossy_owned(std::mem::take(&mut buf));
                Logger::global().writer_sidecar_log(Level::Error, &message);
                CLASH_LOGGER.append_log(message);
            }
            Err(error) => {
                logging!(warn, Type::Core, "failed to read sidecar output: {error}");
                break;
            }
        }
    }
}

fn format_termination_message(status: std::io::Result<std::process::ExitStatus>) -> String {
    match status {
        Ok(status) => {
            if let Some(code) = status.code() {
                return format!("Process terminated with code: {code}");
            }
            #[cfg(unix)]
            {
                use std::os::unix::process::ExitStatusExt as _;
                if let Some(signal) = status.signal() {
                    return format!("Process terminated by signal: {signal}");
                }
            }
            String::from("Process terminated")
        }
        Err(error) => format!("Process terminated (wait error: {error})"),
    }
}

async fn monitor_sidecar_process(
    mut child: tokio::process::Child,
    core_readiness_generation: u64,
    terminated: oneshot::Sender<()>,
    kill_rx: oneshot::Receiver<KillReply>,
) {
    let stdout_drain = child.stdout.take().map(|out| tokio::spawn(drain_sidecar_output(out)));
    let stderr_drain = child.stderr.take().map(|err| tokio::spawn(drain_sidecar_output(err)));
    let mut kill_rx = Some(kill_rx);

    let status = loop {
        tokio::select! {
            status = child.wait() => break status,
            kill_request = async {
                match kill_rx.as_mut() {
                    Some(rx) => rx.await,
                    None => std::future::pending().await,
                }
            }, if kill_rx.is_some() => {
                kill_rx = None;
                if let Ok(reply) = kill_request {
                    let result = child.start_kill();
                    let _ = reply.send(result);
                    break child.wait().await;
                }
            }
        }
    };

    let stdout_abort = stdout_drain.as_ref().map(JoinHandle::abort_handle);
    let stderr_abort = stderr_drain.as_ref().map(JoinHandle::abort_handle);
    let drain = async {
        if let Some(task) = stdout_drain {
            let _ = task.await;
        }
        if let Some(task) = stderr_drain {
            let _ = task.await;
        }
    };
    // Bound post-exit draining in case a descendant inherited the stdio pipes.
    if tokio::time::timeout(SIDECAR_OUTPUT_DRAIN_TIMEOUT, drain).await.is_err() {
        if let Some(handle) = stdout_abort {
            handle.abort();
        }
        if let Some(handle) = stderr_abort {
            handle.abort();
        }
    }

    let _ = terminated.send(());
    let manager = CoreManager::global();
    let _ = manager.invalidate_core_readiness_if(core_readiness_generation);
    let message = format_termination_message(status);
    Logger::global().writer_sidecar_log(Level::Info, &message);
    CLASH_LOGGER.clear_logs();
    manager.clear_terminated_sidecar(core_readiness_generation).await;
}

#[cfg(target_os = "windows")]
use {
    std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle},
    windows_sys::Win32::{
        Foundation::HANDLE,
        System::{
            JobObjects::{
                AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
            },
            Threading::{OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_SET_QUOTA, PROCESS_TERMINATE},
        },
    },
};

impl CoreManager {
    pub async fn get_clash_logs(&self) -> Result<Vec<String>> {
        match *self.get_running_mode() {
            RunningMode::Service => service::get_clash_logs_by_service().await,
            RunningMode::Sidecar => Ok(CLASH_LOGGER.get_logs()),
            RunningMode::NotRunning => Ok(Vec::new()),
        }
    }

    #[tracing::instrument(skip_all, level = "info", fields(pid = tracing::field::Empty))]
    pub(super) async fn start_core_by_sidecar(&self) -> Result<()> {
        self.wait_for_sidecar_exit().await?;
        let execution = clash_verge_service_ipc::execution::reserve_sidecar()
            .await
            .inspect_err(service::record_residual_service)
            .map_err(explain_core_occupancy)?;
        self.core_stopped();

        let sidecar_ipc = dirs::sidecar_ipc_path()?;
        handle::Handle::mihomo().update_socket_path(dirs::path_to_str(&sidecar_ipc)?.to_owned())?;
        #[cfg(target_os = "windows")]
        let config_file = if crate::core::runstate::RUN_STATE.state().is_admin {
            Config::generate_file().await?
        } else {
            // Reconciliation persists the preference later; the first spawn must already have TUN off.
            let runtime = Config::runtime_snapshot().await?;
            let yaml = sidecar_config_without_tun(runtime.config()?, &runtime.yaml)?;
            Config::write_runtime_file(&yaml).await?
        };
        #[cfg(not(target_os = "windows"))]
        let config_file = Config::generate_file().await?;
        let clash_core = Config::verge().await.latest_arc().get_valid_clash_core();
        let config_dir = dirs::app_home_dir()?;
        #[cfg(unix)]
        discard_unwritable_core_cache(&config_dir);

        let mut command = super::core_command(clash_core.as_str())
            .map_err(|error| anyhow::anyhow!("failed to build sidecar command for core {clash_core:?}: {error:#}"))?;
        command
            .args([
                "-d",
                dirs::path_to_str(&config_dir)?,
                "-f",
                dirs::path_to_str(&config_file)?,
                if cfg!(windows) {
                    "-ext-ctl-pipe"
                } else {
                    "-ext-ctl-unix"
                },
                dirs::path_to_str(&sidecar_ipc)?,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        command.env(
            "LISTEN_NAMEDPIPE_SDDL",
            crate::core::owner_identity::current_user_pipe_sddl()?,
        );
        #[cfg(unix)]
        // SAFETY: libc::umask is async-signal-safe and has no preconditions.
        unsafe {
            command.pre_exec(|| {
                libc::umask(0o077);
                Ok(())
            });
        }
        let mut child = command.spawn().map_err(|error| {
            anyhow::anyhow!(
                "failed to start sidecar core {clash_core:?} with config {} and data directory {}: {error:#}",
                config_file.display(),
                config_dir.display()
            )
        })?;
        let Some(pid) = child.id() else {
            let _ = child.start_kill();
            anyhow::bail!("failed to obtain process ID for spawned sidecar core {clash_core:?}");
        };
        let (terminated, termination) = oneshot::channel();
        let exit = execution.release_after_exit(pid, termination);
        self.sidecar.lock().exit = Some(share_exit(exit));
        #[cfg(target_os = "windows")]
        let job = match create_and_assign_sidecar_job(pid) {
            Ok(job) => job,
            Err(job_error) => {
                let error = match child.start_kill() {
                    Ok(()) => job_error,
                    Err(kill_error) => anyhow::anyhow!(
                        "failed to configure Job Object for sidecar PID {pid}: \
                        {job_error:#}; failed to terminate child: {kill_error:#}"
                    ),
                };

                logging!(error, Type::Core, "Failed to start sidecar: {error:#}");
                return Err(error);
            }
        };

        tracing::Span::current().record("pid", pid);

        // Drain stdout and stderr from the moment the sidecar starts so the core never stalls on a
        // full pipe before it creates the API socket.
        let core_readiness_generation = self.mark_core_ready();
        let (kill_tx, kill_rx) = oneshot::channel();
        let kill_handle = SidecarKillHandle::new(pid, kill_tx);
        AsyncHandler::spawn(move || monitor_sidecar_process(child, core_readiness_generation, terminated, kill_rx));

        let readiness = poll_sidecar_readiness(SIDECAR_READINESS_ATTEMPTS, SIDECAR_READINESS_INTERVAL, || async {
            tokio::time::timeout(SIDECAR_READINESS_PROBE_TIMEOUT, async {
                handle::Handle::mihomo().get_version().await
            })
            .await
            .context("Mihomo readiness probe timed out")??;
            Ok(())
        })
        .await;
        if let Err(readiness_error) = readiness {
            proxy_control::stop_guard().await;
            self.core_stopped();
            return match kill_handle.kill().await {
                Ok(()) => Err(readiness_error),
                Err(kill_error) => Err(anyhow::anyhow!(
                    "{readiness_error:#}; failed to terminate unready sidecar PID {pid}: {kill_error:#}"
                )),
            };
        }

        self.sidecar.lock().process = Some(SidecarProcess {
            generation: core_readiness_generation,
            kill: kill_handle,
            #[cfg(target_os = "windows")]
            job,
        });
        self.core_started(RunningMode::Sidecar);
        self.restore_selected_nodes().await;

        Ok(())
    }

    /// Terminates the sidecar after its caller has successfully cleared the
    /// system proxy.
    pub(super) async fn stop_core_by_sidecar_unprepared(&self) -> Result<()> {
        let process = self.sidecar.lock().process.take();
        if let Some(process) = process {
            let pid = process.kill.pid();
            #[cfg(target_os = "windows")]
            drop(process.job);

            if let Err(error) = process.kill.kill().await {
                logging!(warn, Type::Core, "failed to terminate sidecar PID {pid}: {error:#}");
            }
        }
        let result = self.wait_for_sidecar_exit().await;
        self.core_stopped();
        result
    }

    async fn wait_for_sidecar_exit(&self) -> Result<()> {
        // The lifecycle lock serializes callers. Keep a receipt in the session across timeouts.
        let exit = self.sidecar.lock().exit.clone();
        if let Some(exit) = exit {
            tokio::time::timeout(std::time::Duration::from_secs(5), exit)
                .await
                .context("Sidecar has not exited; core handoff is blocked")?
                .context("Sidecar exit monitoring failed")?;
            self.sidecar.lock().exit.take();
        }
        Ok(())
    }

    pub(super) async fn start_core_by_service(&self) -> Result<()> {
        self.core_starting();
        let runtime = Config::runtime_snapshot().await?;
        Config::write_runtime_file(&runtime.yaml).await?;

        self.start_core_by_service_with_config(&runtime).await
    }

    #[tracing::instrument(skip_all, level = "info")]
    pub(super) async fn start_core_by_service_with_config(&self, runtime: &RuntimeSnapshot) -> Result<()> {
        // 交接时等待 sidecar 释放 ext-controller 通道。
        #[cfg(target_os = "windows")]
        {
            use crate::constants::timing;
            retry_service_start(timing::SERVICE_START_RETRIES, timing::SERVICE_START_RETRY_DELAY, || {
                service::run_core_by_service(runtime)
            })
            .await?;
            self.mark_core_ready();
            self.core_started(RunningMode::Service);
            self.restore_selected_nodes().await;
            service::request_runtime_provider_sync(timing::RUNTIME_PROVIDER_SYNC_DELAY);
            Ok(())
        }

        #[cfg(not(target_os = "windows"))]
        {
            service::run_core_by_service(runtime).await?;
            self.mark_core_ready();
            self.core_started(RunningMode::Service);
            self.restore_selected_nodes().await;
            service::request_runtime_provider_sync(crate::constants::timing::RUNTIME_PROVIDER_SYNC_DELAY);
            Ok(())
        }
    }

    pub(super) async fn stop_core_by_service(&self) -> Result<()> {
        service::stop_core_by_service().await?;
        self.core_stopped();
        Ok(())
    }

    async fn clear_terminated_sidecar(&self, terminated_generation: u64) {
        let _life = self.lifecycle_lock.lock().await;
        let process = {
            let mut session = self.sidecar.lock();
            let current = session.process.as_ref().map(|process| process.generation);
            if !should_clear_terminated_sidecar(&self.get_running_mode(), current, terminated_generation) {
                return;
            }
            session.process.take()
        };
        drop(process);
        proxy_control::stop_guard().await;
        self.core_stopped();
        #[cfg(target_os = "macos")]
        crate::utils::resolve::dns::sync_public_dns().await;
    }
}

/// Drops a `cache.db` the current user cannot write before handing the directory to the core.
///
/// mihomo keeps `profile.store-selected` in `cache.db` inside its data directory. Service builds
/// before the runtime staging rework ran the core as root against this same directory without a
/// umask, leaving the file as `root:staff 0644`: still readable, so the core loads stale
/// selections, but never writable again, so it silently stops recording new ones. Nothing
/// repairs it either, because the service-side cleanup only runs inside the service. Removing it
/// lets the core recreate the cache under the current user; the fake-ip leases and frozen
/// selections that go with it could not be updated anyway.
#[cfg(unix)]
fn discard_unwritable_core_cache(config_dir: &Path) {
    let cache = config_dir.join("cache.db");
    // Appending neither creates nor truncates, so this only asks whether a write would be allowed.
    match std::fs::OpenOptions::new().append(true).open(&cache) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            // Unlinking is governed by the directory, which the current user owns.
            match std::fs::remove_file(&cache) {
                Ok(()) => logging!(
                    info,
                    Type::Core,
                    "Discarded a core cache the current user cannot write: {}",
                    cache.display()
                ),
                Err(error) => logging!(
                    warn,
                    Type::Core,
                    "Failed to discard the unwritable core cache {}: {error}",
                    cache.display()
                ),
            }
        }
        Err(error) => logging!(
            warn,
            Type::Core,
            "Failed to probe the core cache {}: {error}",
            cache.display()
        ),
    }
}

#[cfg(all(test, unix))]
mod core_cache_tests {
    use super::discard_unwritable_core_cache;
    use std::os::unix::fs::PermissionsExt as _;

    fn scratch(name: &str) -> anyhow::Result<std::path::PathBuf> {
        let root = std::env::temp_dir().join(format!("clash-phoenix-core-cache-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root)?;
        Ok(root)
    }

    #[test]
    fn an_unwritable_cache_is_discarded() -> anyhow::Result<()> {
        // root ignores the permission bits, so the probe cannot fail there.
        if unsafe { libc::geteuid() } == 0 {
            return Ok(());
        }
        let root = scratch("unwritable")?;
        let cache = root.join("cache.db");
        std::fs::write(&cache, b"stale")?;
        std::fs::set_permissions(&cache, std::fs::Permissions::from_mode(0o444))?;

        discard_unwritable_core_cache(&root);

        assert!(!cache.exists(), "an unwritable cache must not be handed to the core");
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn a_writable_cache_is_kept() -> anyhow::Result<()> {
        let root = scratch("writable")?;
        let cache = root.join("cache.db");
        std::fs::write(&cache, b"live")?;

        discard_unwritable_core_cache(&root);

        assert_eq!(
            std::fs::read(&cache)?,
            b"live",
            "a writable cache carries the stored selections and must survive"
        );
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn a_missing_cache_is_not_an_error() -> anyhow::Result<()> {
        let root = scratch("missing")?;

        discard_unwritable_core_cache(&root);

        assert!(!root.join("cache.db").exists());
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }
}

#[cfg(test)]
mod readiness_tests {
    use super::{claim_core_readiness_generation, poll_sidecar_readiness, should_clear_terminated_sidecar};
    use crate::core::manager::{CoreManager, RunningMode};
    use std::{
        sync::{
            Arc,
            atomic::{AtomicU64, AtomicUsize, Ordering},
        },
        time::Duration,
    };

    #[test]
    fn core_occupancy_explanation_preserves_the_original_error() {
        for detail in [
            "process verge-mihomo remains after IPC failure; refusing a second core",
            "process verge-mihomo-alpha.exe (PID 123) is still running; refusing a second core",
        ] {
            let error = super::explain_core_occupancy(anyhow::anyhow!(detail));
            assert_eq!(error.to_string(), phoenix_i18n::t!("core.alreadyRunning"));
            assert_eq!(error.root_cause().to_string(), detail);
        }
        let error = super::explain_core_occupancy(anyhow::anyhow!("could not inspect remaining cores"));
        assert_eq!(error.to_string(), "could not inspect remaining cores");
    }

    #[tokio::test]
    async fn sidecar_readiness_poll_is_bounded_and_accepts_a_real_api_response() -> anyhow::Result<()> {
        let attempts = Arc::new(AtomicUsize::new(0));
        let probe_attempts = Arc::clone(&attempts);
        poll_sidecar_readiness(3, Duration::ZERO, move || {
            let attempt = probe_attempts.fetch_add(1, Ordering::SeqCst) + 1;
            async move {
                if attempt == 3 {
                    Ok(())
                } else {
                    Err(anyhow::anyhow!("not ready"))
                }
            }
        })
        .await?;
        assert_eq!(attempts.load(Ordering::SeqCst), 3);

        let failed_attempts = Arc::new(AtomicUsize::new(0));
        let probe_attempts = Arc::clone(&failed_attempts);
        assert!(
            poll_sidecar_readiness(3, Duration::ZERO, move || {
                probe_attempts.fetch_add(1, Ordering::SeqCst);
                async { Err(anyhow::anyhow!("still unavailable")) }
            })
            .await
            .is_err()
        );
        assert_eq!(failed_attempts.load(Ordering::SeqCst), 3);
        Ok(())
    }

    #[test]
    fn only_the_current_sidecar_termination_clears_local_state() {
        assert!(should_clear_terminated_sidecar(&RunningMode::Sidecar, Some(42), 42));
        assert!(!should_clear_terminated_sidecar(&RunningMode::Sidecar, Some(43), 42));
        assert!(!should_clear_terminated_sidecar(&RunningMode::Service, Some(42), 42));
        assert!(!should_clear_terminated_sidecar(&RunningMode::NotRunning, None, 42));
    }

    #[test]
    fn core_readiness_generation_can_only_be_claimed_once() {
        let generation = AtomicU64::new(7);

        assert!(claim_core_readiness_generation(&generation, 7));
        assert_eq!(generation.load(Ordering::Acquire), 8);
        assert!(!claim_core_readiness_generation(&generation, 7));
    }

    #[test]
    fn invalidated_core_readiness_cannot_be_recaptured_from_stale_mode() {
        let manager = CoreManager::isolated();
        manager.mark_core_ready();
        manager.core_started(RunningMode::Service);

        manager.invalidate_core_readiness();

        assert_eq!(*manager.get_running_mode(), RunningMode::Service);
        assert_eq!(manager.current_core_readiness_generation(), None);
    }
}

#[cfg(target_os = "windows")]
fn create_and_assign_sidecar_job(child_pid: u32) -> Result<OwnedHandle> {
    unsafe {
        let raw_job: HANDLE = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if raw_job.is_null() {
            return Err(last_win32_error("CreateJobObjectW failed"));
        }
        let job = OwnedHandle::from_raw_handle(raw_job);
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;

        let set_info_result = SetInformationJobObject(
            job.as_raw_handle() as HANDLE,
            JobObjectExtendedLimitInformation,
            &mut info as *mut _ as *mut _,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        if set_info_result == 0 {
            return Err(last_win32_error("SetInformationJobObject failed"));
        }

        let raw_process_handle = OpenProcess(
            PROCESS_SET_QUOTA | PROCESS_TERMINATE | PROCESS_QUERY_INFORMATION,
            0,
            child_pid,
        );
        if raw_process_handle.is_null() {
            return Err(last_win32_error("OpenProcess failed"));
        }
        let process_handle = OwnedHandle::from_raw_handle(raw_process_handle);

        let assign_result = AssignProcessToJobObject(job.as_raw_handle(), process_handle.as_raw_handle());
        if assign_result == 0 {
            return Err(last_win32_error("AssignProcessToJobObject failed"));
        }

        Ok(job)
    }
}

#[cfg(target_os = "windows")]
fn last_win32_error(operation: &'static str) -> anyhow::Error {
    anyhow::Error::new(std::io::Error::last_os_error()).context(operation)
}

#[cfg(all(test, target_os = "windows"))]
mod sidecar_config_tests {
    use super::sidecar_config_without_tun;
    use crate::config::mihomo_yaml;
    use serde_yaml_ng::Mapping;
    use std::borrow::Cow;

    #[test]
    fn a_sidecar_runs_the_same_configuration_with_tun_off() -> anyhow::Result<()> {
        for tun in [
            "tun: { enable: true, stack: mips }",
            "tun: { stack: mips }",
            "tun: null",
            "{}",
        ] {
            let mut config: Mapping = serde_yaml_ng::from_str(tun)?;
            config.insert("mode".into(), "rule".into());
            let yaml = mihomo_yaml::serialize(&config)?;

            let off: Mapping = serde_yaml_ng::from_str(&sidecar_config_without_tun(&config, &yaml)?)?;

            assert_eq!(off["tun"]["enable"].as_bool(), Some(false), "{tun}");
            assert_eq!(off["mode"], config["mode"], "{tun}");
            let stack = |config: &Mapping| config.get("tun").and_then(|tun| tun.get("stack")).cloned();
            assert_eq!(stack(&off), stack(&config), "{tun}");
        }
        Ok(())
    }

    #[test]
    fn a_configuration_with_tun_off_is_not_serialized_again() -> anyhow::Result<()> {
        let yaml = "tun: { enable: false }";
        let config: Mapping = serde_yaml_ng::from_str(yaml)?;
        assert!(matches!(sidecar_config_without_tun(&config, yaml)?, Cow::Borrowed(same) if same == yaml));
        Ok(())
    }
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::create_and_assign_sidecar_job;
    use anyhow::Result;
    use std::{
        process::{Child, Command, Stdio},
        thread::sleep,
        time::{Duration, Instant},
    };

    // Use ping directly as a long-lived process without a cmd.exe intermediary.
    fn spawn_long_lived() -> Result<Child> {
        let child = Command::new("ping")
            .args(["-n", "999", "127.0.0.1"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        Ok(child)
    }

    fn wait_until_exited(child: &mut Child, timeout: Duration) -> Result<bool> {
        let deadline = Instant::now() + timeout;
        loop {
            if child.try_wait()?.is_some() {
                return Ok(true);
            }
            if Instant::now() >= deadline {
                return Ok(false);
            }
            sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn job_kills_child_on_handle_drop() -> Result<()> {
        let mut child = spawn_long_lived()?;

        let job = create_and_assign_sidecar_job(child.id())?;

        assert!(
            child.try_wait()?.is_none(),
            "child should still be running after being assigned to the job"
        );

        drop(job);

        assert!(
            wait_until_exited(&mut child, Duration::from_secs(5))?,
            "child should be terminated after the job handle is dropped"
        );

        Ok(())
    }

    #[test]
    fn returns_err_for_invalid_pid() {
        // Windows PIDs are multiples of four; this one is effectively impossible.
        let result = create_and_assign_sidecar_job(0xFFFF_FFFC);
        assert!(result.is_err(), "expected Err for a non-existent PID");
    }
}
