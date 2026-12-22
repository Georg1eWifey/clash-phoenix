mod install;
mod manifest;
mod verify;

use crate::{
    config::Config,
    core::{
        notification::{FrontendEvent, NotificationSystem},
        notify::desktop::needs_system_notification,
    },
    singleton,
    utils::{
        dirs,
        network::{NetworkManager, ProxyType},
        window_manager::WindowManager,
    },
};
use anyhow::{Context as _, Result};
use clash_verge_logging::{Type, logging};
use parking_lot::Mutex;
use reqwest::{StatusCode, Url};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    time::Duration,
};
use tokio_util::sync::CancellationToken;

/// Build-time HTTPS update feed override for native GPUI builds.
/// Never contact another application's release feed.
const NATIVE_UPDATE_ENDPOINT: Option<&str> = option_env!("CVR_UPDATE_ENDPOINT");

/// A distribution must explicitly opt in with its own verification key.
const UPDATER_PUBKEY: &str = match option_env!("CVR_UPDATE_PUBKEY") {
    Some(key) => key,
    None => "",
};

const MANIFEST_TIMEOUT_SECS: u64 = 30;
/// Well above any desktop installer, low enough to prevent unbounded memory growth.
const MAX_UPDATE_BYTES: usize = 512 * 1024 * 1024;

pub struct SilentUpdater {
    manual_cancel: Mutex<Option<CancellationToken>>,
    background_cancel: Mutex<Option<CancellationToken>>,
    download_lock: tokio::sync::Mutex<()>,
    /// Downloaded and verified, waiting for the user to install it.
    ready: Mutex<Option<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallUpdateOutcome {
    Installed,
    Cancelled,
    UpdateChanged,
}

singleton!(SilentUpdater, SILENT_UPDATER);

impl SilentUpdater {
    const fn new() -> Self {
        Self {
            manual_cancel: Mutex::new(None),
            background_cancel: Mutex::new(None),
            download_lock: tokio::sync::Mutex::const_new(()),
            ready: Mutex::new(None),
        }
    }
}

#[derive(Debug, Clone)]
struct Update {
    version: String,
    download_url: Url,
    signature: String,
    proxy_type: ProxyType,
}

impl Update {
    fn verify(&self, bytes: &[u8]) -> Result<()> {
        verify::verify_signature(UPDATER_PUBKEY, &self.signature, bytes)
    }
}

#[derive(Serialize, Deserialize)]
struct UpdateCacheMeta {
    version: String,
}

impl SilentUpdater {
    fn cache_dir() -> Result<PathBuf> {
        Ok(dirs::app_home_dir()?.join("update_cache"))
    }

    /// Writes the payload through a temp file so a crash leaves no partial `pending_update.bin`;
    /// installer-sized IO stays off the async runtime.
    async fn write_cache(bytes: Vec<u8>, version: &str) -> Result<()> {
        let cache_dir = Self::cache_dir()?;
        Self::write_cache_in(cache_dir, bytes, version).await
    }

    async fn write_cache_in(cache_dir: PathBuf, bytes: Vec<u8>, version: &str) -> Result<()> {
        let version = version.to_owned();
        tokio::task::spawn_blocking(move || -> Result<()> {
            std::fs::create_dir_all(&cache_dir)
                .with_context(|| format!("failed to create update cache directory {}", cache_dir.display()))?;

            let bin_path = cache_dir.join("pending_update.bin");
            let tmp_path = cache_dir.join("pending_update.bin.tmp");
            std::fs::write(&tmp_path, &bytes)
                .with_context(|| format!("failed to write update cache {}", tmp_path.display()))?;
            std::fs::rename(&tmp_path, &bin_path)
                .with_context(|| format!("failed to rename update cache {}", bin_path.display()))?;

            let meta = UpdateCacheMeta { version };
            let meta_path = cache_dir.join("pending_update.json");
            std::fs::write(&meta_path, serde_json::to_string_pretty(&meta)?)
                .with_context(|| format!("failed to write update metadata {}", meta_path.display()))?;

            logging!(
                info,
                Type::System,
                "Update cache written: version={}, size={} bytes",
                meta.version,
                bytes.len()
            );
            Ok(())
        })
        .await?
    }

    async fn read_and_verify_cache(cache_dir: &Path, signature: &str) -> Result<Vec<u8>> {
        let bin_path = cache_dir.join("pending_update.bin");
        let signature = signature.to_owned();
        tokio::task::spawn_blocking(move || -> Result<Vec<u8>> {
            let bytes = std::fs::read(&bin_path)
                .with_context(|| format!("failed to read update cache {}", bin_path.display()))?;
            verify::verify_signature(UPDATER_PUBKEY, &signature, &bytes)?;
            Ok(bytes)
        })
        .await?
    }

