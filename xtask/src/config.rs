use crate::target::TargetSpec;
use anyhow::{Context as _, Result, bail};
use serde::Deserialize;
use std::{
    fs,
    path::{Path, PathBuf},
};

/// Cargo build profile directory used for staging and packaging.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildProfile {
    Debug,
    Release,
}

impl BuildProfile {
    /// Directory name under `target/` (`debug` or `release`).
    pub const fn dir_name(self) -> &'static str {
        match self {
            Self::Debug => "debug",
            Self::Release => "release",
        }
    }
}

/// Product metadata owned by `xtask` for native builds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProductMetadata {
    pub product_name: &'static str,
    pub binary_name: &'static str,
    pub core_binary_name: &'static str,
    pub default_identifier: &'static str,
    pub publisher: &'static str,
    pub short_description: &'static str,
    pub copyright: &'static str,
    pub macos_category: &'static str,
    pub macos_min_system_version: &'static str,
    pub macos_service_bundle_id: &'static str,
    pub linux_categories: &'static str,
    pub url_schemes: &'static [&'static str],
    pub service_binaries: &'static [&'static str],
    pub required_geo_resources: &'static [&'static str],
}

impl ProductMetadata {
    /// Canonical Clash Phoenix product metadata.
    pub const DEFAULT: Self = Self {
        product_name: "Clash Phoenix",
        binary_name: "clash-phoenix",
        core_binary_name: "verge-mihomo",
        default_identifier: "io.github.georg1ewifey.clash-phoenix",
        publisher: "Clash Phoenix",
        short_description: "Clash Phoenix",
        copyright: "GNU General Public License v3.0",
        macos_category: "public.app-category.developer-tools",
        macos_min_system_version: "11.0",
        macos_service_bundle_id: "io.github.clash-verge-rev.clash-verge-rev.service",
        linux_categories: "Network;Utility;",
        url_schemes: &["clash", "clash-phoenix"],
        service_binaries: &[
            "clash-verge-service",
            "clash-verge-service-install",
            "clash-verge-service-uninstall",
        ],
        required_geo_resources: &["Country.mmdb", "ASN.mmdb", "geosite.dat", "geoip.dat"],
    };
}

/// Resolved repository and build directory paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceLayout {
    pub workspace_root: PathBuf,
    pub desktop_dir: PathBuf,
    pub target_dir: PathBuf,
    pub cache_dir: PathBuf,
}

impl WorkspaceLayout {
    /// Discovers the workspace root from `CARGO_MANIFEST_DIR` and resolves standard directories.
    pub fn discover() -> Result<Self> {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let workspace_root = manifest_dir
            .parent()
            .context("xtask manifest directory has no workspace parent")?
            .to_path_buf();
        Self::from_root(workspace_root)
    }

    /// Constructs a workspace layout anchored at `workspace_root`.
    pub fn from_root(workspace_root: PathBuf) -> Result<Self> {
        let root_manifest = workspace_root.join("Cargo.toml");
        if !root_manifest.is_file() {
            bail!("workspace Cargo.toml not found at {}", root_manifest.display());
        }

        let target_dir = match std::env::var_os("CARGO_TARGET_DIR") {
            Some(dir) if !dir.is_empty() => {
                let path = PathBuf::from(dir);
                if path.is_absolute() {
                    path
                } else {
                    workspace_root.join(path)
                }
            }
            _ => workspace_root.join("target"),
        };

        let desktop_dir = workspace_root.join("desktop");
        let cache_dir = target_dir.join("xtask-cache");

        Ok(Self {
            workspace_root,
            desktop_dir,
            target_dir,
            cache_dir,
        })
    }

    /// Path to `desktop/Cargo.toml`.
    pub fn desktop_manifest_path(&self) -> PathBuf {
        self.desktop_dir.join("Cargo.toml")
    }

