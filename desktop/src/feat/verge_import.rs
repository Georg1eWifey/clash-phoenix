use crate::{
    config::{
        Config, IProfiles, IVerge, mihomo_yaml,
        profiles::{self, PROFILE_WRITE_LOCK, load_profiles},
        with_encryption,
    },
    constants::files::DNS_CONFIG,
    core::{
        CoreManager, Timer,
        backup::WEBDAV_KEYS,
        notify::{Refresh, announce},
        tray::Tray,
    },
    process::AsyncHandler,
    utils::dirs,
};
use anyhow::{Context as _, Result, anyhow, bail};
use nanoid::nanoid;
use phoenix_logging::{Type, logging, logging_error};
use phoenix_profile::is_valid_profile_filename;
use serde_yaml_ng::{Mapping, Value};
use std::{
    fs::{self, OpenOptions},
    io::Write as _,
    mem::DropGuard,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

const PROTECTED_CLASH_KEYS: [&str; 4] = [
    "secret",
    "external-controller",
    "external-controller-pipe",
    "external-controller-unix",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClashVergeSummary {
    pub remote_count: usize,
    pub local_count: usize,
    pub has_verge_config: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClashVergeImportOptions {
    pub import_profiles: bool,
    pub import_settings: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ClashVergeImportReport {
    pub imported_remote: usize,
    pub imported_local: usize,
    pub imported_settings: bool,
    pub skipped_existing: usize,
    pub skipped_missing: Vec<String>,
    pub skipped_file_conflict: Vec<String>,
}

struct PreparedImport {
    new_files: Vec<(PathBuf, Vec<u8>)>,
    replace_files: Vec<(PathBuf, Vec<u8>)>,
    verge: Option<IVerge>,
    report: ClashVergeImportReport,
}

/// Strictly read-only inspection of a Clash Verge Rev data directory.
pub fn inspect_clash_verge_dir(source_dir: &Path) -> Option<ClashVergeSummary> {
    if !source_dir.is_dir() {
        return None;
    }

    let (remote_count, local_count) = fs::read_to_string(source_dir.join(dirs::PROFILE_YAML))
        .ok()
        .and_then(|raw| serde_yaml_ng::from_str::<IProfiles>(&raw).ok())
        .map_or((0, 0), |profiles| profiles.user_profile_counts());

    let has_verge_config = source_dir.join(dirs::VERGE_CONFIG).is_file();

    if remote_count > 0 || local_count > 0 || has_verge_config {
        Some(ClashVergeSummary {
            remote_count,
            local_count,
            has_verge_config,
        })
    } else {
        None
    }
}

/// Result of the last detection, for callers that cannot wait for a new one.
static SOURCE_FOUND: AtomicBool = AtomicBool::new(false);

pub fn clash_verge_source_found() -> bool {
    SOURCE_FOUND.load(Ordering::Relaxed)
}

pub async fn detect_clash_verge_source() -> Option<ClashVergeSummary> {
    let found = find_clash_verge_source().await;
    SOURCE_FOUND.store(found.is_some(), Ordering::Relaxed);
    found
}

async fn find_clash_verge_source() -> Option<ClashVergeSummary> {
    let source = dirs::clash_verge_home_dir()?;
    if dirs::app_home_dir().ok().as_ref() == Some(&source) {
        return None;
    }
    AsyncHandler::spawn_blocking(move || inspect_clash_verge_dir(&source))
        .await
        .ok()
        .flatten()
}

pub async fn check_first_run_verge_import() -> Result<Option<ClashVergeSummary>> {
    // Runs even when there is nothing to offer, because the settings search uses the result.
    let source = detect_clash_verge_source().await;
    if Config::profiles().await.latest_arc().has_user_profiles() {
        return Ok(None);
    }
    if tokio::fs::try_exists(dirs::clash_verge_import_marker_path()?).await? {
        return Ok(None);
    }
    Ok(source)
}

pub async fn write_clash_verge_import_marker() -> Result<()> {
    let marker = dirs::clash_verge_import_marker_path()?;
    if let Some(parent) = marker.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    tokio::fs::write(&marker, b"").await?;
    Ok(())
}

/// Parses a Clash Verge `verge.yaml` while removing encrypted WebDAV credentials before
/// deserialization, forcing network/autostart toggles off, and validating `clash_core`.
pub(crate) fn prepare_imported_verge(
    raw_yaml: &str,
    current: &IVerge,
    is_core_installed: impl Fn(&str) -> bool,
) -> Result<IVerge> {
    let value: Value = serde_yaml_ng::from_str(raw_yaml).context("failed to parse Clash Verge verge.yaml")?;
    let mut map = match value {
        Value::Mapping(map) => map,
        Value::Null => Mapping::new(),
        _ => bail!("Clash Verge verge.yaml must be a YAML mapping"),
    };

    // WebDAV credentials are encrypted with Clash Verge's own key; strip them before deserializing.
    for key in WEBDAV_KEYS {
        map.remove(key);
    }

    let imported: IVerge =
        serde_yaml_ng::from_value(Value::Mapping(map)).context("failed to decode Clash Verge verge.yaml")?;

    let mut next = current.clone();
    next.patch_config(&imported);
    for (uid, settings) in imported.profile_dns_settings {
        next.profile_dns_settings.insert(uid, settings);
    }
    if next.start_page.as_deref() == Some("/home") {
        next.start_page = Some("/".into());
    }

    next.enable_system_proxy = Some(false);
    next.enable_tun_mode = Some(false);
    next.enable_auto_launch = Some(false);

    next.webdav_url.clone_from(&current.webdav_url);
    next.webdav_username.clone_from(&current.webdav_username);
    next.webdav_password.clone_from(&current.webdav_password);
    next.backup_dir.clone_from(&current.backup_dir);

    let selected_core = imported
        .clash_core
        .as_deref()
        .map(str::trim)
        .filter(|core| IVerge::VALID_CLASH_CORES.contains(core) && is_core_installed(core))
        .unwrap_or(IVerge::BUNDLED_CLASH_CORE);
    next.clash_core = Some(selected_core.into());

    Ok(next)
}

/// Parses a Clash Verge `config.yaml`, keeping Phoenix's controller/secret keys and forcing
/// `tun.enable` to `false`.
pub(crate) fn prepare_imported_clash_config(raw_yaml: &str, current: &Mapping) -> Result<Mapping> {
    let value: Value = serde_yaml_ng::from_str(raw_yaml).context("failed to parse Clash Verge config.yaml")?;
    let mut map = match value {
        Value::Mapping(map) => map,
        Value::Null => Mapping::new(),
        _ => bail!("Clash Verge config.yaml must be a YAML mapping"),
    };

    for key in PROTECTED_CLASH_KEYS {
        map.remove(key);
        if let Some(existing) = current.get(key) {
            map.insert(Value::from(key), existing.clone());
        }
    }

    match map.get_mut("tun") {
        Some(Value::Mapping(tun)) => {
            tun.insert(Value::from("enable"), Value::Bool(false));
        }
        Some(_) | None => {
            let mut tun = current
                .get("tun")
                .and_then(Value::as_mapping)
                .cloned()
                .unwrap_or_default();
            tun.insert(Value::from("enable"), Value::Bool(false));
            map.insert(Value::from("tun"), Value::Mapping(tun));
        }
    }

    Ok(map)
}

/// Returns whether the file has any settings. An empty one must not replace the defaults.
fn has_dns_config(raw_yaml: &str) -> Result<bool> {
    let value: Value = serde_yaml_ng::from_str(raw_yaml).context("failed to parse Clash Verge dns_config.yaml")?;
    match value {
        Value::Mapping(map) => Ok(!map.is_empty()),
        Value::Null => Ok(false),
        _ => bail!("Clash Verge dns_config.yaml must be a YAML mapping"),
    }
}

fn with_yaml_header(header: &str, body: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(header.len() + 2 + body.len());
    out.extend_from_slice(header.as_bytes());
    out.extend_from_slice(b"\n\n");
    out.extend_from_slice(body.as_bytes());
    out
}

fn prepare_profiles_stage(
    source_dir: &Path,
    target_dir: &Path,
    current_profiles: &IProfiles,
    new_files: &mut Vec<(PathBuf, Vec<u8>)>,
    replace_files: &mut Vec<(PathBuf, Vec<u8>)>,
    report: &mut ClashVergeImportReport,
) -> Result<()> {
    let source_profiles_path = source_dir.join(dirs::PROFILE_YAML);
    if !source_profiles_path.exists() {
        return Ok(());
    }
    let raw = fs::read_to_string(&source_profiles_path)
        .with_context(|| format!("failed to read {}", source_profiles_path.display()))?;
    let source_profiles: IProfiles =
        serde_yaml_ng::from_str(&raw).with_context(|| format!("failed to parse {}", source_profiles_path.display()))?;

    let source_profiles_dir = source_dir.join("profiles");
    let target_profiles_dir = target_dir.join("profiles");
    let mut plan = current_profiles.plan_additive_import(
        &source_profiles,
        |file| source_profiles_dir.join(file).is_file(),
        |file| target_profiles_dir.join(file).exists(),
    )?;

    // Phoenix raised its own intervals once already, so it will not visit these.
    plan.merged
        .raise_short_update_intervals(crate::constants::profile::MIN_UPDATE_INTERVAL);

    for copy in &plan.files_to_copy {
        let src_path = source_profiles_dir.join(copy.source_file.as_str());
        let bytes = fs::read(&src_path).with_context(|| format!("failed to read {}", src_path.display()))?;
        let dest_path = target_profiles_dir.join(copy.target_file.as_str());
        if copy.replace_existing {
            replace_files.push((dest_path, bytes));
        } else {
            new_files.push((dest_path, bytes));
        }
    }

    let profiles_yaml = serde_yaml_ng::to_string(&plan.merged).context("failed to serialize profiles.yaml")?;
    replace_files.push((
        target_dir.join(dirs::PROFILE_YAML),
        with_yaml_header("# Profiles Config for Clash Phoenix", &profiles_yaml),
    ));

    report.imported_remote = plan.imported_remote;
    report.imported_local = plan.imported_local;
    report.skipped_existing = plan.skipped_existing;
    report.skipped_missing = plan
        .skipped_missing
        .into_iter()
        .map(|entry| {
            entry
                .name
                .or(entry.file)
                .map_or_else(|| entry.uid.as_str().to_owned(), |s| s.as_str().to_owned())
        })
        .collect();
    report.skipped_file_conflict = plan
        .skipped_file_conflict
        .into_iter()
        .map(|entry| {
            entry
                .name
                .or(entry.file)
                .map_or_else(|| entry.uid.as_str().to_owned(), |s| s.as_str().to_owned())
        })
        .collect();
    Ok(())
}

fn prepare_settings_stage(
    source_dir: &Path,
    target_dir: &Path,
    current_verge: &IVerge,
    current_clash: &Mapping,
    is_core_installed: impl Fn(&str) -> bool,
    new_files: &mut Vec<(PathBuf, Vec<u8>)>,
    replace_files: &mut Vec<(PathBuf, Vec<u8>)>,
) -> Result<(Option<IVerge>, bool)> {
    let mut imported_any = false;
    let mut prepared_verge = None;

    let source_verge_path = source_dir.join(dirs::VERGE_CONFIG);
    if source_verge_path.exists() {
        let raw = fs::read_to_string(&source_verge_path)
            .with_context(|| format!("failed to read {}", source_verge_path.display()))?;
        prepared_verge = Some(prepare_imported_verge(&raw, current_verge, is_core_installed)?);
        imported_any = true;
    }

    let source_clash_path = source_dir.join(dirs::CLASH_CONFIG);
    if source_clash_path.exists() {
        let raw = fs::read_to_string(&source_clash_path)
            .with_context(|| format!("failed to read {}", source_clash_path.display()))?;
        let clash_mapping = prepare_imported_clash_config(&raw, current_clash)?;
        let clash_yaml = mihomo_yaml::serialize(&clash_mapping).context("failed to serialize config.yaml")?;
        replace_files.push((
            target_dir.join(dirs::CLASH_CONFIG),
            with_yaml_header("# Generated by Clash Phoenix", &clash_yaml),
        ));
        imported_any = true;
    }

    let source_dns_path = source_dir.join(DNS_CONFIG);
    if source_dns_path.exists() {
        let raw = fs::read_to_string(&source_dns_path)
            .with_context(|| format!("failed to read {}", source_dns_path.display()))?;
        if has_dns_config(&raw)? {
            replace_files.push((target_dir.join(DNS_CONFIG), raw.into_bytes()));
            imported_any = true;
        }
    }

    let source_icons_dir = source_dir.join("icons");
    if source_icons_dir.exists() && source_icons_dir.is_dir() {
        let target_icons_dir = target_dir.join("icons");
        let entries = fs::read_dir(&source_icons_dir)
            .with_context(|| format!("failed to read {}", source_icons_dir.display()))?;
        for entry in entries {
            let entry = entry.with_context(|| format!("failed to read entry in {}", source_icons_dir.display()))?;
            let path = entry.path();
            if !entry
                .file_type()
                .with_context(|| format!("failed to inspect {}", path.display()))?
                .is_file()
            {
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if !is_valid_profile_filename(&name) {
                continue;
            }
            let dest = target_icons_dir.join(&name);
            if dest.exists() {
                continue;
            }
            let bytes = fs::read(&path).with_context(|| format!("failed to read {}", path.display()))?;
            new_files.push((dest, bytes));
            imported_any = true;
        }
    }

    // Even when source has only config.yaml/dns_config.yaml, keep network/autostart toggles off.
    if imported_any && prepared_verge.is_none() {
        let mut safe_verge = current_verge.clone();
        safe_verge.enable_system_proxy = Some(false);
        safe_verge.enable_tun_mode = Some(false);
        safe_verge.enable_auto_launch = Some(false);
        prepared_verge = Some(safe_verge);
    }

    Ok((prepared_verge, imported_any))
}

fn prepare_import_from_dirs(
    source_dir: &Path,
    target_dir: &Path,
    current_profiles: &IProfiles,
    current_verge: &IVerge,
    current_clash: &Mapping,
    options: ClashVergeImportOptions,
    is_core_installed: impl Fn(&str) -> bool,
) -> Result<PreparedImport> {
    if !source_dir.is_dir() {
        bail!("Clash Verge data folder was not found");
    }
    if source_dir == target_dir {
        bail!("Clash Verge source folder matches the Clash Phoenix data folder");
    }
    if !options.import_profiles && !options.import_settings {
        bail!("select at least one item to import");
    }

    let mut new_files = Vec::new();
    let mut replace_files = Vec::new();
    let mut report = ClashVergeImportReport::default();

    if options.import_profiles {
        prepare_profiles_stage(
            source_dir,
            target_dir,
            current_profiles,
            &mut new_files,
            &mut replace_files,
            &mut report,
        )?;
    }

    let verge = if options.import_settings {
        let (verge, imported_settings) = prepare_settings_stage(
            source_dir,
            target_dir,
            current_verge,
            current_clash,
            is_core_installed,
            &mut new_files,
            &mut replace_files,
        )?;
        report.imported_settings = imported_settings;
        verge
    } else {
        None
    };

    Ok(PreparedImport {
        new_files,
        replace_files,
        verge,
        report,
    })
}

fn write_file_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| format!("failed to create {}", parent.display()))?;
    }
    let (temporary, mut file) = loop {
        let temporary = path.with_extension(format!("tmp-{}-{}", std::process::id(), nanoid!()));
        match OpenOptions::new().write(true).create_new(true).open(&temporary) {
            Ok(file) => break (temporary, file),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => {
                return Err(error).with_context(|| format!("failed to create temporary file for {}", path.display()));
            }
        }
    };
    let temporary = DropGuard::new(temporary, |tmp| {
        let _ = fs::remove_file(tmp);
    });
    file.write_all(bytes)
        .with_context(|| format!("failed to write {}", path.display()))?;
    file.flush()
        .with_context(|| format!("failed to flush {}", path.display()))?;
    drop(file);
    fs::rename(temporary.as_path(), path).with_context(|| format!("failed to replace {}", path.display()))?;
    let _ = DropGuard::dismiss(temporary);
    Ok(())
}

fn rollback_writes(backups: &[(PathBuf, Vec<u8>)], created: &[PathBuf]) -> Vec<String> {
    let mut errors = Vec::new();
    for (path, original) in backups.iter().rev() {
        if let Err(err) = write_file_atomic(path, original) {
            errors.push(format!("restore {}: {err:#}", path.display()));
        }
    }
    for path in created.iter().rev() {
        if let Err(err) = fs::remove_file(path)
            && err.kind() != std::io::ErrorKind::NotFound
        {
            errors.push(format!("remove {}: {err:#}", path.display()));
        }
    }
    errors
}

fn commit_prepared_import(prepared: &PreparedImport, mut after_step: impl FnMut(&Path) -> Result<()>) -> Result<()> {
    let mut created = Vec::new();
    let mut backups: Vec<(PathBuf, Vec<u8>)> = Vec::new();

    let result = (|| -> Result<()> {
        for (path, bytes) in &prepared.new_files {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).with_context(|| format!("failed to create {}", parent.display()))?;
            }
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
                .with_context(|| format!("failed to create {}", path.display()))?;
            created.push(path.clone());
            file.write_all(bytes)
                .with_context(|| format!("failed to write {}", path.display()))?;
            file.flush()
                .with_context(|| format!("failed to flush {}", path.display()))?;
            drop(file);
            after_step(path)?;
        }

        for (path, bytes) in &prepared.replace_files {
            if path.exists() {
                let original =
                    fs::read(path).with_context(|| format!("failed to capture rollback copy of {}", path.display()))?;
                backups.push((path.clone(), original));
            } else {
                created.push(path.clone());
            }
            write_file_atomic(path, bytes)?;
            after_step(path)?;
        }
        Ok(())
    })();

    if let Err(err) = result {
        let rollback_errors = rollback_writes(&backups, &created);
        if rollback_errors.is_empty() {
            return Err(err);
        }
        return Err(anyhow!("{err:#}; rollback also failed: {}", rollback_errors.join("; ")));
    }
    Ok(())
}