    fn read_cache_meta(cache_dir: &Path) -> Result<UpdateCacheMeta> {
        let meta_path = cache_dir.join("pending_update.json");
        let content = std::fs::read_to_string(meta_path)?;
        Ok(serde_json::from_str(&content)?)
    }

    pub(crate) fn ready_version(&self) -> Option<String> {
        #[cfg(feature = "ui-test")]
        if let Ok(version) = std::env::var("CVR_UI_TEST_UPDATE") {
            return Some(version);
        }
        self.ready.lock().clone()
    }

    /// Daily checks report the same version again, so only a change is announced.
    fn set_ready(&self, version: Option<&str>) {
        {
            let mut ready = self.ready.lock();
            if ready.as_deref() == version {
                return;
            }
            *ready = version.map(str::to_owned);
        }
        NotificationSystem::send_event(FrontendEvent::UpdateReadyChanged);
        if let Some(version) = version
            && needs_system_notification(WindowManager::get_main_window_state())
            && let Err(error) = crate::desktop::system_notification(
                "update",
                "Clash Phoenix".to_owned(),
                crate::ui::new_version_label(version),
            )
        {
            logging!(warn, Type::System, "Could not announce update v{version}: {error:#}");
        }
    }

    async fn delete_cache() {
        Self::global().set_ready(None);
        if let Ok(cache_dir) = Self::cache_dir() {
            Self::delete_cache_in(cache_dir).await;
        }
    }

    async fn delete_cache_in(cache_dir: PathBuf) {
        if cache_dir.exists() {
            let display = cache_dir.display().to_string();
            match tokio::task::spawn_blocking(move || std::fs::remove_dir_all(&cache_dir)).await {
                Ok(Ok(())) => logging!(info, Type::System, "Update cache deleted"),
                Ok(Err(e)) => logging!(warn, Type::System, "Failed to delete update cache {display}: {e}"),
                Err(e) => logging!(warn, Type::System, "Failed to delete update cache {display}: {e}"),
            }
        }
    }

    /// Returns the cached installer for `update`, deleting a cache that does not match it.
    async fn verified_cache(update: &Update) -> Option<Vec<u8>> {
        let cache_dir = Self::cache_dir().ok()?;
        Self::verified_cache_in(&cache_dir, update).await
    }

    async fn verified_cache_in(cache_dir: &Path, update: &Update) -> Option<Vec<u8>> {
        let meta = match Self::read_cache_meta(cache_dir) {
            Ok(meta) => meta,
            // A bin without its meta comes from an interrupted write.
            Err(_) => {
                Self::delete_cache_in(cache_dir.to_path_buf()).await;
                return None;
            }
        };
        let bytes = if meta.version == update.version {
            Self::read_and_verify_cache(cache_dir, &update.signature).await
        } else {
            Err(anyhow::anyhow!("server offers v{}", update.version))
        };
        match bytes {
            Ok(bytes) => Some(bytes),
            Err(e) => {
                logging!(
                    info,
                    Type::System,
                    "Update cache v{} is unusable: {e:#}, cleaning up",
                    meta.version
                );
                Self::delete_cache_in(cache_dir.to_path_buf()).await;
                None
            }
        }
    }
}

pub fn is_build_to_stable(current: &str, remote: &str) -> bool {
    let Some((base, build)) = current.trim_start_matches('v').split_once('+') else {
        return false;
    };
    !build.is_empty() && !base.contains('-') && base == remote.trim_start_matches('v')
}

/// Maps UI language to one of the three NSIS translations, defaulting to English.
#[cfg(target_os = "windows")]
fn nsis_language_id(app_language: &str) -> &'static str {
    match app_language {
        "zh" | "zhtw" => "2052", // SimpChinese
        "ru" => "1049",          // Russian
        "vi" => "1066",          // Vietnamese
        _ => "1033",             // English
    }
}

/// Same wire shape as the updater plugin's JS `DownloadEvent`, plus `Installing` when the
/// install starts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "event", content = "data")]
pub enum DownloadEvent {
    #[serde(rename_all = "camelCase")]
    Started {
        content_length: Option<u64>,
    },
    #[serde(rename_all = "camelCase")]
    Progress {
        chunk_length: usize,
    },
    Finished,
    Installing,
}

