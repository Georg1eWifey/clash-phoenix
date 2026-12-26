//! Reads and writes the file behind a profile or one of its extensions.

use super::{
    FeatResult,
    error::WithCode as _,
    profile::node_import_error,
    validation_notice::{ValidationNoticeTarget, handle_validation_notice},
};
use crate::{
    config::{
        Config,
        profile_import::{NodeTarget, prepare_add},
        profiles::{PROFILE_WRITE_LOCK, attach_proxy_companion},
        read_profile_item_file,
        rules::{RuleEdit, RuleTarget, edit_companion},
    },
    core::{
        CoreManager,
        auto_backup::{self, AutoBackupTrigger},
        notify::{Refresh, announce},
        validate::{CoreConfigValidator, ValidationOutcome},
    },
    utils::{dirs, help},
};
use anyhow::{Context as _, Result, bail, ensure};
use phoenix_logging::{Type, logging};
use std::path::{Path, PathBuf};
use tokio::fs;
use tristr::alias::String;

async fn find_profile_file(uid: &str) -> Result<Option<String>> {
    Ok(Config::profiles().await.latest_arc().get_item(uid)?.file.clone())
}

/// Opens the file in the user's own editor.
pub async fn view_profile(uid: &str) -> FeatResult {
    let open = async {
        let file = find_profile_file(uid).await?.context("the file field is null")?;
        let path = dirs::app_profiles_dir()?.join(file.as_str());
        ensure!(path.exists(), "file not found \"{}\"", path.display());
        help::open_file(path)
    };
    open.await.with_code("PROFILE_OPEN_FAILED")
}

pub async fn read_profile_file(uid: &str) -> FeatResult<std::string::String> {
    let read = async {
        let file = find_profile_file(uid).await?;
        if let Some(file) = &file {
            let path = dirs::app_profiles_dir()?.join(file.as_str());
            let exists = fs::try_exists(&path)
                .await
                .with_context(|| format!("failed to check profile file \"{}\"", path.display()))?;
            if !exists {
                return Ok(std::string::String::new());
            }
        }
        anyhow::Ok(read_profile_item_file(file.as_deref()).await?.into())
    };
    read.await.with_code("PROFILE_READ_FAILED")
}

pub async fn add_profile_nodes(uid: std::string::String, links: std::string::String) -> Result<ValidationOutcome> {
    let _write = PROFILE_WRITE_LOCK.lock().await;
    let root = dirs::app_profiles_dir()?;
    let mut snapshot = (**Config::profiles().await.data_arc()).clone();
    // Nothing a switched-off extension says can affect the added nodes.
    let verge = Config::verge().await.latest_arc();
    if let Some(items) = &mut snapshot.items {
        items.retain(|item| item.uid.as_deref().is_none_or(|uid| verge.applies_extension(uid)));
    }
    let target = uid.clone();
    let edit = tokio::task::spawn_blocking(move || prepare_add(&root, &snapshot, &target, &links))
        .await?
        .map_err(node_import_error)?;
    if let Some(yaml) = edit.check {
        let outcome = CoreConfigValidator::global()
            .validate_config_outcome_with(&yaml)
            .await?;
        if !outcome.is_valid() {
            return Ok(outcome);
        }
    }
    match edit.target {
        NodeTarget::File { uid, original } => save_locked(&uid, &edit.content, Some(&original)).await,
        NodeTarget::NewCompanion => {
            attach_proxy_companion(&uid, edit.content)
                .await
                .map_err(node_import_error)?;
            Ok(ValidationOutcome::Valid)
        }
    }
}

pub async fn save_profile_file(uid: &str, content: &str) -> Result<ValidationOutcome> {
    let _write = PROFILE_WRITE_LOCK.lock().await;
    save_locked(uid, content, None).await
}

/// Saves what an editor made of `original`, unless the file says something else by now.
pub(crate) async fn save_edited_profile_file(
    uid: &str,
    content: &str,
    original: &str,
    changed: std::string::String,
) -> Result<ValidationOutcome> {
    let _write = PROFILE_WRITE_LOCK.lock().await;
    ensure!(read_profile_file(uid).await? == original, changed);
    save_locked(uid, content, None).await
}

pub(crate) async fn edit_rule(
    target: RuleTarget,
    rule: std::string::String,
    edit: RuleEdit,
    changed: std::string::String,
) -> Result<ValidationOutcome> {
    update_rules(target, changed, |raw| edit_companion(raw, &rule, edit)).await
}

