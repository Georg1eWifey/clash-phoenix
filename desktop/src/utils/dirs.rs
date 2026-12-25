use crate::core::{CoreManager, manager::RunningMode};
use anyhow::Result;
use phoenix_logging::{Type, logging};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[cfg(not(debug_assertions))]
pub static APP_ID: &str = "io.github.georg1ewifey.clash-phoenix";
#[cfg(not(debug_assertions))]
pub static BACKUP_DIR: &str = "clash-phoenix-backup";

#[cfg(debug_assertions)]
pub static APP_ID: &str = "io.github.georg1ewifey.clash-phoenix.dev";
#[cfg(debug_assertions)]
pub static BACKUP_DIR: &str = "clash-phoenix-backup-dev";

pub static CLASH_CONFIG: &str = "config.yaml";
pub static VERGE_CONFIG: &str = "verge.yaml";
pub static PROFILE_YAML: &str = "profiles.yaml";
pub static CLASH_VERGE_APP_ID: &str = "io.github.clash-verge-rev.clash-verge-rev";
/// Marks that the one-shot raise of too-short auto-update intervals has already run.
pub static UPDATE_INTERVAL_MIGRATED: &str = ".update-interval-migrated";
/// Marks that the one-shot Clash Verge import prompt has already been handled.
pub static CLASH_VERGE_IMPORT_MARKER: &str = ".clash-verge-import";

/// Phoenix has its own data root. Profile and backup file formats stay compatible.
pub fn app_home_dir() -> Result<PathBuf> {
    #[cfg(feature = "ui-test")]
    if let Some(path) = std::env::var_os("CVR_UI_TEST_HOME") {
        anyhow::ensure!(Path::new(&path).is_absolute(), "UI test home must be absolute");
        return Ok(PathBuf::from(path));
    }
    ::dirs::data_dir()
        .map(|root| root.join(APP_ID))
        .ok_or_else(|| anyhow::anyhow!("Failed to get the app home directory"))
}

pub fn preinit_app_data_dir() -> Result<PathBuf> {
    app_home_dir()
}

pub fn app_resources_dir() -> Result<PathBuf> {
    let executable = std::env::current_exe()?;
    let directory = executable
        .parent()
        .ok_or_else(|| anyhow::anyhow!("no executable directory"))?;
    #[cfg(target_os = "macos")]
    if directory.ends_with("Contents/MacOS") {
        return Ok(directory.join("../Resources/resources"));
    }
    #[cfg(target_os = "linux")]
    if directory.ends_with("usr/bin") {
        return Ok(directory.join("../lib/clash-phoenix/resources"));
    }
    Ok(directory.join("resources"))
}

pub fn app_profiles_dir() -> Result<PathBuf> {
    Ok(app_home_dir()?.join("profiles"))
}

pub fn app_icons_dir() -> Result<PathBuf> {
    Ok(app_home_dir()?.join("icons"))
}

pub fn find_target_icons(target: &str) -> Result<Option<String>> {
    let icons_dir = app_icons_dir()?;
    let icon_path = fs::read_dir(&icons_dir)?
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .find(|path| {
            let prefix_matches = path
                .file_prefix()
                .and_then(|p| p.to_str())
                .is_some_and(|prefix| prefix.starts_with(target));
            let ext_matches = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("ico") || ext.eq_ignore_ascii_case("png"));
            prefix_matches && ext_matches
        });

    icon_path.map(|path| path_to_str(&path).map(|s| s.into())).transpose()
}

/// Downloaded cores sit beside the app home, which is the core's own home dir and writable by subscriptions.
pub fn clash_core_path(core: &str) -> Result<PathBuf> {
    anyhow::ensure!(
        crate::config::IVerge::VALID_CLASH_CORES.contains(&core),
        "invalid clash core: {core}"
    );
    let name = format!("{core}{}", std::env::consts::EXE_SUFFIX);
    if core == crate::config::IVerge::BUNDLED_CLASH_CORE {
        Ok(std::env::current_exe()?.with_file_name(name))
    } else {
        ::dirs::data_dir()
            .map(|root| root.join(format!("{APP_ID}-cores")).join(name))
            .ok_or_else(|| anyhow::anyhow!("Failed to get the core directory"))
    }
}

