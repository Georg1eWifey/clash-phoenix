use crate::target::TargetOs;
use anyhow::{Context as _, Result, bail};
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::{
    collections::BTreeMap,
    fmt::Write as _,
    fs::{self, File},
    io::{Read as _, Write as _},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// Upper bound for downloaded archives and resource files (128 MiB).
pub(crate) const MAX_DOWNLOAD_BYTES: usize = 128 * 1024 * 1024;
/// Upper bound for small metadata responses like `version.txt` or `.sha256sum` (64 KiB).
pub(crate) const MAX_TEXT_BYTES: usize = 64 * 1024;
/// Number of download attempts matching upstream `prebuild.mjs` (`retry: 5`).
const MAX_ATTEMPTS: usize = 5;
/// Version cache TTL in seconds (1 hour, matching `prebuild.mjs`).
const VERSION_CACHE_TTL_SECS: u64 = 3600;
/// MaxMind DB metadata section marker present in valid `.mmdb` files.
const MMDB_METADATA_MARKER: &[u8] = b"\xab\xcd\xefMaxMind.com";

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Format assertions applied before publishing downloaded or extracted bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExpectedFormat {
    ZipArchive,
    Gzip,
    Executable(TargetOs),
    Mmdb,
    GeoDat,
    ShellScript,
}

impl ExpectedFormat {
    /// Verifies that `bytes` match expected magic headers / structural invariants.
    pub(crate) fn verify(self, bytes: &[u8], label: &str) -> Result<()> {
        match self {
            Self::ZipArchive => {
                if bytes.len() < 4 || bytes[0] != 0x50 || bytes[1] != 0x4b {
                    bail!("{label} is not a valid zip archive (PK magic mismatch)");
                }
            }
            Self::Gzip => {
                if bytes.len() < 2 || bytes[0] != 0x1f || bytes[1] != 0x8b {
                    bail!("{label} is not a valid gzip stream (magic mismatch)");
                }
            }
            Self::Executable(os) => verify_executable_magic(bytes, os, label)?,
            Self::Mmdb => {
                // MaxMind DB metadata (including its 14-byte marker) resides within the final 128 KiB.
                let tail_start = bytes.len().saturating_sub(128 * 1024);
                if bytes.len() < MMDB_METADATA_MARKER.len()
                    || !contains_subslice(&bytes[tail_start..], MMDB_METADATA_MARKER)
                {
                    bail!("{label} is not a valid MaxMind DB (.mmdb) file");
                }
            }
            Self::GeoDat => {
                if bytes.len() < 1024 || looks_like_html_or_xml(bytes) {
                    bail!("{label} does not appear to be a valid binary .dat file");
                }
            }
            Self::ShellScript => {
                if !bytes.starts_with(b"#!") {
                    bail!("{label} is missing a `#!` script header");
                }
            }
        }
        Ok(())
    }
}

fn verify_executable_magic(bytes: &[u8], os: TargetOs, label: &str) -> Result<()> {
    if bytes.len() < 64 {
        bail!("{label} is too small ({} bytes) to be a valid executable", bytes.len());
    }
    match os {
        TargetOs::Windows => {
            if !bytes.starts_with(b"MZ") {
                bail!("{label} is not a valid Windows PE executable (MZ magic mismatch)");
            }
        }
        TargetOs::Linux => {
            if !bytes.starts_with(b"\x7fELF") {
                bail!("{label} is not a valid Linux ELF executable (ELF magic mismatch)");
            }
        }
        TargetOs::Macos => {
            let magic = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
            let is_macho = matches!(
                magic,
                0xFEED_FACE
                    | 0xCEFA_EDFE
                    | 0xFEED_FACF
                    | 0xCFFA_EDFE
                    | 0xCAFE_BABE
                    | 0xBEBA_FECA
                    | 0xCAFE_BABF
                    | 0xBFBA_FECA
            );
            if !is_macho {
                bail!("{label} is not a valid macOS Mach-O executable (magic 0x{magic:08x})");
            }
        }
    }
    Ok(())
}

fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || needle.len() > haystack.len() {
        return false;
    }
    haystack.windows(needle.len()).any(|window| window == needle)
}