    /// Path to the profile output directory: `target/[<triple>/]<debug|release>`.
    pub fn profile_dir(&self, target: &TargetSpec, profile: BuildProfile) -> PathBuf {
        if target.explicit {
            self.target_dir.join(target.triple).join(profile.dir_name())
        } else {
            self.target_dir.join(profile.dir_name())
        }
    }

    /// Path to the resources subdirectory inside the profile output directory.
    pub fn resources_dir(&self, target: &TargetSpec, profile: BuildProfile) -> PathBuf {
        self.profile_dir(target, profile).join("resources")
    }

    /// Directory where service binaries are staged for `target`.
    pub fn service_dir(&self, target: &TargetSpec, profile: BuildProfile) -> PathBuf {
        if target.os.service_in_resources() {
            self.resources_dir(target, profile)
        } else {
            self.profile_dir(target, profile)
        }
    }
}

/// How `clash_verge_service_ipc` is declared in `desktop/Cargo.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServiceDependency {
    /// Published release pinned by inline version (e.g. `2.8.2`).
    Version(String),
    /// Local path override for service development.
    LocalPath(PathBuf),
}

/// Metadata extracted from `desktop/Cargo.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopManifest {
    pub package_name: String,
    pub version: String,
    pub description: String,
    pub license: Option<String>,
    pub bundle_identifier: String,
    pub service_dependency: ServiceDependency,
}

impl DesktopManifest {
    /// Reads and parses `desktop/Cargo.toml` (falling back to workspace dependencies if inherited).
    pub fn load(layout: &WorkspaceLayout) -> Result<Self> {
        let manifest_path = layout.desktop_manifest_path();
        let raw = fs::read_to_string(&manifest_path)
            .with_context(|| format!("failed to read desktop manifest at {}", manifest_path.display()))?;
        let workspace_raw = fs::read_to_string(layout.workspace_root.join("Cargo.toml")).ok();
        Self::parse_toml(
            &raw,
            &layout.desktop_dir,
            workspace_raw.as_deref(),
            &layout.workspace_root,
        )
    }

    /// Parses desktop manifest metadata from TOML text.
    pub fn parse_toml(
        desktop_toml: &str,
        desktop_dir: &Path,
        workspace_toml: Option<&str>,
        workspace_root: &Path,
    ) -> Result<Self> {
        let parsed: RawDesktopManifest = toml::from_str(desktop_toml).context("failed to parse desktop/Cargo.toml")?;

        let service_dep = parsed
            .dependencies
            .and_then(|deps| deps.clash_verge_service_ipc)
            .context("desktop/Cargo.toml is missing `clash_verge_service_ipc` dependency")?;

        let service_dependency = resolve_service_dep(&service_dep, desktop_dir, workspace_toml, workspace_root)?;

        let bundle_identifier = parsed
            .package
            .metadata
            .and_then(|meta| meta.bundle)
            .and_then(|bundle| bundle.identifier)
            .filter(|id| !id.trim().is_empty())
            .unwrap_or_else(|| ProductMetadata::DEFAULT.default_identifier.to_owned());

        let description = parsed
            .package
            .description
            .filter(|desc| !desc.trim().is_empty())
            .unwrap_or_else(|| ProductMetadata::DEFAULT.short_description.to_owned());

        Ok(Self {
            package_name: parsed.package.name,
            version: parsed.package.version,
            description,
            license: parsed.package.license,
            bundle_identifier,
            service_dependency,
        })
    }
}

/// Resolved `clash-verge-service-ipc` GitHub release archive descriptor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceRelease {
    pub version_tag: String,
    pub archive_file: String,
    pub download_url: String,
}

const SERVICE_URL_PREFIX: &str = "https://github.com/clash-verge-rev/clash-verge-service-ipc/releases/download";

