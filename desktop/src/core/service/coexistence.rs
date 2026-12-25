//! Keeps Phoenix from disturbing another client of the shared Service.
//!
//! The Service identifies owners by OS account and every start replaces the running core, so
//! Clash Verge under the same account is indistinguishable from Phoenix by owner. Only the session
//! token of the start that launched a core tells whose it is.

use crate::{
    core::{
        manager::{CoreManager, RunningMode},
        owner_identity::current_owner_credentials,
        runstate::PendingAction,
    },
    utils::{
        dirs::{self, PathBufExec as _},
        help,
    },
};
use anyhow::{Context as _, Result, bail};
use clash_verge_service_ipc::{
    OwnerCredentials, OwnerSessionProof, RuntimeFileRequest, SESSION_TOKEN_HEX_LEN, ServiceErrorCode,
};
use phoenix_config_render::runtime_bundle::GEO_ASSETS;
use phoenix_logging::{Type, logging};
use std::{path::Path, time::Duration};

/// A working Service answers these at once, so silence means it needs the repair being asked for.
const INSPECTION_TIMEOUT: Duration = Duration::from_secs(3);

/// A core that Phoenix did not start is running, and starting ours would replace or clash with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::core) struct SharedCoreInUse;

impl std::fmt::Display for SharedCoreInUse {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(
            "a core that Clash Phoenix did not start is running; \
             open Clash Verge, quit it from its tray menu, then retry",
        )
    }
}

impl std::error::Error for SharedCoreInUse {}