const MIRRORS: [&str; 2] = ["https://update.hwdns.net/", "https://gh-proxy.org/"];
/// A source delivering less than this per window is dropped for the next one.
const MIN_PROGRESS: u64 = 1024 * 1024;
const PROGRESS_WINDOW: Duration = Duration::from_secs(30);
#[cfg(not(windows))]
const INSTALL_TIMEOUT: Duration = Duration::from_secs(120);

/// The manifest's URL, then the other mirror, then GitHub itself.
fn download_sources(url: &Url) -> Vec<Url> {
    let origin = MIRRORS
        .iter()
        .find_map(|mirror| url.as_str().strip_prefix(mirror))
        .unwrap_or(url.as_str());
    let mut sources = vec![url.clone()];
    if origin.starts_with("https://github.com/") {
        let candidates = MIRRORS.iter().map(|mirror| format!("{mirror}{origin}"));
        for candidate in candidates.chain([origin.to_owned()]) {
            if let Ok(candidate) = Url::parse(&candidate)
                && candidate.scheme() == "https"
                && !sources.contains(&candidate)
            {
                sources.push(candidate);
            }
        }
    }
    sources
}

/// Tries every source with a throughput floor, then again stopping only on a stall, so a link
/// that is slow everywhere still finishes.
async fn download(update: &Update, on_event: impl Fn(DownloadEvent) + Sync) -> Result<Vec<u8>> {
    let sources = download_sources(&update.download_url);
    let mut last_error = None;
    for floor in [MIN_PROGRESS, 1] {
        for url in &sources {
            logging!(info, Type::System, "Downloading update v{} from {url}", update.version);
            match download_from(update, url, floor, &on_event).await {
                Ok(bytes) => {
                    on_event(DownloadEvent::Finished);
                    return Ok(bytes);
                }
                Err(e) => {
                    logging!(warn, Type::System, "Update download from {url} failed: {e:#}");
                    last_error = Some(e);
                }
            }
        }
    }
    Err(last_error.unwrap_or_else(|| anyhow::anyhow!("no update download source")))
}

async fn download_from(
    update: &Update,
    url: &Url,
    floor: u64,
    on_event: &(impl Fn(DownloadEvent) + Sync),
) -> Result<Vec<u8>> {
    let bytes = {
        let received = AtomicU64::new(0);
        let started = AtomicBool::new(false);
        let on_chunk = |chunk_length: usize, content_length: Option<u64>| {
            if !started.swap(true, Ordering::Relaxed) {
                on_event(DownloadEvent::Started { content_length });
            }
            received.fetch_add(chunk_length as u64, Ordering::Relaxed);
            on_event(DownloadEvent::Progress { chunk_length });
        };
        let network = NetworkManager::new();
        let fetch = network.get_bytes(
            url.as_str(),
            update.proxy_type,
            PROGRESS_WINDOW.as_secs(),
            MAX_UPDATE_BYTES,
            &on_chunk,
        );
        tokio::pin!(fetch);
        let mut seen = 0;
        loop {
            tokio::select! {
                result = &mut fetch => break result?,
                () = tokio::time::sleep(PROGRESS_WINDOW) => {
                    let total = received.load(Ordering::Relaxed);
                    anyhow::ensure!(total - seen >= floor, "only {} bytes in {PROGRESS_WINDOW:?}", total - seen);
                    seen = total;
                }
            }
        }
    };

    // Verify before returning so a corrupted mirror fails over to the next source.
    let signature = update.signature.clone();
    tokio::task::spawn_blocking(move || -> Result<Vec<u8>> {
        verify::verify_signature(UPDATER_PUBKEY, &signature, &bytes)?;
        Ok(bytes)
    })
    .await?
}

impl SilentUpdater {
    fn configured_endpoint() -> Result<Option<Url>> {
        let url = manifest::resolve_endpoint(NATIVE_UPDATE_ENDPOINT, env!("CARGO_PKG_VERSION"))?;
        if url.is_some() {
            verify::parse_public_key(UPDATER_PUBKEY).context("a native feed requires CVR_UPDATE_PUBKEY")?;
        }
        Ok(url)
    }

    pub(crate) fn available() -> bool {
        matches!(Self::configured_endpoint(), Ok(Some(_)))
    }

    fn require_configured_endpoint() -> Result<Url> {
        Self::configured_endpoint()?.ok_or_else(|| {
            anyhow::anyhow!(
                "Native update endpoint is not configured for this build; \
                 set CVR_UPDATE_ENDPOINT to an HTTPS update feed URL at build time"
            )
        })
    }