fn build_side_effects_patch(restored: &IVerge, previous_sysproxy: bool, previous_auto_launch: bool) -> IVerge {
    let mut effects = restored.clone();
    // Do not write OS system proxy or autostart entries when Phoenix did not have them enabled.
    if !previous_sysproxy {
        effects.enable_system_proxy = None;
        effects.enable_proxy_guard = None;
        effects.use_default_bypass = None;
        effects.system_proxy_bypass = None;
        effects.proxy_guard_duration = None;
        effects.proxy_auto_config = None;
        effects.pac_file_content = None;
        effects.proxy_host = None;
    }
    if !previous_auto_launch {
        effects.enable_auto_launch = None;
    }
    effects
}

#[tracing::instrument(skip_all, level = "info")]
pub async fn import_from_clash_verge(options: ClashVergeImportOptions) -> Result<ClashVergeImportReport> {
    let source_dir = dirs::clash_verge_home_dir().ok_or_else(|| anyhow!("Clash Verge data folder was not found"))?;
    let target_dir = dirs::app_home_dir()?;

    // Lock order: PROFILE_WRITE_LOCK first, then Config::lock_config_write().
    // Both are held before the current settings are read, so that no other change is lost.
    let profile_write = PROFILE_WRITE_LOCK.lock().await;
    let config_write = Config::lock_config_write().await;

    let (had_user_profiles, previous_core, previous_sysproxy, previous_auto_launch, mut prepared) = {
        let current_profiles = (*Config::profiles().await.latest_arc()).clone();
        let current_verge = (*Config::verge().await.latest_arc()).clone();
        let current_clash = Config::clash().await.latest_arc().0.clone();
        let had_user_profiles = current_profiles.has_user_profiles();
        let previous_core = current_verge.get_valid_clash_core();
        let previous_sysproxy = current_verge.enable_system_proxy.unwrap_or_default();
        let previous_auto_launch = current_verge.enable_auto_launch.unwrap_or_default();
        let target_for_prepare = target_dir.clone();

        let prepared = AsyncHandler::spawn_blocking(move || {
            prepare_import_from_dirs(
                &source_dir,
                &target_for_prepare,
                &current_profiles,
                &current_verge,
                &current_clash,
                options,
                |core| dirs::clash_core_path(core).is_ok_and(|path| path.is_file()),
            )
        })
        .await
        .map_err(|join| anyhow!("Clash Verge import preparation failed: {join}"))??;

        (
            had_user_profiles,
            previous_core,
            previous_sysproxy,
            previous_auto_launch,
            prepared,
        )
    };

    // Serialize verge.yaml inside the Phoenix encryption scope so preserved WebDAV secrets
    // remain encrypted with Phoenix's key.
    if let Some(ref verge) = prepared.verge {
        let verge_yaml = with_encryption(|| async { serde_yaml_ng::to_string(verge) })
            .await
            .context("failed to serialize verge.yaml")?;
        prepared.replace_files.push((
            target_dir.join(dirs::VERGE_CONFIG),
            with_yaml_header("# Clash Phoenix Config", &verge_yaml),
        ));
    }

    if had_user_profiles {
        Box::pin(super::create_local_backup())
            .await
            .context("failed to create a local backup before importing from Clash Verge")?;
    }

    let prepared_verge = prepared.verge.take().map(Box::new);
    let report = prepared.report.clone();

    AsyncHandler::spawn_blocking(move || commit_prepared_import(&prepared, |_| Ok(())))
        .await
        .map_err(|join| anyhow!("Clash Verge import commit task failed: {join}"))??;

    let clash_core_changed = prepared_verge
        .as_deref()
        .is_some_and(|next| next.get_valid_clash_core() != previous_core);

    if let Some(restored_verge) = prepared_verge {
        let side_effects = Box::new(build_side_effects_patch(
            &restored_verge,
            previous_sysproxy,
            previous_auto_launch,
        ));
        Box::pin(super::backup::reload_and_apply_verge_config(
            config_write,
            *restored_verge,
            &side_effects,
            previous_sysproxy,
        ))
        .await?;
        drop(profile_write);

        if !crate::desktop::is_preview() {
            if clash_core_changed {
                logging_error!(Type::Core, Box::pin(CoreManager::global().restart_core()).await);
            }
            if options.import_profiles {
                logging_error!(Type::Timer, Timer::global().refresh().await);
                profiles::activate_selected_nodes();
            }
            announce(Refresh::Profiles);
            announce(Refresh::Clash);
        }
    } else {
        let restored_profiles = load_profiles().await;
        let profiles_draft = Config::profiles().await;
        profiles_draft.edit_draft(|d| {
            *d = restored_profiles;
        });
        profiles_draft.apply();
        drop(config_write);
        drop(profile_write);

        if !crate::desktop::is_preview() {
            logging_error!(Type::Timer, Timer::global().refresh().await);
            if let Err(err) = Box::pin(CoreManager::global().update_config_forced()).await {
                logging!(
                    warn,
                    Type::Core,
                    "Failed to activate imported profiles immediately: {err:#}"
                );
            }
            profiles::activate_selected_nodes();
            logging_error!(Type::Tray, Tray::global().update_menu().await);
            logging_error!(Type::Tray, Tray::global().update_tooltip().await);
        }
        announce(Refresh::Profiles);
        announce(Refresh::Clash);
    }

    if let Err(err) = write_clash_verge_import_marker().await {
        logging!(warn, Type::Config, "Failed to write Clash Verge import marker: {err:#}");
    }

    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::PrfItem;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Result<Self> {
            let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
            let path = std::env::temp_dir().join(format!("phoenix-verge-import-{label}-{stamp}-{}", nanoid!(6)));
            fs::create_dir_all(&path)?;
            Ok(Self(path))
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn snapshot_dir(dir: &Path) -> Result<Vec<(PathBuf, Vec<u8>)>> {
        let mut entries = Vec::new();
        fn walk(root: &Path, current: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) -> Result<()> {
            for entry in fs::read_dir(current)? {
                let entry = entry?;
                let path = entry.path();
                if entry.file_type()?.is_dir() {
                    walk(root, &path, out)?;
                } else {
                    out.push((path.strip_prefix(root)?.to_path_buf(), fs::read(&path)?));
                }
            }
            Ok(())
        }
        walk(dir, dir, &mut entries)?;
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(entries)
    }

    #[test]
    fn forced_off_keys_core_fallback_and_encrypted_webdav_do_not_break_import() -> Result<()> {
        let current = IVerge {
            webdav_url: Some("https://phoenix.example/dav".into()),
            webdav_username: Some("phoenix-user".into()),
            webdav_password: Some("phoenix-pass".into()),
            enable_system_proxy: Some(true),
            enable_tun_mode: Some(true),
            enable_auto_launch: Some(true),
            ..IVerge::template()
        };

        // Ciphertext encrypted with another app's key (unreadable by Phoenix), plus unknown keys.
        let verge_yaml = r#"
language: zh
theme_mode: dark
enable_system_proxy: true
enable_tun_mode: true
enable_auto_launch: true
clash_core: verge-mihomo-alpha
webdav_url: "YWJjZGVmZ2hpamtsbW5vcHFyc3R1dnd4eXoxMjM0NTY="
webdav_username: "not-valid-base64!!!"
webdav_password: "ZmFrZS1lbmNyeXB0ZWQtYmxvYg=="
webdav_accept_invalid_certs: true
unknown_verge_only_flag: true
backup_dir: /somewhere/else
"#;

        let without_alpha = prepare_imported_verge(verge_yaml, &current, |_| false)?;
        assert_eq!(without_alpha.language.as_deref(), Some("zh"));
        assert_eq!(without_alpha.theme_mode.as_deref(), Some("dark"));
        assert_eq!(without_alpha.enable_system_proxy, Some(false));
        assert_eq!(without_alpha.enable_tun_mode, Some(false));
        assert_eq!(without_alpha.enable_auto_launch, Some(false));
        assert_eq!(without_alpha.webdav_url.as_deref(), Some("https://phoenix.example/dav"));
        assert_eq!(without_alpha.webdav_username.as_deref(), Some("phoenix-user"));
        assert_eq!(without_alpha.webdav_password.as_deref(), Some("phoenix-pass"));
        assert_eq!(without_alpha.webdav_accept_invalid_certs, None);
        assert_eq!(without_alpha.backup_dir, None);
        assert_eq!(without_alpha.clash_core.as_deref(), Some(IVerge::BUNDLED_CLASH_CORE));

        let with_alpha = prepare_imported_verge(verge_yaml, &current, |core| core == "verge-mihomo-alpha")?;
        assert_eq!(with_alpha.clash_core.as_deref(), Some("verge-mihomo-alpha"));

        let invalid_core_yaml = "clash_core: totally-unknown-core\n";
        let fallback = prepare_imported_verge(invalid_core_yaml, &current, |_| true)?;
        assert_eq!(fallback.clash_core.as_deref(), Some(IVerge::BUNDLED_CLASH_CORE));
        Ok(())
    }

    #[tokio::test]
    async fn encrypted_webdav_fields_are_stripped_before_deserializing_even_under_encryption_scope() -> Result<()> {
        let current = IVerge {
            webdav_url: Some("https://phoenix.example/dav".into()),
            webdav_username: Some("phoenix-user".into()),
            webdav_password: Some("phoenix-pass".into()),
            ..IVerge::template()
        };
        let verge_yaml = r#"
language: en
webdav_url: "invalid-foreign-ciphertext-payload"
webdav_username: "another-foreign-ciphertext"
webdav_password: "yet-another-foreign-ciphertext"
"#;
        let prepared = with_encryption(|| async { prepare_imported_verge(verge_yaml, &current, |_| false) }).await?;
        assert_eq!(prepared.webdav_url.as_deref(), Some("https://phoenix.example/dav"));
        assert_eq!(prepared.webdav_username.as_deref(), Some("phoenix-user"));
        assert_eq!(prepared.webdav_password.as_deref(), Some("phoenix-pass"));
        Ok(())
    }

    #[test]
    fn detection_requires_user_profile_or_verge_yaml() -> Result<()> {
        let dir = TempDir::new("detect")?;
        assert!(inspect_clash_verge_dir(dir.path()).is_none());

        fs::write(
            dir.path().join("profiles.yaml"),
            "items:\n  - {uid: Merge, type: merge, file: Merge.yaml}\n",
        )?;
        assert!(inspect_clash_verge_dir(dir.path()).is_none());

        fs::write(dir.path().join("verge.yaml"), "language: en\n")?;
        assert_eq!(
            inspect_clash_verge_dir(dir.path()),
            Some(ClashVergeSummary {
                remote_count: 0,
                local_count: 0,
                has_verge_config: true,
            })
        );

        fs::remove_file(dir.path().join("verge.yaml"))?;
        fs::write(
            dir.path().join("profiles.yaml"),
            "items:\n  - {uid: r1, type: remote, file: r1.yaml}\n  - {uid: l1, type: local, file: l1.yaml}\n",
        )?;
        assert_eq!(
            inspect_clash_verge_dir(dir.path()),
            Some(ClashVergeSummary {
                remote_count: 1,
                local_count: 1,
                has_verge_config: false,
            })
        );
        Ok(())
    }

    #[test]
    fn clash_config_drops_protected_keys_and_forces_tun_disabled() -> Result<()> {
        let mut current = Mapping::new();
        current.insert("secret".into(), "phoenix-secret".into());
        current.insert("external-controller".into(), "127.0.0.1:9097".into());
        current.insert("external-controller-pipe".into(), r"\\.\pipe\phoenix".into());

        let raw = r"
mixed-port: 7890
allow-lan: true
secret: verge-secret
external-controller: 127.0.0.1:9999
external-controller-pipe: \\.\pipe\verge
external-controller-unix: /tmp/verge.sock
tun:
  enable: true
  stack: gvisor
unknown-key: 42
";

        let prepared = prepare_imported_clash_config(raw, &current)?;
        assert_eq!(prepared.get("mixed-port").and_then(Value::as_u64), Some(7890));
        assert_eq!(prepared.get("allow-lan").and_then(Value::as_bool), Some(true));
        assert_eq!(prepared.get("secret").and_then(Value::as_str), Some("phoenix-secret"));
        assert_eq!(
            prepared.get("external-controller").and_then(Value::as_str),
            Some("127.0.0.1:9097")
        );
        assert_eq!(
            prepared.get("external-controller-pipe").and_then(Value::as_str),
            Some(r"\\.\pipe\phoenix")
        );
        assert!(prepared.get("external-controller-unix").is_none());
        let tun = prepared
            .get("tun")
            .and_then(Value::as_mapping)
            .ok_or_else(|| anyhow!("missing tun mapping"))?;
        assert_eq!(tun.get("enable").and_then(Value::as_bool), Some(false));
        assert_eq!(tun.get("stack").and_then(Value::as_str), Some("gvisor"));
        Ok(())
    }

    #[test]
    fn source_directory_is_never_modified_and_icons_preserve_existing_files() -> Result<()> {
        let source = TempDir::new("source")?;
        let target = TempDir::new("target")?;

        fs::create_dir_all(source.path().join("profiles"))?;
        fs::create_dir_all(source.path().join("icons"))?;
        fs::create_dir_all(target.path().join("profiles"))?;
        fs::create_dir_all(target.path().join("icons"))?;

        fs::write(
            source.path().join("profiles.yaml"),
            "current: s1\nitems:\n  - {uid: s1, type: remote, file: s1.yaml, name: Sub 1}\n",
        )?;
        fs::write(source.path().join("profiles/s1.yaml"), "proxies: []\n")?;
        fs::write(
            source.path().join("verge.yaml"),
            "language: en\nenable_tun_mode: true\n",
        )?;
        fs::write(
            source.path().join("config.yaml"),
            "allow-lan: true\ntun:\n  enable: true\n",
        )?;
        fs::write(source.path().join("dns_config.yaml"), "dns:\n  enable: true\n")?;
        fs::write(source.path().join("icons/common.png"), b"verge-common")?;
        fs::write(source.path().join("icons/sysproxy.png"), b"verge-sysproxy")?;

        // Existing Phoenix icon must not be overwritten.
        fs::write(target.path().join("icons/common.png"), b"phoenix-common")?;

        let source_before = snapshot_dir(source.path())?;
        let summary = inspect_clash_verge_dir(source.path()).ok_or_else(|| anyhow!("expected source"))?;
        assert_eq!(summary.remote_count, 1);
        assert_eq!(summary.local_count, 0);
        assert!(summary.has_verge_config);

        let mut prepared = prepare_import_from_dirs(
            source.path(),
            target.path(),
            &IProfiles::default(),
            &IVerge::template(),
            &Mapping::new(),
            ClashVergeImportOptions {
                import_profiles: true,
                import_settings: true,
            },
            |_| false,
        )?;
        if let Some(ref verge) = prepared.verge {
            let yaml = serde_yaml_ng::to_string(verge)?;
            prepared.replace_files.push((
                target.path().join(dirs::VERGE_CONFIG),
                with_yaml_header("# Clash Phoenix Config", &yaml),
            ));
        }
        commit_prepared_import(&prepared, |_| Ok(()))?;

        // Source untouched byte-for-byte.
        assert_eq!(snapshot_dir(source.path())?, source_before);
        // Existing icon preserved, missing icon copied.
        assert_eq!(fs::read(target.path().join("icons/common.png"))?, b"phoenix-common");
        assert_eq!(fs::read(target.path().join("icons/sysproxy.png"))?, b"verge-sysproxy");
        assert_eq!(
            fs::read_to_string(target.path().join("profiles/s1.yaml"))?,
            "proxies: []\n"
        );
        assert_eq!(
            fs::read_to_string(target.path().join("dns_config.yaml"))?,
            "dns:\n  enable: true\n"
        );
        Ok(())
    }

    #[test]
    fn rollback_restores_target_state_when_a_later_write_fails() -> Result<()> {
        let source = TempDir::new("rb-source")?;
        let target = TempDir::new("rb-target")?;

        fs::create_dir_all(source.path().join("profiles"))?;
        fs::create_dir_all(target.path().join("profiles"))?;

        fs::write(
            source.path().join("profiles.yaml"),
            "current: s1\nitems:\n  - {uid: s1, type: local, file: s1.yaml, name: Local 1}\n",
        )?;
        fs::write(source.path().join("profiles/s1.yaml"), "proxies: []\n")?;
        fs::write(source.path().join("verge.yaml"), "language: ja\n")?;
        fs::write(source.path().join("config.yaml"), "allow-lan: true\n")?;

        fs::write(
            target.path().join("profiles.yaml"),
            "current: p0\nitems:\n  - {uid: p0, type: local, file: p0.yaml, name: Original}\n",
        )?;
        fs::write(target.path().join("profiles/p0.yaml"), "original: true\n")?;
        fs::write(target.path().join("verge.yaml"), "language: en\n")?;
        fs::write(target.path().join("config.yaml"), "allow-lan: false\n")?;

        let target_before = snapshot_dir(target.path())?;
        let current_profiles = IProfiles {
            current: Some("p0".into()),
            items: Some(vec![PrfItem {
                uid: Some("p0".into()),
                itype: Some("local".into()),
                file: Some("p0.yaml".into()),
                name: Some("Original".into()),
                ..PrfItem::default()
            }]),
        };

        let mut prepared = prepare_import_from_dirs(
            source.path(),
            target.path(),
            &current_profiles,
            &IVerge::template(),
            &Mapping::new(),
            ClashVergeImportOptions {
                import_profiles: true,
                import_settings: true,
            },
            |_| false,
        )?;
        if let Some(ref verge) = prepared.verge {
            let yaml = serde_yaml_ng::to_string(verge)?;
            prepared.replace_files.push((
                target.path().join(dirs::VERGE_CONFIG),
                with_yaml_header("# Clash Phoenix Config", &yaml),
            ));
        }

        // Inject failure after 3 writes (new profile file + profiles.yaml + config.yaml written).
        let mut steps = 0usize;
        let err = commit_prepared_import(&prepared, |_| {
            steps += 1;
            if steps == 3 {
                bail!("simulated disk full");
            }
            Ok(())
        })
        .unwrap_err();
        assert!(err.to_string().contains("simulated disk full"));

        // Every file in target is restored byte-for-byte and newly created files are gone.
        assert_eq!(snapshot_dir(target.path())?, target_before);
        Ok(())
    }

    #[test]
    fn unreadable_or_corrupt_source_yaml_fails_before_touching_target() -> Result<()> {
        let source = TempDir::new("bad-source")?;
        let target = TempDir::new("bad-target")?;
        fs::write(source.path().join("verge.yaml"), "not: [valid: yaml")?;
        fs::write(target.path().join("verge.yaml"), "language: en\n")?;
        let before = snapshot_dir(target.path())?;

        let result = prepare_import_from_dirs(
            source.path(),
            target.path(),
            &IProfiles::default(),
            &IVerge::template(),
            &Mapping::new(),
            ClashVergeImportOptions {
                import_profiles: false,
                import_settings: true,
            },
            |_| false,
        );
        assert!(result.is_err());
        assert_eq!(snapshot_dir(target.path())?, before);
        Ok(())
    }

    #[test]
    fn empty_dns_settings_and_short_intervals_do_not_come_along() -> Result<()> {
        assert!(!has_dns_config("# nothing here\n")?);
        assert!(!has_dns_config("{}")?);
        assert!(has_dns_config("dns: {enable: true}")?);

        let (source, target) = (TempDir::new("short-src")?, TempDir::new("short-dst")?);
        fs::create_dir_all(source.path().join("profiles"))?;
        fs::write(
            source.path().join("profiles.yaml"),
            "items: [{uid: a, type: remote, file: a.yaml, url: 'https://example.invalid', option: {update_interval: 5}}]",
        )?;
        fs::write(source.path().join("profiles/a.yaml"), "proxies: []")?;
        let prepared = prepare_import_from_dirs(
            source.path(),
            target.path(),
            &IProfiles::default(),
            &IVerge::default(),
            &Mapping::new(),
            ClashVergeImportOptions {
                import_profiles: true,
                import_settings: false,
            },
            |_| false,
        )?;
        let (_, yaml) = prepared
            .replace_files
            .last()
            .context("profiles.yaml was not prepared")?;
        let profiles: IProfiles = serde_yaml_ng::from_slice(yaml)?;
        let interval = profiles
            .get_item("a")?
            .option
            .as_ref()
            .and_then(|option| option.update_interval);
        assert_eq!(interval, Some(crate::constants::profile::MIN_UPDATE_INTERVAL));
        Ok(())
    }
}