pub(super) fn in_use() -> anyhow::Error {
    anyhow::Error::from(SharedCoreInUse).context(phoenix_i18n::t!("core.alreadyRunning").into_owned())
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum CoreOwner {
    Nobody,
    /// Started by the session with this token, including one a crash or lost reply left behind.
    Phoenix(String),
    SomeoneElse,
}

/// Permits the start that will use `proposed_token`, or refuses to replace another client's core.
///
/// The token is recorded before it is used: a start whose reply is lost still launched our core.
pub(super) async fn claim_core_start(credentials: &OwnerCredentials, proposed_token: &str) -> Result<()> {
    let record = dirs::service_session_path()?;
    let mut tokens = Vec::with_capacity(2);
    match core_owner(credentials, &read_tokens(&record).await).await? {
        CoreOwner::Nobody => {}
        CoreOwner::Phoenix(token) => tokens.push(token),
        CoreOwner::SomeoneElse => {
            if other_client().await != OtherClient::Absent {
                return Err(in_use());
            }
            logging!(
                warn,
                Type::Service,
                "replacing a service core left by a client that is no longer installed or running"
            );
        }
    }
    tokens.push(proposed_token.to_owned());
    // Without the record only a later crash recovery is affected, so the start may go ahead.
    if let Err(error) = help::save_yaml_str(&record, &tokens.join("\n"), None).await {
        logging!(warn, Type::Service, "failed to record the service session: {error:#}");
    }
    Ok(())
}

/// Drops the record once the Service confirmed that our core is gone.
pub(super) async fn forget_session() {
    let removed = async { dirs::service_session_path()?.remove_if_exists().await }.await;
    if let Err(error) = removed {
        logging!(
            warn,
            Type::Service,
            "failed to remove the service session record: {error:#}"
        );
    }
}

/// Whether another client under this account now owns the Service, and with it the system proxy.
pub(super) async fn account_was_taken_over() -> bool {
    let status = async {
        let credentials = current_owner_credentials()?;
        clash_verge_service_ipc::get_status(&credentials).await
    };
    tokio::time::timeout(INSPECTION_TIMEOUT, status)
        .await
        .is_ok_and(|reply| {
            reply.is_ok_and(|reply| reply.code == 0 && reply.data.is_some_and(|status| status.is_active))
        })
}

/// Refuses privileged Service changes that would take it away from Clash Verge.
pub(super) async fn ensure_change_allowed(action: PendingAction) -> Result<()> {
    let client = other_client().await;
    if client == OtherClient::Absent {
        return Ok(());
    }
    if matches!(action, PendingAction::Uninstall) {
        return refuse_change(action, client, None);
    }
    let registered = tokio::task::spawn_blocking(super::trusted_service_evidence)
        .await
        .context("service registration probe did not finish")??;
    if !registered {
        return Ok(());
    }
    let shared = tokio::time::timeout(INSPECTION_TIMEOUT, inspect_shared_service()).await;
    refuse_change(action, client, shared.ok().and_then(Result::ok))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SharedService {
    version: String,
    runs_foreign_core: bool,
}

async fn inspect_shared_service() -> Result<SharedService> {
    let version = clash_verge_service_ipc::get_version()
        .await?
        .data
        .context("service did not report its version")?
        .build_version;
    // Our Sidecar holds the machine-wide core reservation, which the Service reports as busy.
    let runs_foreign_core = !matches!(*CoreManager::global().get_running_mode(), RunningMode::Sidecar) && {
        let tokens = read_tokens(&dirs::service_session_path()?).await;
        core_owner(&current_owner_credentials()?, &tokens).await? == CoreOwner::SomeoneElse
    };
    Ok(SharedService {
        version,
        runs_foreign_core,
    })
}

/// `shared` is `None` when the Service could not be inspected.
fn refuse_change(action: PendingAction, client: OtherClient, shared: Option<SharedService>) -> Result<()> {
    if client == OtherClient::Absent {
        return Ok(());
    }
    if matches!(action, PendingAction::Uninstall) {
        bail!(
            "Clash Verge also uses this service; uninstall Clash Verge first, then remove the service if it is still there"
        );
    }
    match shared {
        Some(shared) if shared.runs_foreign_core => Err(in_use()),
        Some(shared) if is_newer(&shared.version, clash_verge_service_ipc::VERSION) => bail!(
            "Clash Verge installed service {}, which is newer than the bundled {}; update Clash Phoenix instead",
            shared.version,
            clash_verge_service_ipc::VERSION
        ),
        // An unreadable Service may still be running the core of a client that is open.
        None if client == OtherClient::Running => {
            bail!("Clash Verge is open and may be using this service; quit it from its tray menu, then retry")
        }
        Some(_) | None => Ok(()),
    }
}

fn is_newer(installed: &str, bundled: &str) -> bool {
    match (semver::Version::parse(installed), semver::Version::parse(bundled)) {
        (Ok(installed), Ok(bundled)) => installed > bundled,
        _ => false,
    }
}

async fn core_owner(credentials: &OwnerCredentials, tokens: &[String]) -> Result<CoreOwner> {
    let busy = clash_verge_service_ipc::inspect_installation(&[])
        .await
        .context("could not tell whether the service is running a core")?
        .core_busy;
    if !busy {
        return Ok(CoreOwner::Nobody);
    }
    let status = clash_verge_service_ipc::get_status(credentials)
        .await
        .context("could not tell whose core the service is running")?;
    if status.code != 0 {
        bail!("service owner status was refused: {} ({})", status.message, status.code);
    }
    let generation = status
        .data
        .filter(|status| status.is_active)
        .and_then(|status| status.active_generation);
    identify_owner(generation, tokens, |session| async move {
        // Any read authenticates the session before it looks at the file.
        let request = RuntimeFileRequest {
            destination: GEO_ASSETS[0].to_owned(),
            offset: u64::MAX,
        };
        let reply = clash_verge_service_ipc::read_runtime_file(credentials, &session, &request).await?;
        session_was_accepted(reply.code, &reply.message)
    })
    .await
}

/// `generation` is the busy Service's active session under this account, if it has one.
async fn identify_owner<Accepted>(
    generation: Option<u64>,
    tokens: &[String],
    accepts: impl Fn(OwnerSessionProof) -> Accepted,
) -> Result<CoreOwner>
where
    Accepted: Future<Output = Result<bool>>,
{
    let Some(generation) = generation else {
        return Ok(CoreOwner::SomeoneElse);
    };
    for token in tokens {
        let session = OwnerSessionProof {
            generation,
            token: token.clone(),
        };
        if accepts(session).await? {
            return Ok(CoreOwner::Phoenix(token.clone()));
        }
    }
    Ok(CoreOwner::SomeoneElse)
}

fn session_was_accepted(code: u16, message: &str) -> Result<bool> {
    // The file itself is irrelevant, so a refusal about it also proves the session.
    if code == 0 || code == ServiceErrorCode::InvalidRuntimeAsset as u16 {
        return Ok(true);
    }
    if code == ServiceErrorCode::StaleOwnerSession as u16 || code == ServiceErrorCode::NotActive as u16 {
        return Ok(false);
    }
    bail!("service session check was refused: {message} ({code})")
}

async fn read_tokens(record: &Path) -> Vec<String> {
    match tokio::fs::read_to_string(record).await {
        Ok(content) => content
            .lines()
            .filter(|line| line.len() == SESSION_TOKEN_HEX_LEN && line.bytes().all(|byte| byte.is_ascii_hexdigit()))
            .map(str::to_owned)
            .collect(),
        Err(error) => {
            if error.kind() != std::io::ErrorKind::NotFound {
                logging!(
                    warn,
                    Type::Service,
                    "failed to read the service session record: {error}"
                );
            }
            Vec::new()
        }
    }
}

/// Clash Verge's presence on this machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OtherClient {
    Absent,
    Installed,
    Running,
}

async fn other_client() -> OtherClient {
    let detected = tokio::task::spawn_blocking(|| {
        anyhow::Ok(if other_client_is_running()? {
            OtherClient::Running
        } else if other_client_is_installed() {
            OtherClient::Installed
        } else {
            OtherClient::Absent
        })
    })
    .await;
    match detected.map_err(anyhow::Error::from).flatten() {
        Ok(client) => client,
        Err(error) => {
            logging!(warn, Type::Service, "cannot rule out a running Clash Verge: {error:#}");
            OtherClient::Running
        }
    }
}

/// Matches Clash Verge's own executables, never the service or core it shares with Phoenix.
fn is_other_client_process(executable: &str) -> bool {
    let name = executable.rsplit(['/', '\\']).next().unwrap_or(executable);
    let stem = match name.len().checked_sub(4).and_then(|at| name.split_at_checked(at)) {
        Some((stem, extension)) if extension.eq_ignore_ascii_case(".exe") => stem,
        _ => name,
    };
    stem.eq_ignore_ascii_case("clash-verge") || stem.eq_ignore_ascii_case("Clash Verge")
}

#[cfg(windows)]
fn other_client_is_running() -> Result<bool> {
    use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
    use windows_sys::Win32::{
        Foundation::{ERROR_NO_MORE_FILES, INVALID_HANDLE_VALUE},
        System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
        },
    };

    // SAFETY: the call takes no pointers and its result is checked before use.
    let raw = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if raw == INVALID_HANDLE_VALUE {
        return Err(std::io::Error::last_os_error()).context("cannot list running processes");
    }
    // SAFETY: raw is a valid handle owned by nothing else.
    let snapshot = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    // SAFETY: snapshot is live and entry carries its own size, as both calls require.
    let mut found = unsafe { Process32FirstW(snapshot.as_raw_handle(), &mut entry) };
    while found != 0 {
        let length = entry
            .szExeFile
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(entry.szExeFile.len());
        if is_other_client_process(&String::from_utf16_lossy(&entry.szExeFile[..length])) {
            return Ok(true);
        }
        // SAFETY: as above.
        found = unsafe { Process32NextW(snapshot.as_raw_handle(), &mut entry) };
    }
    let error = std::io::Error::last_os_error();
    if error.raw_os_error() != Some(ERROR_NO_MORE_FILES as i32) {
        return Err(error).context("the list of running processes is incomplete");
    }
    Ok(false)
}