fn looks_like_html_or_xml(bytes: &[u8]) -> bool {
    let prefix_len = bytes.len().min(64);
    let prefix = String::from_utf8_lossy(&bytes[..prefix_len]);
    let trimmed = prefix.trim_start().to_ascii_lowercase();
    trimmed.starts_with("<!doctype") || trimmed.starts_with("<html") || trimmed.starts_with("<?xml")
}

/// Safe HTTPS download client with bounded reads and retries.
pub(crate) struct DownloadClient {
    client: Client,
}

impl DownloadClient {
    /// Builds a rustls-backed HTTP client honoring standard proxy environment variables.
    pub(crate) fn new() -> Result<Self> {
        let client = Client::builder()
            .user_agent("clash-phoenix-xtask")
            .redirect(reqwest::redirect::Policy::limited(10))
            .connect_timeout(Duration::from_secs(30))
            .timeout(Duration::from_secs(180))
            .build()
            .context("failed to build HTTPS client")?;
        Ok(Self { client })
    }

    /// Downloads UTF-8 text from an HTTPS URL with retries.
    pub(crate) async fn fetch_text(&self, url: &str) -> Result<String> {
        let bytes = self.fetch_bytes(url, MAX_TEXT_BYTES).await?;
        String::from_utf8(bytes).with_context(|| format!("response from {url} is not valid UTF-8"))
    }

    /// Downloads raw bytes from an HTTPS URL with retries and a hard size cap.
    pub(crate) async fn fetch_bytes(&self, url: &str, max_bytes: usize) -> Result<Vec<u8>> {
        ensure_https_url(url)?;
        let mut last_error = None;

        for attempt in 1..=MAX_ATTEMPTS {
            match self.fetch_bytes_once(url, max_bytes).await {
                Ok(bytes) => return Ok(bytes),
                Err(error) => {
                    eprintln!("download attempt {attempt}/{MAX_ATTEMPTS} failed for {url}: {error:#}");
                    last_error = Some(error);
                    if attempt < MAX_ATTEMPTS {
                        let backoff_secs = 1_u64 << (attempt - 1).min(3);
                        tokio::time::sleep(Duration::from_secs(backoff_secs)).await;
                    }
                }
            }
        }

        Err(last_error.unwrap_or_else(|| anyhow::anyhow!("failed to download {url}")))
    }

    /// Fetches a sibling `.sha256sum` file when published upstream.
    ///
    /// Returns `Ok(None)` on 404/410 so missing optional checksum files do not break builds;
    /// returns `Ok(Some(hex))` when a valid 64-char SHA-256 digest is present.
    pub(crate) async fn fetch_optional_sha256sum(&self, checksum_url: &str) -> Result<Option<String>> {
        ensure_https_url(checksum_url)?;
        let response = self
            .client
            .get(checksum_url)
            .send()
            .await
            .with_context(|| format!("failed to query checksum file {checksum_url}"))?;

        if matches!(response.status(), StatusCode::NOT_FOUND | StatusCode::GONE) {
            return Ok(None);
        }
        if !response.status().is_success() {
            bail!(
                "checksum request for {checksum_url} failed with status {}",
                response.status()
            );
        }

        let bytes = read_bounded_body(response, MAX_TEXT_BYTES, checksum_url).await?;
        let text =
            String::from_utf8(bytes).with_context(|| format!("checksum file {checksum_url} is not valid UTF-8"))?;
        let digest = parse_sha256sum(&text)
            .with_context(|| format!("checksum file {checksum_url} did not contain a valid SHA-256 digest"))?;
        Ok(Some(digest))
    }

    async fn fetch_bytes_once(&self, url: &str, max_bytes: usize) -> Result<Vec<u8>> {
        let response = self
            .client
            .get(url)
            .send()
            .await
            .with_context(|| format!("request to {url} failed"))?;
        let status = response.status();
        if !status.is_success() {
            bail!("request to {url} returned HTTP status {status}");
        }
        read_bounded_body(response, max_bytes, url).await
    }
}

