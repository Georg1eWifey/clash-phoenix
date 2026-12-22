use anyhow::{Context as _, Result};
use reqwest::Url;
use semver::Version;
use serde::Deserialize;
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub(super) struct ResolvedRelease {
    pub version: String,
    pub download_url: Url,
    pub signature: String,
}

#[derive(Debug, Deserialize)]
struct RemoteRelease {
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    platforms: HashMap<String, ReleasePlatform>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    signature: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ReleasePlatform {
    #[serde(default)]
    url: String,
    #[serde(default)]
    signature: String,
}

pub(super) const fn target_os() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        std::env::consts::OS
    }
}

pub(super) const fn target_arch() -> &'static str {
    if cfg!(target_arch = "x86_64") {
        "x86_64"
    } else if cfg!(target_arch = "aarch64") {
        "aarch64"
    } else if cfg!(target_arch = "x86") {
        "i686"
    } else if cfg!(target_arch = "arm") {
        "armv7"
    } else if cfg!(target_arch = "riscv64") {
        "riscv64"
    } else {
        std::env::consts::ARCH
    }
}

fn arch_aliases(arch: &str) -> &'static [&'static str] {
    match arch {
        "x86_64" => &["x86_64"],
        "aarch64" => &["aarch64"],
        "i686" | "x86" => &["i686", "x86"],
        "armv7" | "arm" => &["armv7"],
        "riscv64" => &["riscv64"],
        _ => &[],
    }
}

#[cfg(target_os = "linux")]
fn current_bundle_type() -> &'static str {
    if std::env::var_os("APPIMAGE").is_some() {
        return "appimage";
    }
    if std::path::Path::new("/var/lib/dpkg/status").exists() {
        return "deb";
    }
    if std::path::Path::new("/var/lib/rpm").exists() || std::path::Path::new("/usr/lib/sysimage/rpm").exists() {
        return "rpm";
    }
    "deb"
}

#[cfg(not(target_os = "linux"))]
const fn current_bundle_type() -> &'static str {
    if cfg!(target_os = "windows") {
        "nsis"
    } else if cfg!(target_os = "macos") {
        "app"
    } else {
        ""
    }
}

/// Resolves the build-time `CVR_UPDATE_ENDPOINT` override into a validated HTTPS URL.
/// Returns `Ok(None)` when unconfigured or blank.
pub(super) fn resolve_endpoint(raw: Option<&str>, current_version: &str) -> Result<Option<Url>> {
    resolve_endpoint_for(raw, current_version, target_os(), target_arch(), current_bundle_type())
}

fn resolve_endpoint_for(
    raw: Option<&str>,
    current_version: &str,
    os: &str,
    arch: &str,
    bundle_type: &str,
) -> Result<Option<Url>> {
    let Some(raw) = raw.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    let expanded = raw
        .replace("{{target}}", os)
        .replace("{{arch}}", arch)
        .replace("{{current_version}}", current_version.trim().trim_start_matches('v'))
        .replace("{{bundle_type}}", bundle_type);
    let url = validate_https_url(&expanded, "CVR_UPDATE_ENDPOINT")?;
    Ok(Some(url))
}

pub(super) fn validate_https_url(raw: &str, label: &str) -> Result<Url> {
    let url = Url::parse(raw.trim()).with_context(|| format!("invalid {label} URL: {raw:?}"))?;
    anyhow::ensure!(
        url.scheme() == "https",
        "{label} must use HTTPS, got scheme {:?}",
        url.scheme()
    );
    anyhow::ensure!(url.host_str().is_some(), "{label} URL is missing a host");
    Ok(url)
}

pub(super) fn parse_version(raw: &str) -> Result<Version> {
    let normalized = raw.trim().trim_start_matches('v');
    Version::parse(normalized).with_context(|| format!("invalid semantic version {raw:?}"))
}

pub(super) fn should_update(current: &Version, remote: &Version) -> bool {
    remote > current || super::is_build_to_stable(&current.to_string(), &remote.to_string())
}

pub(super) fn current_platform_candidates() -> Vec<String> {
    platform_candidates_for(target_os(), target_arch(), current_bundle_type())
}

fn push_unique(list: &mut Vec<String>, key: String) {
    if !list.contains(&key) {
        list.push(key);
    }
}

