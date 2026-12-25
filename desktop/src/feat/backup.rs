use crate::{
    config::{Config, IClashTemp, IVerge, profiles::load_profiles},
    core::{
        CoreManager, auto_backup, backup,
        notify::{Refresh, announce},
        proxy_control,
        proxy_control::SystemProxyStateUnknown,
    },
    process::AsyncHandler,
    utils::{
        dirs::{PathBufExec as _, app_home_dir, configured_backup_dir, local_backup_dir, verge_path},
        help,
    },
};
use anyhow::{Context as _, Result, anyhow, ensure};
use chrono::{Local, Utc};
use phoenix_logging::{Type, logging};
use phoenix_profile::is_valid_profile_filename;
use reqwest_dav::list_cmd::ListFile;
use std::path::{Path, PathBuf};
use tokio::fs;
use tristr::alias::String;

#[derive(Debug)]
pub struct LocalBackupFile {
    pub filename: String,
    pub last_modified: String,
    pub content_length: u64,
}

/// Reloads `config.yaml`, `profiles.yaml`, and `verge.yaml` into memory, publishes backup
/// settings, and runs side effects for `side_effects` without rewriting `verge.yaml`.
pub(super) async fn reload_and_apply_verge_config(
    config_write: tokio::sync::MutexGuard<'_, ()>,
    restored: IVerge,
    side_effects: &IVerge,
    disable_system_proxy: bool,
) -> Result<()> {
    let restored_clash = IClashTemp::new().await;
    let clash_draft = Config::clash().await;
    clash_draft.replace_draft(restored_clash);
    clash_draft.apply();

    let restored_profiles = load_profiles().await;
    let profiles_draft = Config::profiles().await;
    profiles_draft.replace_draft(restored_profiles);
    profiles_draft.apply();

    let verge_draft = Config::verge().await;
    verge_draft.replace_draft(restored);
    verge_draft.apply();
    auto_backup::publish_settings(&verge_draft.data_arc());
    crate::core::traffic_history::publish_settings(&verge_draft.data_arc());
    super::network_rules::settings_changed();

    if crate::desktop::is_preview() {
        if let Some(language) = &verge_draft.data_arc().language {
            phoenix_i18n::set_locale(language.as_str());
        }
        drop(config_write);
        announce(Refresh::Verge);
        announce(Refresh::Clash);
        announce(Refresh::Profiles);
        return Ok(());
    }

    // Turn it off here; a failing core side effect below would otherwise skip this step.
    if disable_system_proxy {
        let result = async {
            let _lifecycle = CoreManager::global().lifecycle_lock.lock().await;
            proxy_control::apply().await?;
            proxy_control::refresh_guard().await
        }
        .await;
        if let Err(err) = result {
            logging!(error, Type::Backup, "Failed to turn the system proxy off: {err:#}");
            if SystemProxyStateUnknown::is_in(&err) {
                return Err(err);
            }
        }
    }

    // `patch_verge` re-acquires the configuration write lock.
    drop(config_write);

    // Run configuration side effects without rewriting the already-restored file.
    if let Err(err) = super::patch_verge(side_effects, true).await {
        logging!(error, Type::Backup, "Failed to apply restored verge config: {err:#}");
        // Propagate unknown proxy state; ordinary side-effect failures stay logged.
        if SystemProxyStateUnknown::is_in(&err) {
            return Err(err);
        }
    }
    Ok(())
}

/// Keeps the settings that describe this device rather than the backed up one.
fn keep_device_settings(restored: &mut IVerge, current: &IVerge) {
    restored.webdav_url.clone_from(&current.webdav_url);
    restored.webdav_username.clone_from(&current.webdav_username);
    restored.webdav_password.clone_from(&current.webdav_password);
    restored.webdav_accept_invalid_certs = current.webdav_accept_invalid_certs;
    restored.backup_dir.clone_from(&current.backup_dir);
}