async fn read_bounded_body(mut response: reqwest::Response, max_bytes: usize, url: &str) -> Result<Vec<u8>> {
    if let Some(length) = response.content_length()
        && usize::try_from(length).is_ok_and(|len| len > max_bytes)
    {
        bail!("response from {url} ({length} bytes) exceeds limit of {max_bytes} bytes");
    }

    let mut buffer = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .with_context(|| format!("failed while streaming {url}"))?
    {
        if buffer.len().saturating_add(chunk.len()) > max_bytes {
            bail!("response from {url} exceeded limit of {max_bytes} bytes");
        }
        buffer.extend_from_slice(&chunk);
    }
    Ok(buffer)
}

fn ensure_https_url(url: &str) -> Result<()> {
    if !url.starts_with("https://") {
        bail!("refusing non-HTTPS download URL `{url}`");
    }
    Ok(())
}

/// Parses the leading 64-character lowercase SHA-256 hex digest from a `.sha256sum` line.
pub(crate) fn parse_sha256sum(contents: &str) -> Option<String> {
    let token = contents
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())?
        .split_whitespace()
        .next()?;
    if token.len() == 64 && token.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Some(token.to_ascii_lowercase())
    } else {
        None
    }
}

/// Computes lowercase hex SHA-256 of an in-memory byte slice.
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    encode_hex(&digest)
}

/// Computes lowercase hex SHA-256 of an on-disk file.
pub(crate) fn sha256_file(path: &Path) -> Result<String> {
    let mut file = File::open(path).with_context(|| format!("failed to open {} for hashing", path.display()))?;
    let mut hasher = Sha256::new();
    let mut chunk = [0_u8; 8 * 1024];
    loop {
        let read = file
            .read(&mut chunk)
            .with_context(|| format!("failed to read {} for hashing", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&chunk[..read]);
    }
    Ok(encode_hex(&hasher.finalize()))
}

fn encode_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Atomically writes `bytes` into `dest`, setting Unix permissions when applicable.
pub(crate) fn write_file_atomic(dest: &Path, bytes: &[u8], executable: bool) -> Result<()> {
    let parent = dest
        .parent()
        .with_context(|| format!("destination path has no parent: {}", dest.display()))?;
    fs::create_dir_all(parent).with_context(|| format!("failed to create directory {}", parent.display()))?;

    let temp_path = unique_temp_path(parent, dest);
    let write_result = (|| -> Result<()> {
        let mut file = File::options()
            .write(true)
            .create_new(true)
            .open(&temp_path)
            .with_context(|| format!("failed to create staging file {}", temp_path.display()))?;
        file.write_all(bytes)
            .with_context(|| format!("failed to write staging file {}", temp_path.display()))?;
        file.sync_all()
            .with_context(|| format!("failed to flush staging file {}", temp_path.display()))?;
        set_unix_permissions(&temp_path, executable)?;
        Ok(())
    })();

    if let Err(error) = write_result {
        let _ = fs::remove_file(&temp_path);
        return Err(error);
    }

    if let Err(error) = replace_file(&temp_path, dest) {
        let _ = fs::remove_file(&temp_path);
        return Err(error);
    }

    Ok(())
}

/// Staged executables must remain runnable after extraction.
#[cfg(unix)]
pub(crate) fn set_unix_permissions(path: &Path, executable: bool) -> Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    let mode = if executable { 0o755 } else { 0o644 };
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
        .with_context(|| format!("failed to set mode {mode:o} on {}", path.display()))
}

#[cfg(not(unix))]
#[expect(
    clippy::unnecessary_wraps,
    reason = "Unix hosts propagate errors from set_permissions"
)]
pub(crate) const fn set_unix_permissions(_: &Path, _: bool) -> Result<()> {
    Ok(())
}

/// Keep the previous file intact if the staged replacement cannot be installed.
pub(crate) fn replace_file(staged: &Path, dest: &Path) -> Result<()> {
    fs::rename(staged, dest).with_context(|| format!("failed to move {} into {}", staged.display(), dest.display()))
}

fn unique_temp_path(parent: &Path, dest: &Path) -> PathBuf {
    let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let stem = dest
        .file_name()
        .map_or_else(|| "artifact".to_owned(), |name| name.to_string_lossy().into_owned());
    parent.join(format!(".{stem}.{}.{seq}.tmp", std::process::id()))
}

