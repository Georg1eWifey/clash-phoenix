use anyhow::{Context as _, Result, bail};
use std::process::Command;

/// Supported desktop operating systems.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetOs {
    Windows,
    Macos,
    Linux,
}

impl TargetOs {
    /// Executable file suffix for this OS.
    pub const fn exe_suffix(self) -> &'static str {
        match self {
            Self::Windows => ".exe",
            Self::Macos | Self::Linux => "",
        }
    }

    /// Archive extension used by Mihomo releases on this OS.
    pub const fn mihomo_archive_ext(self) -> &'static str {
        match self {
            Self::Windows => "zip",
            Self::Macos | Self::Linux => "gz",
        }
    }

    /// Archive extension used by `clash-verge-service-ipc` releases on this OS.
    pub const fn service_archive_ext(self) -> &'static str {
        match self {
            Self::Windows => "zip",
            Self::Macos | Self::Linux => "tar.gz",
        }
    }

    /// Whether service binaries live under `resources/` rather than beside `clash-phoenix`.
    ///
    /// Matches `desktop/src/utils/dirs.rs` (`service_path` on Windows/macOS) and
    /// `desktop/src/core/service.rs` (`current_exe().with_file_name(...)` on Linux).
    pub const fn service_in_resources(self) -> bool {
        match self {
            Self::Windows | Self::Macos => true,
            Self::Linux => false,
        }
    }

    /// Whether Unix executable file permissions (`0o755`) apply to binaries on this OS.
    pub const fn is_unix(self) -> bool {
        matches!(self, Self::Macos | Self::Linux)
    }
}

/// Supported CPU architectures (using Clash Phoenix release artifact naming).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetArch {
    X64,
    Ia32,
    Arm64,
    Arm,
    Riscv64,
    Loong64,
}

impl TargetArch {
    /// Short architecture token used in release archive filenames.
    pub const fn label(self) -> &'static str {
        match self {
            Self::X64 => "x64",
            Self::Ia32 => "ia32",
            Self::Arm64 => "arm64",
            Self::Arm => "arm",
            Self::Riscv64 => "riscv64",
            Self::Loong64 => "loong64",
        }
    }
}

/// Resolved compilation and packaging target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetSpec {
    /// Full Rust target triple (e.g. `x86_64-pc-windows-msvc`).
    pub triple: &'static str,
    /// True when `--target` was explicitly supplied on the CLI.
    pub explicit: bool,
    pub os: TargetOs,
    pub arch: TargetArch,
    /// Base asset name in `MetaCubeX/mihomo` releases (without version or extension).
    pub mihomo_asset_base: &'static str,
}

impl TargetSpec {
    /// Resolves either an explicit `--target TRIPLE` or the host target reported by `rustc -vV`.
    pub fn resolve(explicit_target: Option<&str>) -> Result<Self> {
        match explicit_target {
            Some(triple) => Self::from_triple(triple, true),
            None => {
                let host = detect_host_triple()?;
                Self::from_triple(&host, false)
            }
        }
    }