fn push_os_candidates(keys: &mut Vec<String>, os: &str, arch: &str, bundle_type: &str) {
    match os {
        "windows" => {
            if !bundle_type.is_empty() {
                push_unique(keys, format!("windows-{arch}-{bundle_type}"));
            }
            push_unique(keys, format!("windows-{arch}-nsis"));
            push_unique(keys, format!("windows-{arch}"));
            push_unique(keys, format!("windows-{arch}-msi"));
        }
        "darwin" => {
            push_unique(keys, format!("darwin-{arch}-app"));
            push_unique(keys, format!("darwin-{arch}"));
        }
        "linux" if bundle_type == "appimage" => {
            push_unique(keys, format!("linux-{arch}-appimage"));
            push_unique(keys, format!("linux-{arch}"));
        }
        "linux" => {
            if !bundle_type.is_empty() {
                push_unique(keys, format!("linux-{arch}-{bundle_type}"));
            }
            push_unique(keys, format!("linux-{arch}-deb"));
            push_unique(keys, format!("linux-{arch}-rpm"));
            push_unique(keys, format!("linux-{arch}"));
        }
        other => {
            if !bundle_type.is_empty() {
                push_unique(keys, format!("{other}-{arch}-{bundle_type}"));
            }
            push_unique(keys, format!("{other}-{arch}"));
        }
    }
}

fn platform_candidates_for(os: &str, arch: &str, bundle_type: &str) -> Vec<String> {
    let aliases = arch_aliases(arch);
    let mut keys = Vec::new();
    let arch_list: Vec<&str> = if aliases.is_empty() {
        vec![arch]
    } else {
        aliases.to_vec()
    };

    for candidate_arch in arch_list {
        push_os_candidates(&mut keys, os, candidate_arch, bundle_type);
    }

    keys
}

/// Parses a static or dynamic update manifest and returns a release only when
/// `remote` is newer (or a build-to-stable upgrade) than `current_version`.
pub(super) fn parse_manifest(body: &str, current_version: &str) -> Result<Option<ResolvedRelease>> {
    let candidates = current_platform_candidates();
    parse_manifest_for(body, current_version, &candidates)
}

fn parse_manifest_for(body: &str, current_version: &str, candidates: &[String]) -> Result<Option<ResolvedRelease>> {
    let release: RemoteRelease = serde_json::from_str(body).context("failed to parse update manifest JSON")?;

    let raw_version = release
        .version
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .or_else(|| release.name.as_deref().map(str::trim).filter(|value| !value.is_empty()))
        .ok_or_else(|| anyhow::anyhow!("update manifest is missing a version field"))?;

    let current = parse_version(current_version)?;
    let remote = parse_version(raw_version)?;
    if !should_update(&current, &remote) {
        return Ok(None);
    }

    let (raw_url, raw_sig) = select_platform(&release, candidates)?;
    let download_url = validate_https_url(raw_url, "update download")?;

    Ok(Some(ResolvedRelease {
        version: remote.to_string(),
        download_url,
        signature: raw_sig.trim().to_owned(),
    }))
}

fn select_platform<'a>(release: &'a RemoteRelease, candidates: &[String]) -> Result<(&'a str, &'a str)> {
    if !release.platforms.is_empty() {
        for key in candidates {
            if let Some(entry) = release.platforms.get(key)
                && !entry.url.trim().is_empty()
                && !entry.signature.trim().is_empty()
            {
                return Ok((entry.url.as_str(), entry.signature.as_str()));
            }
        }
        anyhow::bail!(
            "update manifest has no signed release for this platform (checked: {})",
            candidates.join(", ")
        );
    }

    let url = release
        .url
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| anyhow::anyhow!("update manifest is missing a download url"))?;
    let signature = release
        .signature
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| anyhow::anyhow!("update manifest is missing a signature"))?;
    Ok((url, signature))
}

#[cfg(test)]
mod tests {
    use super::{parse_manifest_for, platform_candidates_for, resolve_endpoint_for};
    use anyhow::Result;

    #[test]
    fn endpoint_unconfigured_returns_none() -> Result<()> {
        assert!(resolve_endpoint_for(None, "2.6.1", "windows", "x86_64", "nsis")?.is_none());
        assert!(resolve_endpoint_for(Some(""), "2.6.1", "windows", "x86_64", "nsis")?.is_none());
        assert!(resolve_endpoint_for(Some("   "), "2.6.1", "windows", "x86_64", "nsis")?.is_none());
        Ok(())
    }