#[cfg(target_os = "linux")]
fn other_client_is_running() -> Result<bool> {
    for entry in std::fs::read_dir("/proc").context("cannot list running processes")? {
        // Processes may exit during the scan.
        if let Ok(entry) = entry
            && let Ok(name) = std::fs::read_to_string(entry.path().join("comm"))
            && is_other_client_process(name.trim_end())
        {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(target_os = "macos")]
fn other_client_is_running() -> Result<bool> {
    let output = std::process::Command::new("ps")
        .args(["-axo", "comm="])
        .output()
        .context("cannot list running processes")?;
    anyhow::ensure!(output.status.success(), "cannot list running processes");
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .any(|line| is_other_client_process(line.trim_end())))
}

#[cfg(windows)]
fn other_client_is_installed() -> bool {
    use winreg::{
        RegKey,
        enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY},
    };

    const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Clash Verge";
    [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER].into_iter().any(|root| {
        [KEY_WOW64_64KEY, KEY_WOW64_32KEY].into_iter().any(|view| {
            match RegKey::predef(root).open_subkey_with_flags(UNINSTALL_KEY, KEY_READ | view) {
                Ok(_) => true,
                Err(error) => error.kind() != std::io::ErrorKind::NotFound,
            }
        })
    })
}

#[cfg(target_os = "linux")]
fn other_client_is_installed() -> bool {
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|directory| directory.join("clash-verge").is_file()))
        || Path::new("/usr/bin/clash-verge").is_file()
}

#[cfg(target_os = "macos")]
fn other_client_is_installed() -> bool {
    const BUNDLE: &str = "Applications/Clash Verge.app";
    Path::new("/").join(BUNDLE).exists() || ::dirs::home_dir().is_some_and(|home| home.join(BUNDLE).exists())
}

#[cfg(test)]
#[allow(clippy::expect_used, reason = "tests assert by panicking")]
mod tests {
    use super::{
        CoreOwner, OtherClient, PendingAction, SharedCoreInUse, SharedService, identify_owner, is_newer,
        is_other_client_process, read_tokens, refuse_change, session_was_accepted,
    };
    use clash_verge_service_ipc::{ServiceErrorCode, VERSION};

    fn token(digit: &str) -> String {
        digit.repeat(64)
    }