/// Resolves the pinned `clash-verge-service-ipc` release archive URL for a target.
///
pub fn resolve_service_release(version: &str, target: &TargetSpec) -> Result<ServiceRelease> {
    let trimmed = version.trim();
    if trimmed.is_empty() || !is_usable_version(trimmed) {
        bail!("invalid clash_verge_service_ipc version `{version}`");
    }
    let version_tag = if trimmed.starts_with('v') {
        trimmed.to_owned()
    } else {
        format!("v{trimmed}")
    };
    let archive_ext = target.os.service_archive_ext();
    let archive_file = format!("clash-verge-service-ipc-{version_tag}-{}.{archive_ext}", target.triple);
    let download_url = format!("{SERVICE_URL_PREFIX}/{version_tag}/{archive_file}");

    Ok(ServiceRelease {
        version_tag,
        archive_file,
        download_url,
    })
}

/// Parses the pinned Mihomo core version from the top release section of `Changelog.md`.
///
/// Matches entries maintained by the changelog sync convention, e.g.:
/// `- **Mihomo 内核升级至 v1.19.35**`
pub fn parse_mihomo_version_from_changelog(changelog: &str) -> Option<String> {
    let section = first_changelog_section(changelog)?;
    for line in section.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('-') || !trimmed.contains("Mihomo") {
            continue;
        }
        let Some((_, after_marker)) = trimmed.split_once("内核升级至") else {
            continue;
        };
        let token = after_marker.trim().trim_end_matches('*').split_whitespace().next()?;
        let normalized = if token.starts_with('v') {
            token.to_owned()
        } else {
            format!("v{token}")
        };
        if is_usable_version(&normalized) && normalized[1..].contains('.') {
            return Some(normalized);
        }
    }
    None
}

/// Validates that a version string is safe to interpolate into release URLs and filenames.
pub(crate) fn is_usable_version(version: &str) -> bool {
    !version.is_empty()
        && version.len() <= 64
        && version.starts_with(|ch: char| ch.is_ascii_alphanumeric())
        && version
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_'))
}

fn first_changelog_section(changelog: &str) -> Option<&str> {
    let mut offset = 0;
    let mut section_start = None;
    for line in changelog.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.starts_with("## ") {
            if let Some(start) = section_start {
                return Some(&changelog[start..offset]);
            }
            section_start = Some(offset + line.len());
        }
        offset += line.len();
    }
    section_start.map(|start| &changelog[start..])
}

#[derive(Debug, Deserialize)]
struct RawDesktopManifest {
    package: RawPackage,
    dependencies: Option<RawDependencies>,
}

#[derive(Debug, Deserialize)]
struct RawPackage {
    name: String,
    version: String,
    description: Option<String>,
    license: Option<String>,
    metadata: Option<RawMetadata>,
}

#[derive(Debug, Deserialize)]
struct RawMetadata {
    bundle: Option<RawBundleMetadata>,
}