    /// Maps a Rust target triple to its supported target specification.
    pub fn from_triple(triple: &str, explicit: bool) -> Result<Self> {
        let spec = match triple {
            "x86_64-pc-windows-msvc" => Self {
                triple: "x86_64-pc-windows-msvc",
                explicit,
                os: TargetOs::Windows,
                arch: TargetArch::X64,
                mihomo_asset_base: "mihomo-windows-amd64-v2",
            },
            "i686-pc-windows-msvc" => Self {
                triple: "i686-pc-windows-msvc",
                explicit,
                os: TargetOs::Windows,
                arch: TargetArch::Ia32,
                mihomo_asset_base: "mihomo-windows-386",
            },
            "aarch64-pc-windows-msvc" => Self {
                triple: "aarch64-pc-windows-msvc",
                explicit,
                os: TargetOs::Windows,
                arch: TargetArch::Arm64,
                mihomo_asset_base: "mihomo-windows-arm64",
            },
            "x86_64-apple-darwin" => Self {
                triple: "x86_64-apple-darwin",
                explicit,
                os: TargetOs::Macos,
                arch: TargetArch::X64,
                mihomo_asset_base: "mihomo-darwin-amd64-v2-go122",
            },
            "aarch64-apple-darwin" => Self {
                triple: "aarch64-apple-darwin",
                explicit,
                os: TargetOs::Macos,
                arch: TargetArch::Arm64,
                mihomo_asset_base: "mihomo-darwin-arm64-go122",
            },
            "x86_64-unknown-linux-gnu" => Self {
                triple: "x86_64-unknown-linux-gnu",
                explicit,
                os: TargetOs::Linux,
                arch: TargetArch::X64,
                mihomo_asset_base: "mihomo-linux-amd64-v2",
            },
            "i686-unknown-linux-gnu" => Self {
                triple: "i686-unknown-linux-gnu",
                explicit,
                os: TargetOs::Linux,
                arch: TargetArch::Ia32,
                mihomo_asset_base: "mihomo-linux-386",
            },
            "aarch64-unknown-linux-gnu" => Self {
                triple: "aarch64-unknown-linux-gnu",
                explicit,
                os: TargetOs::Linux,
                arch: TargetArch::Arm64,
                mihomo_asset_base: "mihomo-linux-arm64",
            },
            "armv7-unknown-linux-gnueabihf" => Self {
                triple: "armv7-unknown-linux-gnueabihf",
                explicit,
                os: TargetOs::Linux,
                arch: TargetArch::Arm,
                mihomo_asset_base: "mihomo-linux-armv7",
            },
            "riscv64gc-unknown-linux-gnu" => Self {
                triple: "riscv64gc-unknown-linux-gnu",
                explicit,
                os: TargetOs::Linux,
                arch: TargetArch::Riscv64,
                mihomo_asset_base: "mihomo-linux-riscv64",
            },
            "loongarch64-unknown-linux-gnu" => Self {
                triple: "loongarch64-unknown-linux-gnu",
                explicit,
                os: TargetOs::Linux,
                arch: TargetArch::Loong64,
                mihomo_asset_base: "mihomo-linux-loong64",
            },
            other => bail!("unsupported target triple `{other}`"),
        };
        Ok(spec)
    }

    /// Formats a binary filename with this target's executable suffix.
    pub fn binary_name(&self, stem: &str) -> String {
        format!("{stem}{}", self.os.exe_suffix())
    }
}

/// Detects the host target triple via `rustc -vV`.
pub(crate) fn detect_host_triple() -> Result<String> {
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let output = Command::new(&rustc).arg("-vV").output().with_context(|| {
        format!(
            "failed to invoke `{}` to detect host target triple",
            rustc.to_string_lossy()
        )
    })?;

    if !output.status.success() {
        bail!("`rustc -vV` exited with status {}", output.status);
    }

    let stdout = String::from_utf8(output.stdout).context("`rustc -vV` produced non-UTF-8 output")?;
    for line in stdout.lines() {
        if let Some(host) = line.strip_prefix("host:") {
            let trimmed = host.trim();
            if !trimmed.is_empty() {
                return Ok(trimmed.to_owned());
            }
        }
    }

    bail!("failed to parse `host:` triple from `rustc -vV` output; pass `--target <TRIPLE>` explicitly")
}

#[cfg(test)]
mod tests {
    use super::{TargetArch, TargetOs, TargetSpec};

    #[test]
    fn maps_all_supported_triples() -> anyhow::Result<()> {
        let win = TargetSpec::from_triple("x86_64-pc-windows-msvc", true)?;
        assert_eq!(win.os, TargetOs::Windows);
        assert_eq!(win.arch, TargetArch::X64);
        assert_eq!(win.mihomo_asset_base, "mihomo-windows-amd64-v2");
        assert!(win.os.service_in_resources());
        assert_eq!(win.binary_name("verge-mihomo"), "verge-mihomo.exe");

        let mac = TargetSpec::from_triple("aarch64-apple-darwin", false)?;
        assert_eq!(mac.os, TargetOs::Macos);
        assert_eq!(mac.arch, TargetArch::Arm64);
        assert!(mac.os.service_in_resources());
        assert_eq!(mac.binary_name("clash-phoenix"), "clash-phoenix");

        let linux = TargetSpec::from_triple("x86_64-unknown-linux-gnu", true)?;
        assert_eq!(linux.os, TargetOs::Linux);
        assert!(!linux.os.service_in_resources());
        Ok(())
    }

    #[test]
    fn rejects_unknown_triple() {
        assert!(TargetSpec::from_triple("wasm32-unknown-unknown", true).is_err());
    }
}