pub(crate) async fn update_rules(
    target: RuleTarget,
    changed: std::string::String,
    update: impl FnOnce(&str) -> Result<std::string::String>,
) -> Result<ValidationOutcome> {
    let _write = PROFILE_WRITE_LOCK.lock().await;
    let profiles = Config::profiles().await.data_arc();
    ensure!(RuleTarget::current(&profiles).as_ref() == Some(&target), changed);
    let item = profiles.get_item(&target.rules_uid)?;
    let original = read_profile_item_file(item.file.as_deref()).await?;
    let content = update(&original)?;
    save_locked(&target.rules_uid, &content, Some(&original)).await
}

/// A profile file about to be replaced, with what it takes to put it back.
struct SavedFile {
    path: PathBuf,
    original: Option<String>,
    is_merge: bool,
    is_script: bool,
    affects_runtime: bool,
}

async fn save_locked(uid: &str, content: &str, expected: Option<&str>) -> Result<ValidationOutcome> {
    let (file, saved) = {
        let profiles = Config::profiles().await.latest_arc();
        let item = profiles.get_item(uid)?;
        let file = item.file.clone().context("file field is null")?;
        let saved = SavedFile {
            path: dirs::app_profiles_dir()?.join(file.as_str()),
            original: None,
            is_merge: item.itype.as_deref() == Some("merge"),
            is_script: item.itype.as_deref() == Some("script") || file.ends_with(".js"),
            affects_runtime: Config::verge().await.latest_arc().applies_extension(uid) && profiles.affects_runtime(uid),
        };
        (file, saved)
    };
    let existed = fs::try_exists(&saved.path)
        .await
        .with_context(|| format!("failed to check profile file \"{}\"", saved.path.display()))?;
    let original = if existed {
        Some(read_profile_item_file(Some(file.as_str())).await?)
    } else {
        None
    };
    if expected.is_some_and(|expected| original.as_deref() != Some(expected)) {
        bail!("The profile changed during import. Try again.");
    }
    let saved = SavedFile { original, ..saved };
    help::save_yaml_str(&saved.path, content, None).await?;

    let outcome = check_saved_file(&saved).await?;
    if outcome.is_valid() {
        match uid {
            "Merge" => auto_backup::trigger_backup(AutoBackupTrigger::GlobalMerge),
            "Script" => auto_backup::trigger_backup(AutoBackupTrigger::GlobalScript),
            _ => {}
        }
    }
    Ok(outcome)
}

async fn restore_original(path: &Path, original: Option<&String>) -> Result<()> {
    match original {
        Some(original) => help::save_yaml_str(path, original, None).await,
        None => Ok(fs::remove_file(path).await?),
    }
}

/// Validates the new file and applies it, or puts the previous one back.
async fn check_saved_file(saved: &SavedFile) -> Result<ValidationOutcome> {
    let (target, file_type) = if saved.is_script {
        (ValidationNoticeTarget::Script, "脚本文件")
    } else if saved.is_merge {
        (ValidationNoticeTarget::Merge, "合并配置文件")
    } else {
        (ValidationNoticeTarget::Runtime, "YAML配置文件")
    };

    let path = saved.path.to_string_lossy();
    let checked = CoreConfigValidator::validate_config_file_outcome(&path, Some(saved.is_merge)).await;
    let (result, target, file_type) = match checked {
        Ok(ValidationOutcome::Valid) if saved.affects_runtime => {
            logging!(
                info,
                Type::Config,
                "[cmd配置save] 保存项影响当前运行时配置，开始统一应用"
            );
            let applied = CoreManager::global().update_config_forced().await;
            if matches!(applied, Ok(ValidationOutcome::Valid)) {
                announce(Refresh::Clash);
            }
            (applied, ValidationNoticeTarget::Runtime, "运行时配置")
        }
        checked => (checked, target, file_type),
    };
    match &result {
        Ok(ValidationOutcome::Valid) => return result,
        Ok(outcome) => logging!(warn, Type::Config, "[cmd配置save] {file_type} 未通过: {outcome}"),
        Err(error) => logging!(error, Type::Config, "[cmd配置save] {file_type} 发生错误: {error:#}"),
    }
    restore_original(&saved.path, saved.original.as_ref()).await?;
    if let Ok(outcome) = &result {
        handle_validation_notice(outcome, target, file_type);
    }
    result
}
