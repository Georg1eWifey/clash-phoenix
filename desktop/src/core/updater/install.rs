use anyhow::Result;
#[cfg(not(windows))]
use reqwest::Url;
#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
struct TempGuard {
    path: Option<PathBuf>,
    is_dir: bool,
}

#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
impl TempGuard {
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    const fn file(path: PathBuf) -> Self {
        Self {
            path: Some(path),
            is_dir: false,
        }
    }

    #[cfg(any(target_os = "windows", target_os = "macos"))]
    const fn dir(path: PathBuf) -> Self {
        Self {
            path: Some(path),
            is_dir: true,
        }
    }

    fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    #[cfg(any(target_os = "windows", target_os = "linux"))]
    const fn keep(&mut self) -> Option<PathBuf> {
        self.path.take()
    }
}

#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
impl Drop for TempGuard {
    fn drop(&mut self) {
        if let Some(path) = self.path.take() {
            if self.is_dir {
                let _ = fs::remove_dir_all(path);
            } else {
                let _ = fs::remove_file(path);
            }
        }
    }
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
fn create_unique_temp_file(dir: &Path, prefix: &str, suffix: &str, bytes: &[u8]) -> Result<TempGuard> {
    use anyhow::Context as _;
    use std::{fs::OpenOptions, io::Write as _};

    let pid = std::process::id();
    for _ in 0..64 {
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!("{prefix}-{pid}-{seq}{suffix}"));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                let guard = TempGuard::file(path);
                file.write_all(bytes).context("failed to write staged update file")?;
                file.flush().context("failed to flush staged update file")?;
                return Ok(guard);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => {
                return Err(e).with_context(|| format!("failed to create temp file {}", path.display()));
            }
        }
    }
    anyhow::bail!("failed to allocate a unique temporary update file in {}", dir.display())
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn create_unique_temp_dir(parent: &Path, prefix: &str) -> Result<TempGuard> {
    use anyhow::Context as _;

    let pid = std::process::id();
    for _ in 0..64 {
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = parent.join(format!("{prefix}-{pid}-{seq}"));
        match fs::create_dir(&path) {
            Ok(()) => return Ok(TempGuard::dir(path)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => {
                return Err(e).with_context(|| format!("failed to create temp directory {}", path.display()));
            }
        }
    }
    anyhow::bail!(
        "failed to allocate a unique temporary update directory in {}",
        parent.display()
    )
}

#[cfg(target_os = "macos")]
pub(super) fn install_package(bytes: &[u8], download_url: &Url) -> Result<()> {
    let _ = download_url;
    macos::install(bytes)
}

#[cfg(target_os = "linux")]
pub(super) fn install_package(bytes: &[u8], download_url: &Url) -> Result<()> {
    linux::install(bytes, download_url)
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
pub(super) fn install_package(_bytes: &[u8], _download_url: &Url) -> Result<()> {
    anyhow::bail!(
        "automatic update installation is not supported on {}",
        std::env::consts::OS
    )
}

#[cfg(target_os = "windows")]
pub(super) mod windows {
    use super::{TempGuard, create_unique_temp_dir, create_unique_temp_file};
    use anyhow::{Context as _, Result};
    use reqwest::Url;
    use std::{
        ffi::OsString,
        fs::OpenOptions,
        io::{Cursor, Write as _},
        path::{Path, PathBuf},
        process::Command,
    };

    const ZIP_MAGIC: &[u8] = b"PK\x03\x04";
    const PE_MAGIC: &[u8] = b"MZ";
    const MSI_MAGIC: &[u8] = &[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum InstallerKind {
        Nsis,
        Msi,
    }

    pub(in crate::core::updater) struct StagedWindowsInstaller {
        guard: TempGuard,
        installer_path: PathBuf,
        kind: InstallerKind,
    }

    fn detect_kind_from_bytes_or_url(bytes: &[u8], url_path: &str) -> Option<InstallerKind> {
        let lower = url_path.to_ascii_lowercase();
        if bytes.starts_with(PE_MAGIC) && !lower.ends_with(".msi") {
            Some(InstallerKind::Nsis)
        } else if bytes.starts_with(MSI_MAGIC) && !lower.ends_with(".exe") {
            Some(InstallerKind::Msi)
        } else {
            None
        }
    }

    fn stage_windows_installer(bytes: &[u8], url_path: &str, temp_root: &Path) -> Result<StagedWindowsInstaller> {
        if bytes.starts_with(ZIP_MAGIC) {
            return extract_zip_installer(bytes, temp_root);
        }

        let kind = detect_kind_from_bytes_or_url(bytes, url_path)
            .ok_or_else(|| anyhow::anyhow!("unsupported Windows update package format"))?;
        let suffix = match kind {
            InstallerKind::Nsis => ".exe",
            InstallerKind::Msi => ".msi",
        };
        let guard = create_unique_temp_file(temp_root, "clash-phoenix-update", suffix, bytes)?;
        let installer_path = guard
            .path()
            .ok_or_else(|| anyhow::anyhow!("staged installer path missing"))?
            .to_path_buf();
        Ok(StagedWindowsInstaller {
            guard,
            installer_path,
            kind,
        })
    }

    fn extract_zip_installer(bytes: &[u8], temp_root: &Path) -> Result<StagedWindowsInstaller> {
        let guard = create_unique_temp_dir(temp_root, "clash-phoenix-update")?;
        let dir = guard
            .path()
            .ok_or_else(|| anyhow::anyhow!("staged directory path missing"))?;
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).context("invalid Windows update zip archive")?;

        for idx in 0..archive.len() {
            let mut entry = archive.by_index(idx).context("failed to read zip archive entry")?;
            let Some(enclosed) = entry.enclosed_name() else {
                continue;
            };
            let Some(ext) = enclosed.extension().and_then(|e| e.to_str()) else {
                continue;
            };
            let kind = if ext.eq_ignore_ascii_case("exe") {
                InstallerKind::Nsis
            } else if ext.eq_ignore_ascii_case("msi") {
                InstallerKind::Msi
            } else {
                continue;
            };
            let file_name = enclosed
                .file_name()
                .ok_or_else(|| anyhow::anyhow!("installer entry has no file name"))?;
            // A portable ZIP includes core and helper executables too.
            // Only a dedicated setup program is an executable update.
            if kind == InstallerKind::Nsis && !file_name.to_string_lossy().to_ascii_lowercase().ends_with("setup.exe") {
                continue;
            }
            anyhow::ensure!(
                entry.size() <= super::super::MAX_UPDATE_BYTES as u64,
                "installer is too large"
            );
            let installer_path = dir.join(file_name);
            let mut out = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&installer_path)
                .with_context(|| format!("failed to create extracted installer {}", installer_path.display()))?;
            let copied = std::io::copy(
                &mut std::io::Read::take(&mut entry, super::super::MAX_UPDATE_BYTES as u64 + 1),
                &mut out,
            )
            .context("failed to extract Windows installer from zip")?;
            anyhow::ensure!(copied == entry.size(), "installer size mismatch");
            out.flush().context("failed to flush extracted Windows installer")?;
            return Ok(StagedWindowsInstaller {
                guard,
                installer_path,
                kind,
            });
        }

        anyhow::bail!("Windows update zip archive contains no .exe or .msi installer")
    }

    fn build_installer_command(
        installer_path: &Path,
        kind: InstallerKind,
        nsis_lang_id: &str,
    ) -> (PathBuf, Vec<OsString>) {
        match kind {
            InstallerKind::Nsis => (
                installer_path.to_path_buf(),
                vec![
                    OsString::from("/P"),
                    OsString::from("/R"),
                    OsString::from("/UPDATE"),
                    OsString::from(format!("/LANG={nsis_lang_id}")),
                ],
            ),
            InstallerKind::Msi => (
                PathBuf::from("msiexec"),
                vec![
                    OsString::from("/i"),
                    installer_path.as_os_str().to_os_string(),
                    OsString::from("/passive"),
                ],
            ),
        }
    }

    pub(in crate::core::updater) fn stage(bytes: &[u8], download_url: &Url) -> Result<StagedWindowsInstaller> {
        stage_windows_installer(bytes, download_url.path(), &std::env::temp_dir())
    }

    pub(in crate::core::updater) fn launch(mut staged: StagedWindowsInstaller, nsis_lang_id: &str) -> Result<()> {
        let (program, args) = build_installer_command(&staged.installer_path, staged.kind, nsis_lang_id);
        if staged.kind == InstallerKind::Nsis {
            use std::os::windows::ffi::OsStrExt as _;
            use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
            let path: Vec<_> = program.as_os_str().encode_wide().chain([0]).collect();
            let options: Vec<_> = args.join(std::ffi::OsStr::new(" ")).encode_wide().chain([0]).collect();
            // ShellExecute requests UAC for a machine-wide NSIS installation.
            // Arguments here are fixed flags and a numeric language identifier.
            let result = unsafe {
                ShellExecuteW(
                    std::ptr::null_mut(),
                    windows_sys::w!("runas"),
                    path.as_ptr(),
                    options.as_ptr(),
                    std::ptr::null(),
                    SW_SHOWNORMAL,
                )
            };
            if result as isize <= 32 {
                return Err(std::io::Error::last_os_error()).context("Windows installer did not start");
            }
        } else {
            Command::new(&program)
                .args(&args)
                .spawn()
                .context("failed to start Windows Installer")?;
        }
        let _ = staged.guard.keep();
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::{
            InstallerKind, MSI_MAGIC, build_installer_command, create_unique_temp_dir, stage_windows_installer,
        };
        use anyhow::Result;
        use std::{ffi::OsString, path::PathBuf};

        #[test]
        fn detects_nsis_and_msi_formats_and_builds_expected_args() -> Result<()> {
            let temp_root = create_unique_temp_dir(&std::env::temp_dir(), "cvr-upd-win-test")?;
            let root = temp_root.path().ok_or_else(|| anyhow::anyhow!("temp root missing"))?;

            let staged_exe = stage_windows_installer(b"MZfake-nsis", "/Clash.Phoenix_x64-setup.exe", root)?;
            assert_eq!(staged_exe.kind, InstallerKind::Nsis);
            assert!(staged_exe.installer_path.is_file());
            let (prog, args) = build_installer_command(&staged_exe.installer_path, staged_exe.kind, "2052");
            assert_eq!(prog, staged_exe.installer_path);
            assert_eq!(
                args,
                vec![
                    OsString::from("/P"),
                    OsString::from("/R"),
                    OsString::from("/UPDATE"),
                    OsString::from("/LANG=2052"),
                ]
            );

            let staged_msi = stage_windows_installer(MSI_MAGIC, "/Clash.Phoenix_x64.msi", root)?;
            assert_eq!(staged_msi.kind, InstallerKind::Msi);
            let (prog, args) = build_installer_command(&staged_msi.installer_path, staged_msi.kind, "1033");
            assert_eq!(prog, PathBuf::from("msiexec"));
            assert_eq!(args.len(), 3);
            assert_eq!(args[0], OsString::from("/i"));
            assert_eq!(args[2], OsString::from("/passive"));

            assert!(stage_windows_installer(b"unknown-bytes", "/payload.bin", root).is_err());
            assert!(stage_windows_installer(b"not a PE", "/setup.exe", root).is_err());
            Ok(())
        }
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use super::{TEMP_COUNTER, create_unique_temp_dir};
    use anyhow::{Context as _, Result};
    use flate2::read::GzDecoder;
    use std::{
        fs,
        io::Cursor,
        path::{Path, PathBuf},
        sync::atomic::Ordering,
    };

    const GZIP_MAGIC: &[u8] = &[0x1F, 0x8B];

    fn find_app_bundle(exe_path: &Path) -> Result<PathBuf> {
        exe_path
            .ancestors()
            .find(|ancestor| ancestor.extension().and_then(|e| e.to_str()) == Some("app"))
            .map(Path::to_path_buf)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "cannot install macOS update: current executable {} is not inside a .app bundle",
                    exe_path.display()
                )
            })
    }

    fn extract_app_bundle(bytes: &[u8], staging_dir: &Path) -> Result<PathBuf> {
        anyhow::ensure!(
            bytes.starts_with(GZIP_MAGIC),
            "unsupported macOS update package format (expected .app.tar.gz)"
        );

        let mut archive = tar::Archive::new(GzDecoder::new(Cursor::new(bytes)));
        for entry in archive.entries().context("failed to read macOS update archive")? {
            let mut entry = entry.context("failed to read macOS archive entry")?;
            entry
                .unpack_in(staging_dir)
                .context("failed to extract macOS update archive")?;
        }

        for item in fs::read_dir(staging_dir).context("failed to scan extracted macOS update")? {
            let path = item?.path();
            if path.is_dir() && path.extension().and_then(|e| e.to_str()) == Some("app") {
                return Ok(path);
            }
        }

        anyhow::bail!("macOS update archive did not contain a .app bundle")
    }

    pub(super) fn install(bytes: &[u8]) -> Result<()> {
        let current_exe = std::env::current_exe().context("failed to locate current executable")?;
        let target_app = find_app_bundle(&current_exe)?;
        let parent_dir = target_app
            .parent()
            .ok_or_else(|| anyhow::anyhow!("app bundle {} has no parent directory", target_app.display()))?;

        let staging = create_unique_temp_dir(parent_dir, ".clash-phoenix-update-stage")?;
        let staging_dir = staging
            .path()
            .ok_or_else(|| anyhow::anyhow!("staging directory missing"))?;
        let extracted_app = extract_app_bundle(bytes, staging_dir)?;

        let backup_app = parent_dir.join(format!(
            ".clash-phoenix-update-backup-{}-{}.app",
            std::process::id(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));

        fs::rename(&target_app, &backup_app)
            .with_context(|| format!("failed to back up {} to {}", target_app.display(), backup_app.display()))?;

        if let Err(err) = fs::rename(&extracted_app, &target_app) {
            let _ = fs::rename(&backup_app, &target_app);
            return Err(err)
                .with_context(|| format!("failed to move extracted app bundle into {}", target_app.display()));
        }

        let _ = fs::remove_dir_all(&backup_app);
        Ok(())
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::create_unique_temp_file;
    use anyhow::{Context as _, Result};
    use reqwest::Url;
    use std::{ffi::OsStr, fs, os::unix::fs::PermissionsExt as _, path::Path, process::Command};

    const DEB_MAGIC: &[u8] = b"!<arch>\n";
    const RPM_MAGIC: &[u8] = &[0xED, 0xAB, 0xEE, 0xDB];
    const ELF_MAGIC: &[u8] = b"\x7fELF";

    fn is_root() -> bool {
        // SAFETY: geteuid has no preconditions and always succeeds.
        unsafe { libc::geteuid() == 0 }
    }

    fn run_package_command(program: &str, args: &[&OsStr]) -> Result<()> {
        let mut command = if is_root() {
            Command::new(program)
        } else {
            let mut cmd = Command::new("pkexec");
            cmd.arg(program);
            cmd
        };
        command.args(args);

        let output = command
            .output()
            .with_context(|| format!("failed to execute {program} for update install"))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            anyhow::bail!("{program} exited with status {}: {}", output.status, stderr.trim());
        }
        Ok(())
    }

    fn install_appimage(appimage_path: &Path, bytes: &[u8]) -> Result<()> {
        anyhow::ensure!(
            bytes.starts_with(ELF_MAGIC),
            "refusing to replace AppImage with non-ELF payload"
        );
        let parent = appimage_path
            .parent()
            .ok_or_else(|| anyhow::anyhow!("AppImage path {} has no parent directory", appimage_path.display()))?;
        let mut staged = create_unique_temp_file(parent, ".clash-phoenix-update", ".AppImage", bytes)?;
        let staged_path = staged
            .path()
            .ok_or_else(|| anyhow::anyhow!("staged AppImage path missing"))?
            .to_path_buf();

        fs::set_permissions(&staged_path, fs::Permissions::from_mode(0o755))
            .with_context(|| format!("failed to mark {} executable", staged_path.display()))?;
        fs::rename(&staged_path, appimage_path).with_context(|| {
            format!(
                "failed to replace AppImage {} with {}",
                appimage_path.display(),
                staged_path.display()
            )
        })?;
        let _ = staged.keep();
        Ok(())
    }

    pub(super) fn install(bytes: &[u8], download_url: &Url) -> Result<()> {
        if let Some(appimage) = std::env::var_os("APPIMAGE") {
            return install_appimage(Path::new(&appimage), bytes);
        }

        let lower = download_url.path().to_ascii_lowercase();
        if bytes.starts_with(DEB_MAGIC) || lower.ends_with(".deb") {
            let guard = create_unique_temp_file(&std::env::temp_dir(), "clash-phoenix-update", ".deb", bytes)?;
            let path = guard
                .path()
                .ok_or_else(|| anyhow::anyhow!("staged .deb path missing"))?;
            return run_package_command("dpkg", &[OsStr::new("-i"), path.as_os_str()]);
        }

        if bytes.starts_with(RPM_MAGIC) || lower.ends_with(".rpm") {
            let guard = create_unique_temp_file(&std::env::temp_dir(), "clash-phoenix-update", ".rpm", bytes)?;
            let path = guard
                .path()
                .ok_or_else(|| anyhow::anyhow!("staged .rpm path missing"))?;
            return run_package_command("rpm", &[OsStr::new("-Uvh"), OsStr::new("--force"), path.as_os_str()]);
        }

        anyhow::bail!("unsupported Linux update package format")
    }
}