#[derive(Debug, Deserialize)]
struct RawBundleMetadata {
    identifier: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawDependencies {
    clash_verge_service_ipc: Option<RawDependencySpec>,
}

#[derive(Debug, Deserialize)]
struct RawWorkspaceManifest {
    workspace: Option<RawWorkspaceSection>,
}

#[derive(Debug, Deserialize)]
struct RawWorkspaceSection {
    dependencies: Option<RawDependencies>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum RawDependencySpec {
    Simple(String),
    Detailed(RawDetailedDependency),
}

#[derive(Debug, Deserialize)]
struct RawDetailedDependency {
    version: Option<String>,
    path: Option<String>,
    workspace: Option<bool>,
}

fn resolve_service_dep(
    spec: &RawDependencySpec,
    manifest_dir: &Path,
    workspace_toml: Option<&str>,
    workspace_root: &Path,
) -> Result<ServiceDependency> {
    match spec {
        RawDependencySpec::Simple(version) => Ok(ServiceDependency::Version(version.clone())),
        RawDependencySpec::Detailed(detail) => {
            if let Some(path) = &detail.path {
                return Ok(ServiceDependency::LocalPath(manifest_dir.join(path)));
            }
            if detail.workspace == Some(true) {
                let raw = workspace_toml.context(
                    "clash_verge_service_ipc uses `workspace = true`, but root Cargo.toml could not be read",
                )?;
                let parsed: RawWorkspaceManifest =
                    toml::from_str(raw).context("failed to parse workspace Cargo.toml")?;
                let ws_dep = parsed
                    .workspace
                    .and_then(|ws| ws.dependencies)
                    .and_then(|deps| deps.clash_verge_service_ipc)
                    .context("workspace Cargo.toml is missing `clash_verge_service_ipc` dependency")?;
                return resolve_service_dep(&ws_dep, workspace_root, None, workspace_root);
            }
            let version = detail
                .version
                .clone()
                .context("clash_verge_service_ipc dependency must declare an inline `version` or `path`")?;
            Ok(ServiceDependency::Version(version))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DesktopManifest, ServiceDependency, parse_mihomo_version_from_changelog, resolve_service_release};
    use crate::target::TargetSpec;
    use std::path::Path;

    #[test]
    fn parses_desktop_manifest_with_inline_service_version() -> anyhow::Result<()> {
        let toml = r#"
[package]
name = "clash-phoenix"
version = "2.6.1"
description = "clash phoenix"
license = "GPL-3.0-only"

[package.metadata.bundle]
identifier = "io.github.georg1ewifey.clash-phoenix"

[dependencies]
clash_verge_service_ipc = { git = "https://github.com/clash-verge-rev/clash-verge-service-ipc.git", branch = "main", version = "2.8.2", default-features = false, features = ["client"] }
"#;
        let manifest = DesktopManifest::parse_toml(toml, Path::new("desktop"), None, Path::new("."))?;
        assert_eq!(manifest.package_name, "clash-phoenix");
        assert_eq!(manifest.version, "2.6.1");
        assert_eq!(manifest.bundle_identifier, "io.github.georg1ewifey.clash-phoenix");
        assert_eq!(
            manifest.service_dependency,
            ServiceDependency::Version("2.8.2".to_owned())
        );

        let target = TargetSpec::from_triple("x86_64-pc-windows-msvc", true)?;
        let release = resolve_service_release("2.8.2", &target)?;
        assert_eq!(release.version_tag, "v2.8.2");
        assert_eq!(
            release.archive_file,
            "clash-verge-service-ipc-v2.8.2-x86_64-pc-windows-msvc.zip"
        );
        assert_eq!(
            release.download_url,
            "https://github.com/clash-verge-rev/clash-verge-service-ipc/releases/download/v2.8.2/clash-verge-service-ipc-v2.8.2-x86_64-pc-windows-msvc.zip"
        );
        Ok(())
    }

    #[test]
    fn parses_local_service_path_override() -> anyhow::Result<()> {
        let toml = r#"
[package]
name = "clash-phoenix"
version = "2.6.1"

[dependencies]
clash_verge_service_ipc = { path = "../../clash-verge-service-ipc" }
"#;
        let manifest = DesktopManifest::parse_toml(toml, Path::new("desktop"), None, Path::new("."))?;
        assert_eq!(
            manifest.service_dependency,
            ServiceDependency::LocalPath(Path::new("desktop").join("../../clash-verge-service-ipc"))
        );
        Ok(())
    }

    #[test]
    fn parses_pinned_mihomo_version_from_top_changelog_section() {
        let changelog = "\
<!-- comment -->
## v2.6.1

- **Mihomo 内核升级至 v1.19.35**

## v2.6.0

- **Mihomo 内核升级至 v1.19.20**
";
        assert_eq!(
            parse_mihomo_version_from_changelog(changelog),
            Some("v1.19.35".to_owned())
        );
    }

    #[test]
    fn ignores_older_changelog_sections_when_top_has_no_mihomo_pin() {
        let changelog = "\
## v2.6.2

- 修复问题

## v2.6.1

- **Mihomo 内核升级至 v1.19.35**
";
        assert_eq!(parse_mihomo_version_from_changelog(changelog), None);
    }
}