/// Earlier versions bundled every core beside the app, and an in-place Windows upgrade leaves it there.
pub fn adopt_legacy_core(core: &str) -> Result<()> {
    let target = clash_core_path(core)?;
    let legacy = std::env::current_exe()?.with_file_name(format!("{core}{}", std::env::consts::EXE_SUFFIX));
    anyhow::ensure!(legacy.is_file(), "no bundled copy of {core}");
    if let Some(directory) = target.parent() {
        fs::create_dir_all(directory)?;
    }
    // Renamed into place so an interrupted copy never counts as an installed core.
    let staged = target.with_extension("tmp");
    fs::copy(legacy, &staged)?;
    fs::rename(staged, target)?;
    Ok(())
}

pub fn app_logs_dir() -> Result<PathBuf> {
    Ok(app_home_dir()?.join("logs"))
}

#[cfg(target_os = "macos")]
pub fn service_logs_root_dir() -> Result<PathBuf> {
    Ok(app_home_dir()?.join("service-logs"))
}

#[cfg(not(target_os = "macos"))]
pub fn service_logs_root_dir() -> Result<PathBuf> {
    app_logs_dir()
}

pub fn app_latest_log() -> Result<PathBuf> {
    Ok(app_logs_dir()?.join("latest.log"))
}

/// The folder local backups are set to live in, whether or not it is there, and whether the
/// user picked it.
pub async fn configured_backup_dir() -> Result<(PathBuf, bool)> {
    let setting = crate::config::Config::verge().await.data_arc().backup_dir.clone();
    Ok(match setting.filter(|dir| !dir.is_empty()) {
        Some(dir) => (PathBuf::from(dir.as_str()), true),
        None => (app_home_dir()?.join(BACKUP_DIR), false),
    })
}

/// The folder to read and write local backups in.
pub async fn local_backup_dir() -> Result<PathBuf> {
    let (dir, picked) = configured_backup_dir().await?;
    open_backup_folder(dir, picked)
}

/// A picked folder is never created or replaced: it may be on a drive that is not plugged in,
/// and backups must not quietly go somewhere else.
fn open_backup_folder(dir: PathBuf, picked: bool) -> Result<PathBuf> {
    if picked {
        anyhow::ensure!(
            dir.is_absolute() && dir.is_dir(),
            "The backup folder is not available: {}",
            dir.display()
        );
    } else {
        fs::create_dir_all(&dir)?;
    }
    Ok(dir)
}

pub fn clash_path() -> Result<PathBuf> {
    Ok(app_home_dir()?.join(CLASH_CONFIG))
}

pub fn verge_path() -> Result<PathBuf> {
    Ok(app_home_dir()?.join(VERGE_CONFIG))
}

pub fn profiles_path() -> Result<PathBuf> {
    Ok(app_home_dir()?.join(PROFILE_YAML))
}

pub fn update_interval_migrated_path() -> Result<PathBuf> {
    Ok(app_home_dir()?.join(UPDATE_INTERVAL_MIGRATED))
}

pub fn clash_verge_import_marker_path() -> Result<PathBuf> {
    Ok(app_home_dir()?.join(CLASH_VERGE_IMPORT_MARKER))
}

/// Data folder of Clash Verge Rev. Under `ui-test` with `CVR_UI_TEST_HOME` set,
/// only `CVR_UI_TEST_VERGE_HOME` is read so tests never reach the real user folder.
pub fn clash_verge_home_dir() -> Option<PathBuf> {
    #[cfg(feature = "ui-test")]
    if std::env::var_os("CVR_UI_TEST_HOME").is_some() {
        return std::env::var_os("CVR_UI_TEST_VERGE_HOME")
            .filter(|path| !path.is_empty())
            .map(PathBuf::from);
    }
    ::dirs::data_dir().map(|root| root.join(CLASH_VERGE_APP_ID))
}

/// Tokens of the service sessions whose core may still be running after this process is gone.
pub fn service_session_path() -> Result<PathBuf> {
    Ok(app_home_dir()?.join(".service-session"))
}

#[cfg(target_os = "macos")]
pub fn service_path() -> Result<PathBuf> {
    let res_dir = app_resources_dir()?;
    Ok(res_dir.join("clash-verge-service"))
}