/// Reloads restored configs into memory while preserving this device's settings.
async fn finalize_restored_verge_config(current: &IVerge) -> Result<()> {
    let config_write = Config::lock_config_write().await;

    // A broken restored `verge.yaml` is a restore failure, not a reason to load defaults.
    let mut restored = help::read_yaml::<IVerge>(&verge_path()?).await?;
    keep_device_settings(&mut restored, current);
    restored.save_file().await?;

    let disable_system_proxy = !restored.enable_system_proxy.unwrap_or_default();
    let side_effects = restored.clone();
    reload_and_apply_verge_config(config_write, restored, &side_effects, disable_system_proxy).await
}

#[tracing::instrument(skip_all, level = "info")]
pub async fn create_backup_and_upload_webdav() -> Result<()> {
    let (file_name, temp_file_path) = backup::create_backup().await.map_err(|err| {
        logging!(error, Type::Backup, "Failed to create backup: {err:#}");
        err
    })?;

    if let Err(err) = backup::WebDavClient::global()
        .upload(temp_file_path.clone(), file_name)
        .await
    {
        logging!(error, Type::Backup, "Failed to upload to WebDAV: {err:#}");
        backup::WebDavClient::global().reset();
        return Err(err);
    }

    if let Err(err) = temp_file_path.remove_if_exists().await {
        logging!(warn, Type::Backup, "Failed to remove temp file: {err:#}");
    }

    Ok(())
}

pub async fn list_wevdav_backup() -> Result<Vec<ListFile>> {
    backup::WebDavClient::global().list().await.map_err(|err| {
        logging!(error, Type::Backup, "Failed to list WebDAV backup files: {err:#}");
        err
    })
}

/// A listed name must not reach outside the folder it is listed in.
fn ensure_plain_name(filename: &str) -> Result<()> {
    ensure!(
        is_valid_profile_filename(filename),
        "Invalid backup file name: {filename}"
    );
    Ok(())
}

pub async fn delete_webdav_backup(filename: String) -> Result<()> {
    ensure_plain_name(&filename)?;
    let name = filename.clone();
    backup::WebDavClient::global().delete(filename).await.map_err(|err| {
        logging!(
            error,
            Type::Backup,
            "Failed to delete WebDAV backup file {name}: {err:#}"
        );
        err
    })
}

/// Backup creation strips this device's settings, so the live ones are kept.
async fn restore_backup_archive(path: PathBuf) -> Result<()> {
    let current = Config::verge().await.latest_arc();

    let home_dir = app_home_dir()?;
    AsyncHandler::spawn_blocking(move || -> Result<()> {
        let file = std::fs::File::open(&path)?;
        let mut zip = zip::ZipArchive::new(file)?;
        zip.extract(&home_dir)?;
        Ok(())
    })
    .await
    .map_err(|join| anyhow!("backup extraction task failed: {join}"))??;

    let _profile_write = crate::config::profiles::PROFILE_WRITE_LOCK.lock().await;
    finalize_restored_verge_config(&current).await
}

#[tracing::instrument(skip_all, level = "info", fields(filename = %filename))]
pub async fn restore_webdav_backup(filename: String) -> Result<()> {
    ensure_plain_name(&filename)?;
    // The server chooses the name, so the download does not use it: it could be that of a config file.
    let backup_storage_path = std::env::temp_dir().join(format!("phoenix-restore-{}.zip", nanoid::nanoid!()));
    let name = filename.clone();
    backup::WebDavClient::global()
        .download(filename, backup_storage_path.clone())
        .await
        .map_err(|err| {
            logging!(
                error,
                Type::Backup,
                "Failed to download WebDAV backup file {name}: {err:#}"
            );
            err
        })?;

    let res = restore_backup_archive(backup_storage_path.clone()).await;
    let _ = backup_storage_path.remove_if_exists().await;
    res
}

pub async fn create_local_backup() -> Result<()> {
    create_local_backup_with_namer(|name| name.to_string().into())
        .await
        .map(|_| ())
}