    async fn owner_of(generation: Option<u64>, running: &str, recorded: &[String]) -> CoreOwner {
        identify_owner(generation, recorded, |session| async move {
            Ok(Some(session.generation) == generation && session.token == running)
        })
        .await
        .expect("the scripted service always answers")
    }

    #[tokio::test]
    async fn only_a_recorded_session_token_makes_a_running_core_ours() {
        let (crashed, unanswered, foreign) = (token("a"), token("b"), token("c"));
        let recorded = [crashed.clone(), unanswered.clone()];

        assert_eq!(
            owner_of(Some(7), &crashed, &recorded).await,
            CoreOwner::Phoenix(crashed.clone())
        );
        assert_eq!(
            owner_of(Some(8), &unanswered, &recorded).await,
            CoreOwner::Phoenix(unanswered)
        );
        // Same account, same owner key: this is Clash Verge's core.
        assert_eq!(owner_of(Some(9), &foreign, &recorded).await, CoreOwner::SomeoneElse);
        assert_eq!(owner_of(Some(9), &foreign, &[]).await, CoreOwner::SomeoneElse);
        // Busy without a session of this account: another account, or a Sidecar.
        assert_eq!(owner_of(None, &crashed, &recorded).await, CoreOwner::SomeoneElse);
    }

    #[tokio::test]
    async fn an_unanswered_ownership_check_is_not_a_verdict() {
        let result = identify_owner(Some(7), &[token("a")], |_| async { anyhow::bail!("pipe closed") }).await;
        assert!(result.is_err());

        assert!(session_was_accepted(0, "").expect("accepted"));
        assert!(session_was_accepted(ServiceErrorCode::InvalidRuntimeAsset as u16, "").expect("accepted"));
        assert!(!session_was_accepted(ServiceErrorCode::StaleOwnerSession as u16, "").expect("stale"));
        assert!(session_was_accepted(ServiceErrorCode::UnauthorizedOwner as u16, "").is_err());
    }

    #[tokio::test]
    async fn a_damaged_session_record_yields_no_tokens() -> anyhow::Result<()> {
        let root = std::env::temp_dir().join(format!("clash-phoenix-session-{}", std::process::id()));
        std::fs::create_dir_all(&root)?;
        let record = root.join("record");
        assert!(read_tokens(&record).await.is_empty());
        std::fs::write(&record, format!("{}\nshort\n{}\n", token("a"), token("z")))?;
        assert_eq!(read_tokens(&record).await, [token("a")]);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn privileged_changes_never_take_the_service_from_clash_verge() {
        let shared = |version: &str, runs_foreign_core| {
            Some(SharedService {
                version: version.to_owned(),
                runs_foreign_core,
            })
        };
        let installs = [
            PendingAction::Install,
            PendingAction::Reinstall,
            PendingAction::ForceReinstall,
        ];

        for client in [OtherClient::Installed, OtherClient::Running] {
            assert!(refuse_change(PendingAction::Uninstall, client, None).is_err());
            for action in installs {
                let busy = refuse_change(action, client, shared(VERSION, true)).expect_err("its core is running");
                assert!(busy.downcast_ref::<SharedCoreInUse>().is_some());
                assert!(refuse_change(action, client, shared("999.0.0", false)).is_err());
                assert!(refuse_change(action, client, shared(VERSION, false)).is_ok());
            }
        }
        // A broken service stays repairable unless an open client may still depend on it.
        assert!(refuse_change(PendingAction::ForceReinstall, OtherClient::Installed, None).is_ok());
        assert!(refuse_change(PendingAction::ForceReinstall, OtherClient::Running, None).is_err());

        for action in installs.into_iter().chain([PendingAction::Uninstall]) {
            assert!(refuse_change(action, OtherClient::Absent, None).is_ok());
        }
    }

    #[test]
    fn versions_compare_numerically_and_unknown_ones_do_not_block_repair() {
        assert!(is_newer("2.10.0", "2.8.2"));
        assert!(!is_newer("2.8.2", "2.8.2"));
        assert!(!is_newer("2.7.9", "2.8.2"));
        assert!(!is_newer("unknown", "2.8.2"));
    }

    #[test]
    fn shared_and_phoenix_processes_are_not_mistaken_for_clash_verge() {
        for name in [
            "clash-verge.exe",
            "Clash Verge.EXE",
            "clash-verge",
            "/Applications/Clash Verge.app/Contents/MacOS/clash-verge",
        ] {
            assert!(is_other_client_process(name), "{name}");
        }
        for name in [
            "clash-verge-service.exe",
            "clash-verge-ser",
            "verge-mihomo.exe",
            "clash-phoenix.exe",
            "",
            "é.exe",
        ] {
            assert!(!is_other_client_process(name), "{name}");
        }
    }
}