    async fn check_endpoint_via(endpoint: &Url, proxy: ProxyType) -> Result<Option<Update>> {
        let response = NetworkManager::new()
            .get(endpoint.as_str(), proxy, Some(MANIFEST_TIMEOUT_SECS), None, false)
            .await
            .with_context(|| format!("{proxy:?} could not reach {endpoint}"))?;

        if response.status() == StatusCode::NO_CONTENT {
            return Ok(None);
        }
        anyhow::ensure!(
            response.status().is_success(),
            "update feed {endpoint} returned status {}",
            response.status()
        );

        let Some(release) = manifest::parse_manifest(response.text(), env!("CARGO_PKG_VERSION"))? else {
            return Ok(None);
        };
        Ok(Some(Update {
            version: release.version,
            download_url: release.download_url,
            signature: release.signature,
            proxy_type: proxy,
        }))
    }

    async fn check_endpoint(endpoint: &Url) -> Result<Option<Update>> {
        let mut last_error = None;
        for proxy in [ProxyType::Localhost, ProxyType::System, ProxyType::None] {
            match Self::check_endpoint_via(endpoint, proxy).await {
                Ok(update) => return Ok(update),
                Err(err) => {
                    logging!(
                        debug,
                        Type::System,
                        "Updater manifest check via {proxy:?} failed: {err:#}"
                    );
                    last_error = Some(err);
                }
            }
        }

        Err(last_error.unwrap_or_else(|| anyhow::anyhow!("failed to check update feed {endpoint}")))
    }

    async fn check_configured() -> Result<Option<Update>> {
        let endpoint = Self::require_configured_endpoint()?;
        Self::check_endpoint(&endpoint).await
    }

    /// Checks the configured native update feed and returns the available version string for UI display.
    pub async fn check_update(&self) -> Result<Option<String>> {
        Ok(Self::check_configured().await?.map(|update| update.version))
    }

    /// Installs verified bytes, dropping the cache first so a failure leaves nothing to
    /// re-trigger. A timeout abandons the await, not the detached install task; a successful
    /// Windows install leaves relaunch to the installer.
    async fn install(update: Update, bytes: Vec<u8>) -> Result<()> {
        #[cfg(target_os = "windows")]
        let lang_id = {
            let verge_lang = Config::verge().await.latest_arc().language.clone();
            nsis_language_id(&clash_verge_i18n::current_language(verge_lang.as_deref()))
        };

        Self::delete_cache().await;
        #[cfg(target_os = "windows")]
        {
            // Stage and verify before stopping anything. A rejected elevation
            // prompt must leave the existing application usable.
            let staged = tokio::task::spawn_blocking(move || {
                update.verify(&bytes)?;
                install::windows::stage(&bytes, &update.download_url)
            })
            .await??;
            let manager = crate::core::CoreManager::global();
            let restore = *manager.get_running_mode() != crate::core::manager::RunningMode::NotRunning;
            let cleanup =
                crate::feat::run_exit_cleanup_flow(crate::core::notify::NoticeStatus::AppRestartCoreStopFailed).await;
            anyhow::ensure!(
                cleanup.core_stopped,
                "The running core could not be stopped for the update"
            );
            let launched = tokio::task::spawn_blocking(move || install::windows::launch(staged, lang_id))
                .await
                .map_err(anyhow::Error::from)
                .and_then(std::convert::identity);
            if let Err(err) = launched {
                crate::core::handle::Handle::global().clear_is_exiting();
                if restore {
                    crate::feat::restart_clash_core().await;
                }
                return Err(err);
            }
            crate::utils::server::shutdown_embedded_server();
            crate::desktop::exit(false);
            Ok(())
        }
        #[cfg(not(target_os = "windows"))]
        {
            let install = tokio::task::spawn_blocking(move || -> Result<()> {
                update.verify(&bytes)?;
                install::install_package(&bytes, &update.download_url)
            });
            match tokio::time::timeout(INSTALL_TIMEOUT, install).await {
                Ok(result) => Ok(result??),
                Err(_) => Err(anyhow::anyhow!(
                    "install timed out after {INSTALL_TIMEOUT:?}; it may still finish in the background"
                )),
            }
        }
    }