#[cfg(windows)]
pub fn service_path() -> Result<PathBuf> {
    let res_dir = app_resources_dir()?;
    Ok(res_dir.join("clash-verge-service.exe"))
}

pub fn sidecar_log_dir() -> Result<PathBuf> {
    let log_dir = app_logs_dir()?.join("sidecar");
    let _ = std::fs::create_dir_all(&log_dir);

    Ok(log_dir)
}

pub fn service_log_dir() -> Result<PathBuf> {
    let log_dir = service_logs_root_dir()?.join("service");
    let _ = std::fs::create_dir_all(&log_dir);

    Ok(log_dir)
}

pub fn clash_latest_log() -> Result<PathBuf> {
    match *CoreManager::global().get_running_mode() {
        RunningMode::Service => Ok(service_log_dir()?.join("service_latest.log")),
        RunningMode::Sidecar | RunningMode::NotRunning => Ok(sidecar_log_dir()?.join("sidecar_latest.log")),
    }
}

pub fn path_to_str(path: &Path) -> Result<&str> {
    path.to_str()
        .ok_or_else(|| anyhow::anyhow!("failed to get path from {:?}", path))
}

pub fn get_encryption_key() -> Result<Vec<u8>> {
    let app_dir = app_home_dir()?;
    let key_path = app_dir.join(".encryption_key");

    if key_path.exists() {
        fs::read(&key_path).map_err(|e| anyhow::anyhow!("Failed to read encryption key: {}", e))
    } else {
        let mut key = vec![0u8; 32];
        getrandom::fill(&mut key)?;

        if let Some(parent) = key_path.parent() {
            fs::create_dir_all(parent).map_err(|e| anyhow::anyhow!("Failed to create key directory: {}", e))?;
        }
        fs::write(&key_path, &key).map_err(|e| anyhow::anyhow!("Failed to save encryption key: {}", e))?;
        Ok(key)
    }
}

pub fn ipc_path() -> Result<PathBuf> {
    Ok(PathBuf::from(clash_verge_service_ipc::mihomo_ipc_path(
        &crate::core::owner_identity::current_owner_identity()?,
    )))
}

#[cfg(target_os = "macos")]
pub fn sidecar_ipc_path() -> Result<PathBuf> {
    sidecar_ipc_path_for(
        std::path::Path::new(""),
        &crate::core::owner_identity::current_owner_identity()?,
    )
}

#[cfg(not(target_os = "macos"))]
pub fn sidecar_ipc_path() -> Result<PathBuf> {
    Ok(sidecar_ipc_path_for(
        &preinit_app_data_dir()?,
        &crate::core::owner_identity::current_owner_identity()?,
    ))
}

#[cfg(target_os = "linux")]
fn sidecar_ipc_path_for(app_root: &std::path::Path, _identity: &clash_verge_service_ipc::OwnerIdentity) -> PathBuf {
    app_root.join("phoenix-mihomo.sock")
}

#[cfg(target_os = "macos")]
fn sidecar_ipc_path_for(
    _app_root: &std::path::Path,
    _identity: &clash_verge_service_ipc::OwnerIdentity,
) -> Result<PathBuf> {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt as _};

    // SAFETY: A null buffer with size zero asks confstr for the required buffer length.
    let required_len = unsafe { libc::confstr(libc::_CS_DARWIN_USER_TEMP_DIR, std::ptr::null_mut(), 0) };
    if required_len == 0 {
        return Err(anyhow::anyhow!("macOS per-user temporary directory is unavailable"));
    }

    let mut buffer = vec![0_u8; required_len];
    // SAFETY: buffer is writable for buffer.len() bytes, as required by confstr.
    let written = unsafe { libc::confstr(libc::_CS_DARWIN_USER_TEMP_DIR, buffer.as_mut_ptr().cast(), buffer.len()) };
    if written == 0 || written > buffer.len() {
        return Err(anyhow::anyhow!("failed to read macOS per-user temporary directory"));
    }

    let root = std::ffi::CStr::from_bytes_until_nul(&buffer)
        .map_err(|_| anyhow::anyhow!("macOS per-user temporary directory is not NUL-terminated"))?;
    #[cfg(debug_assertions)]
    let filename = "phoenix-mihomo-dev.sock";
    #[cfg(not(debug_assertions))]
    let filename = "phoenix-mihomo.sock";
    let path = PathBuf::from(OsStr::from_bytes(root.to_bytes())).join(filename);

    let path_len = path.as_os_str().as_bytes().len();
    if path_len >= 104 {
        return Err(anyhow::anyhow!(
            "macOS Sidecar IPC path is {path_len} bytes, but sockaddr_un.sun_path requires fewer than 104 bytes: {:?}",
            path,
        ));
    }

    Ok(path)
}