/// Deterministic SHA-256 cache manifest stored under `target/xtask-cache/`.
#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct CacheManifest {
    pub(crate) entries: BTreeMap<String, CacheEntry>,
}

/// Single cached artifact record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CacheEntry {
    pub(crate) source: String,
    pub(crate) version: String,
    pub(crate) sha256: String,
}

impl CacheManifest {
    /// Loads an existing manifest or returns an empty manifest if absent or unreadable.
    pub(crate) fn load(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    /// Saves the manifest atomically as pretty-printed JSON.
    pub(crate) fn save(&self, path: &Path) -> Result<()> {
        let json = serde_json::to_vec_pretty(self).context("failed to serialize cache manifest")?;
        write_file_atomic(path, &json, false)
    }

    /// Returns `true` only when `target_path` exists and its on-disk SHA-256 matches the cached
    /// entry for the exact same `source` and `version`.
    pub(crate) fn is_up_to_date(
        &self,
        key: &str,
        target_path: &Path,
        expected_source: &str,
        expected_version: &str,
    ) -> bool {
        let Some(entry) = self.entries.get(key) else {
            return false;
        };
        if entry.source != expected_source || entry.version != expected_version {
            return false;
        }
        if !target_path.is_file() {
            return false;
        }
        sha256_file(target_path).is_ok_and(|digest| digest == entry.sha256)
    }

    /// Records a verified artifact digest in the manifest.
    pub(crate) fn record(&mut self, key: String, source: String, version: String, sha256: String) {
        self.entries.insert(
            key,
            CacheEntry {
                source,
                version,
                sha256,
            },
        );
    }
}

/// Short-lived cache for remote `version.txt` lookups when `Changelog.md` has no pinned Mihomo entry.
#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct VersionCache {
    entries: BTreeMap<String, CachedVersion>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedVersion {
    version: String,
    timestamp_secs: u64,
}

impl VersionCache {
    pub(crate) fn load(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    pub(crate) fn get_fresh(&self, key: &str) -> Option<&str> {
        let entry = self.entries.get(key)?;
        let now = now_unix_secs();
        if now.saturating_sub(entry.timestamp_secs) < VERSION_CACHE_TTL_SECS {
            Some(entry.version.as_str())
        } else {
            None
        }
    }

    pub(crate) fn insert_and_save(&mut self, path: &Path, key: String, version: String) -> Result<()> {
        self.entries.insert(
            key,
            CachedVersion {
                version,
                timestamp_secs: now_unix_secs(),
            },
        );
        let json = serde_json::to_vec_pretty(self).context("failed to serialize version cache")?;
        write_file_atomic(path, &json, false)
    }
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs())
}

#[cfg(test)]
mod tests {
    use super::{ExpectedFormat, parse_sha256sum, sha256_hex};
    use crate::target::TargetOs;

    #[test]
    fn parses_valid_sha256sum_lines() {
        let digest = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        assert_eq!(
            parse_sha256sum(&format!("{digest}  country.mmdb\n")),
            Some(digest.to_owned())
        );
        assert_eq!(parse_sha256sum("not-a-hash  country.mmdb\n"), None);
    }

    #[test]
    fn verifies_format_headers() {
        let mut pe = vec![0_u8; 64];
        pe[0] = b'M';
        pe[1] = b'Z';
        assert!(
            ExpectedFormat::Executable(TargetOs::Windows)
                .verify(&pe, "test.exe")
                .is_ok()
        );
        assert!(ExpectedFormat::Executable(TargetOs::Linux).verify(&pe, "test").is_err());

        let mut elf = vec![0_u8; 64];
        elf[..4].copy_from_slice(b"\x7fELF");
        assert!(ExpectedFormat::Executable(TargetOs::Linux).verify(&elf, "test").is_ok());

        let mmdb = b"payload\xab\xcd\xefMaxMind.commeta";
        assert!(ExpectedFormat::Mmdb.verify(mmdb, "Country.mmdb").is_ok());
        assert!(
            ExpectedFormat::Mmdb
                .verify(b"<html>404</html>", "Country.mmdb")
                .is_err()
        );

        assert_eq!(
            sha256_hex(b"hello"),
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
    }
}