    /// Installs `version` for the update dialog, reusing the cache when it holds that version;
    /// a changed offer must be confirmed again before downloading or installing it.
    pub async fn install_update(
        &self,
        version: &str,
        on_event: impl Fn(DownloadEvent) + Sync,
    ) -> Result<InstallUpdateOutcome> {
        let cancel = CancellationToken::new();
        {
            let mut slot = self.manual_cancel.lock();
            anyhow::ensure!(slot.is_none(), "an update install is already in progress");
            *slot = Some(cancel.clone());
        }
        let prepared = tokio::select! {
            prepared = self.prepare_install(version, &on_event) => Some(prepared),
            () = cancel.cancelled() => None,
        };
        // `cancel_download` cancels under the lock, so once the token is taken back its state is
        // final; a cancel during the last synchronous poll of `prepare_install` still wins.
        let _ = self.manual_cancel.lock().take();
        let Some(prepared) = prepared.filter(|_| !cancel.is_cancelled()).transpose()? else {
            logging!(info, Type::System, "Update v{version} cancelled");
            return Ok(InstallUpdateOutcome::Cancelled);
        };
        let Some((update, bytes)) = prepared else {
            return Ok(InstallUpdateOutcome::UpdateChanged);
        };

        logging!(info, Type::System, "Installing update v{version}...");
        on_event(DownloadEvent::Installing);
        Self::install(update, bytes).await?;
        Ok(InstallUpdateOutcome::Installed)
    }

    async fn prepare_install(
        &self,
        version: &str,
        on_event: &(impl Fn(DownloadEvent) + Sync),
    ) -> Result<Option<(Update, Vec<u8>)>> {
        let Some(update) = Self::check_configured()
            .await?
            .filter(|update| update.version == version)
        else {
            return Ok(None);
        };
        let _download_guard = self.download_lock.lock().await;
        let bytes = match Self::verified_cache(&update).await {
            Some(bytes) => bytes,
            None => download(&update, on_event).await?,
        };
        Ok(Some((update, bytes)))
    }

    pub fn cancel_download(&self) {
        if let Some(cancel) = self.manual_cancel.lock().as_ref() {
            cancel.cancel();
        }
    }

    /// Drops the downloaded update and aborts a background download in flight.
    pub async fn discard_pending(&self) {
        let cancel = self.background_cancel.lock().take();
        if let Some(cancel) = cancel {
            cancel.cancel();
        }
        Self::delete_cache().await;
    }
}

impl SilentUpdater {
    async fn check_and_download(&self, endpoint: &Url) -> Result<()> {
        // Registered before reading the switch, so `discard_pending` either cancels it or ran first.
        let cancel = CancellationToken::new();
        *self.background_cancel.lock() = Some(cancel.clone());
        let auto_check = Config::verge().await.latest_arc().auto_check_update.unwrap_or(true);
        if !auto_check {
            logging!(debug, Type::System, "Silent update skipped: auto_check_update is false");
            return Ok(());
        }

        logging!(info, Type::System, "Silent updater: checking for updates...");

        let update = match Self::check_endpoint(endpoint).await {
            Ok(Some(update)) => update,
            Ok(None) => {
                self.set_ready(None);
                logging!(info, Type::System, "Silent updater: no update available");
                return Ok(());
            }
            Err(e) => {
                logging!(warn, Type::System, "Silent updater: check failed: {e}");
                return Err(e);
            }
        };

        let version = update.version.as_str();
        logging!(info, Type::System, "Silent updater: update available: v{version}");

        let download_guard = self.download_lock.lock().await;
        // A discard that arrived while waiting for the lock must not start a doomed download.
        if cancel.is_cancelled() {
            return Ok(());
        }

        if Self::verified_cache(&update).await.is_some() {
            logging!(info, Type::System, "Silent updater: v{version} already cached");
        } else {
            logging!(info, Type::System, "Silent updater: downloading v{version}...");
            let downloaded = tokio::select! {
                bytes = download(&update, |_| {}) => Some(bytes),
                () = cancel.cancelled() => None,
            };
            let Some(bytes) = downloaded else {
                logging!(info, Type::System, "Silent updater: download cancelled");
                return Ok(());
            };
            let bytes = bytes?;
            logging!(info, Type::System, "Silent updater: download complete");
            Self::write_cache(bytes, version).await?;
        }
        drop(download_guard);

        // Serialized with `discard_pending` in the verge patch, which holds the same lock;
        // the deletion itself is idempotent, so it runs after the lock.
        let discard = {
            let _config_write = Config::lock_config_write().await;
            cancel.is_cancelled() || !Config::verge().await.latest_arc().auto_check_update.unwrap_or(true)
        };
        if discard {
            logging!(
                info,
                Type::System,
                "Silent updater: auto check was disabled, discarding v{version}"
            );
            Self::delete_cache().await;
            return Ok(());
        }

        logging!(
            info,
            Type::System,
            "Silent updater: v{version} ready to install from the update dialog"
        );
        self.set_ready(Some(version));
        Ok(())
    }