#[cfg(windows)]
fn sidecar_ipc_path_for(_app_root: &std::path::Path, identity: &clash_verge_service_ipc::OwnerIdentity) -> PathBuf {
    PathBuf::from(sidecar_pipe_name(identity, cfg!(debug_assertions)))
}

#[cfg(any(windows, test))]
fn sidecar_pipe_name(identity: &clash_verge_service_ipc::OwnerIdentity, is_dev: bool) -> String {
    #[cfg(feature = "ui-test")]
    if crate::desktop::is_preview() {
        // A UI test may attach to a separately started core on its own pipe.
        return std::env::var("CVR_UI_TEST_CORE_PIPE")
            .unwrap_or_else(|_| format!(r"\\.\pipe\clash-phoenix-ui-test-{}", std::process::id()));
    }
    let flavor = if is_dev { "dev" } else { "release" };
    format!(
        r"\\.\pipe\phoenix-mihomo-sidecar-{flavor}-{}",
        clash_verge_service_ipc::owner_key(identity)
    )
}

#[cfg(all(test, target_os = "linux"))]
mod ipc_tests {
    use super::sidecar_ipc_path_for;
    use clash_verge_service_ipc::OwnerIdentity;
    use std::path::Path;

    #[test]
    fn sidecar_ipc_stays_in_the_app_root() {
        let identity = OwnerIdentity::Unix { uid: 501, gid: 20 };
        let app_root = Path::new("/home/test/.local/share/io.github.georg1ewifey.clash-phoenix");
        let path = sidecar_ipc_path_for(app_root, &identity);

        assert_eq!(path, app_root.join("phoenix-mihomo.sock"));
        assert_ne!(
            path.to_string_lossy(),
            clash_verge_service_ipc::mihomo_ipc_path(&identity)
        );
    }
}

#[cfg(all(test, target_os = "macos"))]
mod ipc_tests {
    use super::sidecar_ipc_path_for;
    use clash_verge_service_ipc::OwnerIdentity;
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt as _, path::Path};

    #[test]
    fn sidecar_ipc_ignores_long_app_root_and_fits_sockaddr_un() -> anyhow::Result<()> {
        let identity = OwnerIdentity::Unix { uid: 501, gid: 20 };
        let app_root = Path::new("/Users/support/Library/Application Support/io.github.georg1ewifey.clash-phoenix.dev");
        let path = sidecar_ipc_path_for(app_root, &identity)?;

        assert!(!path.starts_with(app_root));
        assert!(path.as_os_str().as_bytes().len() < 104);
        #[cfg(debug_assertions)]
        assert_eq!(path.file_name(), Some(OsStr::new("phoenix-mihomo-dev.sock")));
        #[cfg(not(debug_assertions))]
        assert_eq!(path.file_name(), Some(OsStr::new("phoenix-mihomo.sock")));
        assert_eq!(path, sidecar_ipc_path_for(Path::new("/different/root"), &identity)?);
        assert!(path.parent().is_some_and(Path::is_dir));
        Ok(())
    }
}

#[cfg(all(test, windows))]
mod ipc_tests {
    use super::sidecar_ipc_path_for;
    use clash_verge_service_ipc::OwnerIdentity;
    use std::path::Path;

    #[test]
    fn sidecar_ipc_uses_the_current_owners_named_pipe() {
        let identity = OwnerIdentity::Windows {
            sid: "S-1-5-21-1000".to_owned(),
        };
        let path = sidecar_ipc_path_for(Path::new(r"C:\ignored"), &identity);

        assert_eq!(
            path,
            Path::new(&format!(
                r"\\.\pipe\phoenix-mihomo-sidecar-{}-{}",
                if cfg!(debug_assertions) { "dev" } else { "release" },
                clash_verge_service_ipc::owner_key(&identity)
            ))
        );
    }
}