    #[test]
    fn endpoint_requires_https_and_expands_placeholders() -> Result<()> {
        assert!(
            resolve_endpoint_for(
                Some("http://updates.example.com/update.json"),
                "2.6.1",
                "windows",
                "x86_64",
                "nsis"
            )
            .is_err()
        );
        assert!(resolve_endpoint_for(Some("file:///tmp/update.json"), "2.6.1", "linux", "x86_64", "deb").is_err());

        let url = resolve_endpoint_for(
            Some("https://updates.example.com/native/{{target}}/{{arch}}/{{bundle_type}}/{{current_version}}"),
            "v2.6.1",
            "darwin",
            "aarch64",
            "app",
        )?
        .ok_or_else(|| anyhow::anyhow!("expected endpoint URL"))?;
        assert_eq!(
            url.as_str(),
            "https://updates.example.com/native/darwin/aarch64/app/2.6.1"
        );
        Ok(())
    }

    #[test]
    fn parses_static_manifest_with_name_or_version_and_platform_priority() -> Result<()> {
        let json = r#"{
            "name": "v2.7.0",
            "platforms": {
                "windows-x86_64": {
                    "url": "https://example.com/generic.exe",
                    "signature": "sig-generic"
                },
                "windows-x86_64-nsis": {
                    "url": "https://example.com/setup.exe",
                    "signature": "sig-nsis"
                }
            }
        }"#;
        let candidates = platform_candidates_for("windows", "x86_64", "nsis");
        let resolved =
            parse_manifest_for(json, "2.6.1", &candidates)?.ok_or_else(|| anyhow::anyhow!("expected update"))?;
        assert_eq!(resolved.version, "2.7.0");
        assert_eq!(resolved.download_url.as_str(), "https://example.com/setup.exe");
        assert_eq!(resolved.signature, "sig-nsis");
        Ok(())
    }

    #[test]
    fn handles_both_version_and_name_fields_and_falls_back_to_generic_platform() -> Result<()> {
        let json = r#"{
            "version": "2.7.0",
            "name": "Clash Phoenix Native v2.7.0",
            "platforms": {
                "darwin-aarch64-app": { "url": "", "signature": "" },
                "darwin-aarch64": {
                    "url": "https://example.com/clash-phoenix.app.tar.gz",
                    "signature": "sig-mac"
                }
            }
        }"#;
        let candidates = platform_candidates_for("darwin", "aarch64", "app");
        let resolved =
            parse_manifest_for(json, "2.6.1", &candidates)?.ok_or_else(|| anyhow::anyhow!("expected update"))?;
        assert_eq!(resolved.version, "2.7.0");
        assert_eq!(
            resolved.download_url.as_str(),
            "https://example.com/clash-phoenix.app.tar.gz"
        );
        assert_eq!(resolved.signature, "sig-mac");
        Ok(())
    }

    #[test]
    fn version_comparison_and_build_to_stable() -> Result<()> {
        let json = r#"{
            "version": "2.6.1",
            "platforms": {
                "linux-x86_64-deb": {
                    "url": "https://example.com/app.deb",
                    "signature": "sig"
                }
            }
        }"#;
        let candidates = platform_candidates_for("linux", "x86_64", "deb");
        assert!(parse_manifest_for(json, "2.6.1", &candidates)?.is_none());
        assert!(parse_manifest_for(json, "2.6.2", &candidates)?.is_none());

        let build_upgrade = parse_manifest_for(json, "2.6.1+42", &candidates)?
            .ok_or_else(|| anyhow::anyhow!("expected build-to-stable update"))?;
        assert_eq!(build_upgrade.version, "2.6.1");
        Ok(())
    }

    #[test]
    fn rejects_insecure_download_url_and_missing_platform() {
        let insecure = r#"{
            "version": "2.7.0",
            "platforms": {
                "windows-x86_64-nsis": {
                    "url": "http://example.com/setup.exe",
                    "signature": "sig"
                }
            }
        }"#;
        let win_candidates = platform_candidates_for("windows", "x86_64", "nsis");
        assert!(parse_manifest_for(insecure, "2.6.1", &win_candidates).is_err());

        let mac_candidates = platform_candidates_for("darwin", "aarch64", "app");
        assert!(parse_manifest_for(insecure, "2.6.1", &mac_candidates).is_err());
    }

    #[test]
    fn appimage_never_selects_deb_or_rpm() {
        let candidates = platform_candidates_for("linux", "x86_64", "appimage");
        assert_eq!(candidates, vec!["linux-x86_64-appimage", "linux-x86_64"]);
    }
}