    pub async fn start_background_check(&self) {
        let endpoint = match Self::configured_endpoint() {
            Ok(Some(endpoint)) => endpoint,
            Ok(None) => {
                logging!(
                    info,
                    Type::System,
                    "Silent updater: native update endpoint is not configured; background update checks disabled"
                );
                return;
            }
            Err(err) => {
                logging!(
                    warn,
                    Type::System,
                    "Silent updater: invalid CVR_UPDATE_ENDPOINT ({err:#}); background update checks disabled"
                );
                return;
            }
        };

        // Permanent watcher: daily update cycles for the lifetime of the app.
        logging!(info, Type::System, "Silent updater: background task started");

        tokio::time::sleep(Duration::from_secs(10)).await;

        loop {
            if let Err(e) = self.check_and_download(&endpoint).await {
                logging!(warn, Type::System, "Silent updater: cycle error: {e}");
            }

            tokio::time::sleep(Duration::from_secs(24 * 60 * 60)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{NATIVE_UPDATE_ENDPOINT, SilentUpdater, Update, download_sources, is_build_to_stable};
    use crate::utils::network::ProxyType;
    use anyhow::Result;
    use reqwest::Url;

    #[test]
    fn is_build_to_stable_matches_build_metadata_to_the_same_base() {
        assert!(is_build_to_stable("2.4.3+5", "2.4.3"));
        assert!(!is_build_to_stable("2.4.3+5", "2.4.4"));
        assert!(!is_build_to_stable("2.4.3", "2.4.3"));
        assert!(!is_build_to_stable("2.4.3-beta+5", "2.4.3"));
    }

    #[test]
    fn download_sources_expands_github_mirrors_and_preserves_https() -> Result<()> {
        let mirrored =
            Url::parse("https://update.hwdns.net/https://github.com/org/repo/releases/download/v1.0.0/app.exe")?;
        let sources = download_sources(&mirrored);
        assert_eq!(sources.len(), 3);
        assert_eq!(
            sources[0].as_str(),
            "https://update.hwdns.net/https://github.com/org/repo/releases/download/v1.0.0/app.exe"
        );
        assert_eq!(
            sources[1].as_str(),
            "https://gh-proxy.org/https://github.com/org/repo/releases/download/v1.0.0/app.exe"
        );
        assert_eq!(
            sources[2].as_str(),
            "https://github.com/org/repo/releases/download/v1.0.0/app.exe"
        );

        let custom = Url::parse("https://updates.example.com/native/app.exe")?;
        assert_eq!(download_sources(&custom), vec![custom]);
        Ok(())
    }

    #[tokio::test]
    async fn unconfigured_endpoint_fails_manual_check_and_skips_background() {
        if NATIVE_UPDATE_ENDPOINT.is_some_and(|value| !value.trim().is_empty()) {
            return;
        }
        let updater = SilentUpdater::new();
        let err = updater.check_update().await;
        assert!(err.is_err());
        // Returns immediately with no background network when unconfigured.
        updater.start_background_check().await;
    }

    #[tokio::test]
    async fn cache_rejects_mismatched_version_and_invalid_signature() -> Result<()> {
        let cache_dir = std::env::temp_dir().join(format!("cvr-updater-cache-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cache_dir);

        SilentUpdater::write_cache_in(cache_dir.clone(), b"tampered".to_vec(), "2.7.0").await?;
        assert!(cache_dir.join("pending_update.bin").is_file());
        assert!(cache_dir.join("pending_update.json").is_file());

        let update = Update {
            version: "2.7.0".to_owned(),
            download_url: Url::parse("https://updates.example.com/app.exe")?,
            signature: "invalid-signature".to_owned(),
            proxy_type: ProxyType::None,
        };
        assert!(SilentUpdater::verified_cache_in(&cache_dir, &update).await.is_none());
        assert!(!cache_dir.exists());

        SilentUpdater::write_cache_in(cache_dir.clone(), b"payload".to_vec(), "2.6.9").await?;
        assert!(SilentUpdater::verified_cache_in(&cache_dir, &update).await.is_none());
        assert!(!cache_dir.exists());
        Ok(())
    }
}