pub async fn create_local_backup_with_namer<F>(namer: F) -> Result<String>
where
    F: FnOnce(&str) -> String,
{
    let backup_dir = local_backup_dir().await?;
    let (file_name, temp_file_path) = backup::create_backup().await.map_err(|err| {
        logging!(error, Type::Backup, "Failed to create local backup: {err:#}");
        err
    })?;

    let final_name = namer(file_name.as_str());
    let target_path = backup_dir.join(final_name.as_str());

    if let Err(err) = move_file(temp_file_path.clone(), target_path.clone()).await {
        logging!(
            error,
            Type::Backup,
            "Failed to move local backup file to {}: {err:#}",
            target_path.display()
        );
        if let Err(clean_err) = temp_file_path.remove_if_exists().await {
            logging!(
                warn,
                Type::Backup,
                "Failed to remove temp backup file after move error: {clean_err:#}"
            );
        }
        return Err(err);
    }

    Ok(final_name)
}

#[tracing::instrument(skip_all, level = "info", fields(source = %source))]
pub async fn import_local_backup(source: String) -> Result<String> {
    let source_path = PathBuf::from(source.as_str());
    if !source_path.exists() {
        return Err(anyhow!("Backup file not found: {source}"));
    }
    if !source_path.is_file() {
        return Err(anyhow!("Backup path is not a file: {source}"));
    }

    let ext = source_path
        .extension()
        .and_then(|ext| ext.to_str())
        .map_or_default(|ext| ext.to_ascii_lowercase());
    if ext != "zip" {
        return Err(anyhow!("Only .zip backup files are supported"));
    }

    let file_name = source_path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| anyhow!("Invalid backup file name"))?;

    let (_, picked) = configured_backup_dir().await?;
    // Another file gets a name that is listed, from when it was written.
    let backup_dir = local_backup_dir().await?;
    let file_name = if is_listed(file_name, picked) {
        file_name.into()
    } else {
        let written = fs::metadata(&source_path).await?.modified()?;
        free_backup_name(&backup_dir, &source_path, written.into()).await?
    };

    let target_path = backup_dir.join(file_name.as_str());

    if target_path == source_path {
        return Ok(file_name);
    }

    if target_path.exists() {
        return Err(anyhow!("Backup file already exists: {file_name}"));
    }

    if let Err(err) = fs::copy(&source_path, &target_path).await {
        let _ = target_path.remove_if_exists().await;
        return Err(anyhow!("Failed to import backup file: {err:#}"));
    }

    Ok(file_name)
}

/// The name for a backup written at `time`, or a moment later if a different one has that name.
async fn free_backup_name(dir: &Path, source: &Path, mut time: chrono::DateTime<Local>) -> Result<String> {
    loop {
        let name = backup::backup_file_name(time);
        let taken = dir.join(name.as_str());
        if !taken.exists() || fs::read(&taken).await? == fs::read(source).await? {
            return Ok(name);
        }
        time += chrono::Duration::seconds(1);
    }
}

async fn move_file(from: PathBuf, to: PathBuf) -> Result<()> {
    match fs::rename(&from, &to).await {
        Ok(_) => Ok(()),
        Err(rename_err) => {
            // Rename can fail across filesystems; fall back to copy then remove.
            logging!(
                warn,
                Type::Backup,
                "Failed to rename backup file directly, fallback to copy/remove: {rename_err}"
            );
            if let Err(err) = fs::copy(&from, &to).await {
                // A full drive can leave half a backup that would be listed as a good one.
                let _ = to.remove_if_exists().await;
                return Err(anyhow!("Failed to copy backup file: {err:#}"));
            }
            fs::remove_file(&from)
                .await
                .map_err(|err| anyhow!("Failed to remove temp backup file: {err:#}"))?;
            Ok(())
        }
    }
}

pub async fn list_local_backup() -> Result<Vec<LocalBackupFile>> {
    let (_, picked) = configured_backup_dir().await?;
    list_backups_in(&local_backup_dir().await?, picked).await
}