pub trait PathBufExec {
    fn remove_if_exists(&self) -> impl Future<Output = Result<()>> + Send;
}

impl PathBufExec for PathBuf {
    async fn remove_if_exists(&self) -> Result<()> {
        if self.exists() {
            tokio::fs::remove_file(self).await?;
            logging!(debug, Type::File, "Removed file: {:?}", self);
        }
        Ok(())
    }
}

/// Drops the `\\?\` prefix for programs and registry entries that expect an ordinary path.
/// The prefix stays when the path would mean something else without it.
#[cfg(windows)]
pub fn strip_verbatim_prefix(path: PathBuf) -> PathBuf {
    const MAX_PATH: usize = 260;
    let Some(verbatim) = path.to_str().and_then(|path| path.strip_prefix(r"\\?\")) else {
        return path;
    };
    let plain = if let Some(share) = verbatim.strip_prefix(r"UNC\") {
        format!(r"\\{share}")
    } else if verbatim.as_bytes().get(1..3) == Some(br":\") {
        verbatim.to_owned()
    } else {
        return path;
    };
    // Windows rewrites reserved names, `..` and trailing dots in ordinary paths.
    let keeps_meaning = plain.encode_utf16().count() <= MAX_PATH
        && std::path::absolute(&plain).is_ok_and(|absolute| absolute.as_os_str() == plain.as_str());
    if keeps_meaning { plain.into() } else { path }
}

#[cfg(all(test, windows))]
mod verbatim_prefix_tests {
    use super::strip_verbatim_prefix;

    #[test]
    fn the_prefix_goes_only_when_the_path_keeps_its_meaning() {
        let long = format!(r"\\?\C:\{}", r"folder\".repeat(40));
        for (path, expected) in [
            (r"C:\app\phoenix.exe", r"C:\app\phoenix.exe"),
            (r"\\?\C:\app 应用\phoenix.exe", r"C:\app 应用\phoenix.exe"),
            (r"\\?\UNC\server\share\phoenix.exe", r"\\server\share\phoenix.exe"),
            (r"\\?\C:\app.\phoenix.exe", r"\\?\C:\app.\phoenix.exe"),
            (r"\\?\Volume{0}\phoenix.exe", r"\\?\Volume{0}\phoenix.exe"),
            (long.as_str(), long.as_str()),
        ] {
            assert_eq!(strip_verbatim_prefix(path.into()).to_str(), Some(expected));
        }
    }
}

#[cfg(test)]
mod windows_pipe_name_tests {
    use super::sidecar_pipe_name;
    use clash_verge_service_ipc::OwnerIdentity;

    #[test]
    fn windows_sidecar_pipe_separates_dev_and_release_for_the_same_owner() {
        let identity = OwnerIdentity::Windows {
            sid: "S-1-5-21-1000".to_owned(),
        };
        let owner_key = clash_verge_service_ipc::owner_key(&identity);

        assert_eq!(
            sidecar_pipe_name(&identity, false),
            format!(r"\\.\pipe\phoenix-mihomo-sidecar-release-{owner_key}")
        );
        assert_eq!(
            sidecar_pipe_name(&identity, true),
            format!(r"\\.\pipe\phoenix-mihomo-sidecar-dev-{owner_key}")
        );
    }
}

#[cfg(test)]
mod backup_folder_tests {
    use super::open_backup_folder;

    #[test]
    fn only_the_default_backup_folder_is_ever_created() -> anyhow::Result<()> {
        let root = std::env::temp_dir().join(format!("phoenix-backup-folder-{}", nanoid::nanoid!()));
        let default = root.join("default");
        assert_eq!(open_backup_folder(default.clone(), false)?, default);
        assert!(default.is_dir());

        let missing = root.join("unplugged");
        assert!(open_backup_folder(missing.clone(), true).is_err());
        assert!(!missing.exists());
        assert!(open_backup_folder("relative".into(), true).is_err());
        assert_eq!(open_backup_folder(default.clone(), true)?, default);

        std::fs::remove_dir_all(&root)?;
        Ok(())
    }
}
