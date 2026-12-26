//! Registration of the Service with the operating system, and the elevated tools that change it.

use crate::{core::runstate::PendingAction, utils::dirs};
use anyhow::{Context as _, Result, bail};
use phoenix_logging::{Type, logging};
#[cfg(target_os = "macos")]
use std::sync::LazyLock;
use std::{
    path::{Path, PathBuf},
    process::Command as StdCommand,
};

/// The release installer registers AutoStart.
const SERVICE_NOT_AUTO_STARTED: &str = "the Windows service is stopped and no longer starts with Windows";

pub(crate) fn is_not_auto_started(reason: &str) -> bool {
    // Detection prefixes its own context to the reason.
    reason.contains(SERVICE_NOT_AUTO_STARTED)
}

#[cfg(target_os = "macos")]
fn path_entry_exists_without_follow(path: &Path) -> std::io::Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

#[cfg(target_os = "macos")]
static MACOS_SERVICE_INSTALL_MARKERS: LazyLock<Vec<String>> = LazyLock::new(|| {
    vec![
        format!(
            "/Library/LaunchDaemons/{}.plist",
            clash_verge_service_ipc::MACOS_SERVICE_ID
        ),
        format!(
            "/Library/PrivilegedHelperTools/{}.bundle",
            clash_verge_service_ipc::MACOS_SERVICE_ID
        ),
        "/Library/LaunchDaemons/io.github.clashverge.helper.plist".to_owned(),
        "/Library/PrivilegedHelperTools/io.github.clashverge.helper".to_owned(),
    ]
});