/// Whether a file in the backup folder is shown as a backup. The default folder belongs to this app,
/// so renamed backups count there. A folder the user picked may hold archives of their own.
fn is_listed(name: &str, picked: bool) -> bool {
    let archive = || {
        is_valid_profile_filename(name)
            && Path::new(name)
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("zip"))
    };
    backup::is_backup_file_name(name) || (!picked && archive())
}

async fn list_backups_in(backup_dir: &Path, picked: bool) -> Result<Vec<LocalBackupFile>> {
    let mut backups = Vec::new();
    let mut dir = fs::read_dir(backup_dir).await?;
    while let Some(entry) = dir.next_entry().await? {
        let path = entry.path();
        let file_name = match path.file_name().and_then(|name| name.to_str()) {
            Some(name) if is_listed(name, picked) => name,
            _ => continue,
        };
        let metadata = entry.metadata().await?;
        if !metadata.is_file() {
            continue;
        }

        let last_modified = metadata
            .modified()
            .map_or_default(|time| chrono::DateTime::<Utc>::from(time).to_rfc3339());
        backups.push(LocalBackupFile {
            filename: file_name.into(),
            last_modified: last_modified.into(),
            content_length: metadata.len(),
        });
    }

    backups.sort_by(|a, b| b.filename.cmp(&a.filename));
    Ok(backups)
}

/// Where the named backup is. Any other name is refused, so nothing else can be reached.
fn backup_path_in(backup_dir: &Path, picked: bool, filename: &str) -> Result<PathBuf> {
    ensure!(is_listed(filename, picked), "Not a backup file: {filename}");
    Ok(backup_dir.join(filename))
}

async fn backup_path(filename: &str) -> Result<PathBuf> {
    let (_, picked) = configured_backup_dir().await?;
    backup_path_in(&local_backup_dir().await?, picked, filename)
}

pub async fn delete_local_backup(filename: String) -> Result<()> {
    let target_path = backup_path(&filename).await?;
    if !target_path.exists() {
        logging!(debug, Type::Backup, "Local backup file not found: {}", filename);
        return Ok(());
    }
    target_path.remove_if_exists().await?;
    Ok(())
}

#[tracing::instrument(skip_all, level = "info", fields(filename = %filename))]
pub async fn restore_local_backup(filename: String) -> Result<()> {
    let target_path = backup_path(&filename).await?;
    if !target_path.exists() {
        return Err(anyhow!("Backup file not found: {}", filename));
    }

    restore_backup_archive(target_path).await
}

#[tracing::instrument(skip_all, level = "info", fields(filename = %filename, destination = %destination))]
pub async fn export_local_backup(filename: String, destination: String) -> Result<()> {
    let source_path = backup_path(&filename).await?;
    if !source_path.exists() {
        return Err(anyhow!("Backup file not found: {}", filename));
    }

    let dest_path = PathBuf::from(destination.as_str());
    // Copying a file onto itself would empty it.
    if dest_path == source_path {
        return Ok(());
    }
    if let Some(parent) = dest_path.parent() {
        fs::create_dir_all(parent).await?;
    }

    fs::copy(&source_path, &dest_path)
        .await
        .map(|_| ())
        .map_err(|err| anyhow!("Failed to export backup file: {err:#}"))?;
    Ok(())
}

pub async fn open_local_backup_folder() -> Result<()> {
    Ok(open::that(local_backup_dir().await?)?)
}

fn ensure_usable_backup_dir(dir: &Path) -> Result<()> {
    ensure!(dir.is_absolute(), "The backup folder must be a full path");
    ensure!(dir.is_dir(), "The backup folder is not available: {}", dir.display());
    let probe = dir.join(format!(".clash-phoenix-write-test-{}", nanoid::nanoid!()));
    std::fs::File::options()
        .write(true)
        .create_new(true)
        .open(&probe)
        .with_context(|| format!("The backup folder is not writable: {}", dir.display()))?;
    std::fs::remove_file(&probe)
        .with_context(|| format!("The backup folder does not allow deleting files: {}", dir.display()))
}