#[cfg(target_os = "macos")]
fn macos_service_install_marker_exists() -> std::io::Result<bool> {
    for marker in MACOS_SERVICE_INSTALL_MARKERS.iter() {
        if path_entry_exists_without_follow(Path::new(&marker))? {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(windows)]
fn open_registered_service() -> Result<Option<windows_service::service::Service>> {
    use windows_service::{
        Error as WindowsServiceError,
        service::ServiceAccess,
        service_manager::{ServiceManager as WindowsServiceManager, ServiceManagerAccess},
    };

    const ERROR_SERVICE_DOES_NOT_EXIST: i32 = 1060;
    let manager = WindowsServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
    match manager.open_service(
        clash_verge_service_ipc::WINDOWS_SERVICE_NAME,
        ServiceAccess::QUERY_STATUS | ServiceAccess::QUERY_CONFIG,
    ) {
        Ok(service) => Ok(Some(service)),
        Err(WindowsServiceError::Winapi(error)) if error.raw_os_error() == Some(ERROR_SERVICE_DOES_NOT_EXIST) => {
            Ok(None)
        }
        Err(error) => Err(error).context("failed to inspect Windows service registration"),
    }
}

#[cfg(windows)]
pub(crate) fn trusted_service_evidence() -> Result<bool> {
    Ok(open_registered_service()?.is_some())
}

/// Why IPC cannot succeed until the service is started again, if it cannot. A starting service,
/// or an AutoStart one the SCM has yet to start this boot, is left to the IPC retries.
#[cfg(windows)]
pub(crate) fn service_stop_reason() -> Result<Option<&'static str>> {
    use windows_service::service::{ServiceExitCode, ServiceStartType, ServiceState};

    const ERROR_SERVICE_NEVER_STARTED: u32 = 1077;
    const NOT_RUNNING: &str = "the Windows service is not running";
    let Some(service) = open_registered_service()? else {
        return Ok(Some(NOT_RUNNING));
    };
    let status = service
        .query_status()
        .context("failed to query Windows service status")?;
    if status.current_state != ServiceState::Stopped {
        return Ok(None);
    }
    if service
        .query_config()
        .context("failed to query Windows service configuration")?
        .start_type
        != ServiceStartType::AutoStart
    {
        return Ok(Some(SERVICE_NOT_AUTO_STARTED));
    }
    Ok((status.exit_code != ServiceExitCode::Win32(ERROR_SERVICE_NEVER_STARTED)).then_some(NOT_RUNNING))
}

#[cfg(target_os = "linux")]
pub(crate) fn trusted_service_evidence() -> Result<bool> {
    // Without systemd, the installer registers an OpenRC script instead of a unit.
    if !Path::new("/run/systemd/system").exists() && Path::new("/run/openrc").exists() {
        return Ok(Path::new("/etc/init.d")
            .join(clash_verge_service_ipc::SERVICE_SLUG)
            .exists());
    }
    let unit = format!("{}.service", clash_verge_service_ipc::SERVICE_SLUG);
    let output = StdCommand::new("systemctl")
        .args(["show", "--property=LoadState", "--value", &unit])
        .output()
        .context("failed to inspect systemd service registration")?;
    if !output.status.success() {
        bail!(
            "systemd service registration probe failed with status {}",
            output.status
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim() != "not-found")
}

#[cfg(target_os = "macos")]
pub(crate) fn trusted_service_evidence() -> Result<bool> {
    macos_service_install_marker_exists().context("failed to inspect launchd service registration")
}

#[cfg(target_os = "macos")]
fn escape_osascript_double_quoted_string(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

#[cfg(target_os = "macos")]
fn shell_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', r"'\''"))
}

fn uninstaller_tool_path(packaged_path: impl FnOnce() -> Result<PathBuf>) -> Result<PathBuf> {
    let uninstall_path = packaged_path()?;
    if !uninstall_path.exists() {
        bail!(format!("uninstaller not found: {uninstall_path:?}"));
    }
    Ok(uninstall_path)
}

#[cfg(target_os = "windows")]
pub(in crate::core) fn run_maybe_elevated(program: &Path, hide_window: bool) -> Result<std::process::ExitStatus> {
    use runas::Command as RunasCommand;
    use std::os::windows::process::CommandExt as _;

    let status = if crate::core::sysinfo::is_process_elevated()? {
        let mut command = StdCommand::new(program);
        if hide_window {
            // 0x08000000 is CREATE_NO_WINDOW, the direct counterpart of runas's show(false).
            command.creation_flags(0x08000000);
        }
        command.status()?
    } else {
        let mut command = RunasCommand::new(program);
        if hide_window {
            command.show(false);
        }
        command.status()?
    };
    Ok(status)
}

fn ensure_uninstall_success(status: &std::process::ExitStatus) -> Result<()> {
    if !status.success() {
        bail!(
            "failed to uninstall service with status {}",
            status.code().unwrap_or(-1)
        );
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn uninstall_service() -> Result<()> {
    logging!(info, Type::Service, "uninstall service");

    let uninstall_path =
        uninstaller_tool_path(|| Ok(dirs::service_path()?.with_file_name("clash-verge-service-uninstall.exe")))?;

    let status = run_maybe_elevated(&uninstall_path, true)?;
    ensure_uninstall_success(&status)
}

#[cfg(target_os = "linux")]
fn uninstall_service() -> Result<()> {
    logging!(info, Type::Service, "uninstall service");

    let uninstall_path =
        uninstaller_tool_path(|| Ok(std::env::current_exe()?.with_file_name("clash-verge-service-uninstall")))?;

    let elevator = crate::utils::help::linux_elevator();
    let status = if linux_running_as_root() {
        StdCommand::new(&uninstall_path).status()?
    } else {
        let result = StdCommand::new(&elevator)
            .arg("--disable-internal-agent")
            .arg(&uninstall_path)
            .status()?;

        // 如果 pkexec 执行失败，回退到 sudo
        if !result.success() && elevator.contains("pkexec") {
            logging!(
                warn,
                Type::Service,
                "pkexec failed with code {}, falling back to sudo",
                result.code().unwrap_or(-1)
            );
            StdCommand::new("sudo").arg(&uninstall_path).status()?
        } else {
            result
        }
    };
    logging!(
        info,
        Type::Service,
        "uninstall status code:{}",
        status.code().unwrap_or(-1)
    );

    ensure_uninstall_success(&status)
}

#[cfg(target_os = "linux")]
fn linux_running_as_root() -> bool {
    // SAFETY: geteuid has no preconditions and always succeeds.
    unsafe { libc::geteuid() == 0 }
}

#[cfg(target_os = "macos")]
fn uninstall_service() -> Result<()> {
    logging!(info, Type::Service, "uninstall service");

    let uninstall_path =
        uninstaller_tool_path(|| Ok(dirs::service_path()?.with_file_name("clash-verge-service-uninstall")))?;

    let uninstall_shell: String = uninstall_path.to_string_lossy().into_owned();

    // phoenix_i18n::sync_locale(Config::verge().await.latest_arc().language.as_deref());

    let prompt = phoenix_i18n::t!("service.adminUninstallPrompt");
    let uninstall_quoted = shell_single_quote(&uninstall_shell);
    let shell = format!("cd /; {uninstall_quoted}");
    let shell = escape_osascript_double_quoted_string(&shell);
    let command = format!(r#"do shell script "{shell}" with administrator privileges with prompt "{prompt}""#);

    // logging!(debug, Type::Service, "uninstall command: {}", command);

    let status = StdCommand::new("osascript").args(["-e", command.as_str()]).status()?;

    ensure_uninstall_success(&status)
}

fn install_service() -> Result<()> {
    use crate::config::IVerge;

    let mut cores = Vec::new();
    for core in IVerge::VALID_CLASH_CORES {
        let path = dirs::clash_core_path(core)?;
        // A core that was never downloaded has nothing to approve.
        if *core == IVerge::BUNDLED_CLASH_CORE || path.is_file() {
            cores.push(clash_verge_service_ipc::management::CoreSource {
                name: format!("{core}{}", std::env::consts::EXE_SUFFIX),
                path,
            });
        }
    }
    invoke_service_install(&cores, false)
}

fn invoke_service_install(cores: &[clash_verge_service_ipc::management::CoreSource], core_only: bool) -> Result<()> {
    let name = format!("clash-verge-service-install{}", std::env::consts::EXE_SUFFIX);
    #[cfg(target_os = "linux")]
    let installer = std::env::current_exe()?.with_file_name(&name);
    #[cfg(not(target_os = "linux"))]
    let installer = dirs::service_path()?.with_file_name(&name);
    #[cfg(unix)]
    // SAFETY: getgid has no preconditions and always succeeds.
    let gid = Some(unsafe { libc::getgid() });
    #[cfg(windows)]
    let gid = None;
    clash_verge_service_ipc::management::install(
        &installer,
        cores,
        core_only,
        gid,
        &phoenix_i18n::t!("service.adminInstallPrompt"),
    )
}

/// Publishes a core into the Service's approved directory through the elevated installer.
///
/// The Service only executes administrator-approved copies from its own directory, never the file
/// beside the app, so a freshly replaced core has to be handed over before a service-mode restart
/// asks for it. The digest pins the exact bytes being attested: it rides the elevated process's
/// command line, which no other local account can alter, so a file swapped on disk after this
/// hash was computed is refused by the installer instead of published.
pub fn stage_approved_core(core_path: &Path) -> Result<()> {
    tokio::task::block_in_place(|| {
        invoke_service_install(
            &[clash_verge_service_ipc::management::CoreSource {
                name: core_path
                    .file_name()
                    .context("core has no filename")?
                    .to_string_lossy()
                    .into_owned(),
                path: core_path.to_path_buf(),
            }],
            true,
        )
    })
}

/// Stages a downloaded core unless the Service already approved these exact bytes.
pub async fn ensure_approved_core(core_path: &Path) -> Result<()> {
    let name = core_path
        .file_name()
        .context("core has no filename")?
        .to_string_lossy()
        .into_owned();
    let source = core_path.to_path_buf();
    let sha256 =
        tokio::task::spawn_blocking(move || clash_verge_service_ipc::management::sha256_file(&source)).await??;
    let required = [clash_verge_service_ipc::CoreRequirement {
        name,
        sha256: Some(sha256),
    }];
    if clash_verge_service_ipc::inspect_installation(&required)
        .await
        .is_ok_and(|status| status.satisfies(&required))
    {
        return Ok(());
    }
    stage_approved_core(core_path)
}

/// Dispatches a privileged platform operation on a blocking thread.
pub(crate) fn run_privileged_service_action(action: PendingAction) -> Result<()> {
    // The installer replaces an existing registration and its cores in one elevation.
    let (operation, label): (fn() -> Result<()>, &'static str) = match action {
        PendingAction::Install => (install_service, "install service"),
        PendingAction::Uninstall => (uninstall_service, "uninstall service"),
        PendingAction::Reinstall => (install_service, "reinstall service"),
        PendingAction::ForceReinstall => (install_service, "force reinstall service"),
    };
    tokio::task::block_in_place(operation).with_context(|| format!("{label} failed"))
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    #[test]
    fn legacy_socket_alone_is_not_install_evidence() {
        assert!(
            !super::MACOS_SERVICE_INSTALL_MARKERS
                .iter()
                .any(|marker| marker == "/tmp/verge/clash-verge-service.sock")
        );
    }
}