/// Saves where local backups go; `None` returns to the default folder. Existing backups stay put.
pub async fn set_local_backup_dir(dir: Option<String>) -> Result<()> {
    if let Some(dir) = &dir {
        let path = PathBuf::from(dir.as_str());
        AsyncHandler::spawn_blocking(move || ensure_usable_backup_dir(&path)).await??;
    }
    let patch = IVerge {
        backup_dir: Some(dir.unwrap_or_default()),
        ..IVerge::default()
    };
    super::patch_verge(&patch, false).await
}

pub async fn save_webdav_config(
    url: std::string::String,
    username: std::string::String,
    password: std::string::String,
    accept_invalid_certs: bool,
) -> Result<()> {
    let patch = IVerge {
        webdav_url: Some(url.into()),
        webdav_username: Some(username.into()),
        webdav_password: Some(password.into()),
        webdav_accept_invalid_certs: Some(accept_invalid_certs),
        ..IVerge::default()
    };
    super::patch_verge(&patch, false).await?;
    backup::WebDavClient::global().reset();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAME: &str = "windows-backup-2026-12-24_16-30-12.zip";

    #[tokio::test]
    async fn a_picked_folder_only_shows_generated_names() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("phoenix-backup-list-{}", nanoid::nanoid!()));
        fs::create_dir_all(&dir).await?;
        for name in [NAME, "before update.ZIP", "notes.txt"] {
            fs::write(dir.join(name), b"x").await?;
        }
        for (picked, expected) in [(true, vec![NAME]), (false, vec!["before update.ZIP", NAME])] {
            let files = list_backups_in(&dir, picked).await?;
            let mut names: Vec<_> = files.iter().map(|file| file.filename.as_str()).collect();
            names.sort_unstable();
            assert_eq!(names, expected);

            assert_eq!(backup_path_in(&dir, picked, NAME)?, dir.join(NAME));
            assert_eq!(backup_path_in(&dir, picked, "before update.ZIP").is_err(), picked);
            assert!(backup_path_in(&dir, picked, "notes.txt").is_err());
            assert!(backup_path_in(&dir, picked, &format!("../{NAME}")).is_err());
        }
        for name in ["..", "../verge.yaml", r"a\b.zip", "/etc/passwd", ""] {
            assert!(ensure_plain_name(name).is_err(), "{name}");
        }

        assert!(ensure_usable_backup_dir(&dir).is_ok());
        assert!(ensure_usable_backup_dir(&dir.join("missing")).is_err());
        assert!(ensure_usable_backup_dir(Path::new(".")).is_err());
        assert_eq!(std::fs::read_dir(&dir)?.count(), 3);
        fs::remove_dir_all(&dir).await?;
        Ok(())
    }

    #[tokio::test]
    async fn different_backups_of_the_same_second_get_different_names() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("phoenix-backup-name-{}", nanoid::nanoid!()));
        fs::create_dir_all(&dir).await?;
        let (first, second) = (dir.join("first.zip"), dir.join("second.zip"));
        fs::write(&first, b"1").await?;
        fs::write(&second, b"2").await?;
        let time = Local::now();
        let name = free_backup_name(&dir, &first, time).await?;
        fs::copy(&first, dir.join(name.as_str())).await?;

        assert_ne!(free_backup_name(&dir, &second, time).await?, name);
        // The same backup again is refused by its name.
        assert_eq!(free_backup_name(&dir, &first, time).await?, name);
        fs::remove_dir_all(&dir).await?;
        Ok(())
    }

    #[test]
    fn a_restore_keeps_this_devices_backup_folder() {
        let current = IVerge {
            backup_dir: Some("here".into()),
            webdav_url: Some("https://here.example".into()),
            ..IVerge::default()
        };
        let mut restored = IVerge {
            backup_dir: Some("there".into()),
            ..IVerge::default()
        };
        keep_device_settings(&mut restored, &current);
        assert_eq!(restored.backup_dir, current.backup_dir);
        assert_eq!(restored.webdav_url, current.webdav_url);

        keep_device_settings(&mut restored, &IVerge::default());
        assert_eq!(restored.backup_dir, None);
    }
}
