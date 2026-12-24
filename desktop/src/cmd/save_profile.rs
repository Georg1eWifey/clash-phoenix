use super::CmdResult;
use crate::{
    cmd::StringifyErr as _,
    cmd::validate::{ValidationNoticeTarget, handle_validation_notice},
    config::{
        Config,
        profile_import::{NodeTarget, prepare_add},
        profiles::{PROFILE_WRITE_LOCK, attach_proxy_companion},
        read_profile_item_file,
        rules::{RuleEdit, RuleTarget, edit_companion},
    },
    core::auto_backup::{self, AutoBackupTrigger},
    core::{
        CoreManager, handle,
        validate::{CoreConfigValidator, ValidationOutcome},
    },
    utils::{dirs, help},
};
use phoenix_logging::{Type, logging};
use tokio::fs;
use tristr::alias::String;

pub async fn add_profile_nodes(uid: std::string::String, links: std::string::String) -> CmdResult<ValidationOutcome> {
    let _write = PROFILE_WRITE_LOCK.lock().await;
    let root = dirs::app_profiles_dir().stringify_err()?;
    let mut snapshot = (**Config::profiles().await.data_arc()).clone();
    // Nothing a switched-off extension says can affect the added nodes.
    let verge = Config::verge().await.latest_arc();
    if let Some(items) = &mut snapshot.items {
        items.retain(|item| item.uid.as_deref().is_none_or(|uid| verge.applies_extension(uid)));
    }
    let target = uid.clone();
    let edit = tokio::task::spawn_blocking(move || prepare_add(&root, &snapshot, &target, &links))
        .await
        .stringify_err()?
        .map_err(super::profile::node_import_error)?;
    if let Some(yaml) = edit.check {
        let outcome = CoreConfigValidator::global()
            .validate_config_outcome_with(&yaml)
            .await
            .stringify_err()?;
        if !outcome.is_valid() {
            return Ok(outcome);
        }
    }
    match edit.target {
        NodeTarget::File { uid, original } => save_locked(uid, edit.content, Some(original)).await,
        NodeTarget::NewCompanion => {
            attach_proxy_companion(&uid, edit.content)
                .await
                .map_err(super::profile::node_import_error)?;
            Ok(ValidationOutcome::Valid)
        }
    }
}

/// 保存profiles的配置
pub async fn save_profile_file(
    index: std::string::String,
    file_data: Option<std::string::String>,
) -> CmdResult<ValidationOutcome> {
    let index: String = index.into();
    let file_data = file_data.map(String::from);
    let file_data = match file_data {
        Some(d) => d,
        None => return Ok(ValidationOutcome::Valid),
    };

    let _write = PROFILE_WRITE_LOCK.lock().await;
    save_locked(index, file_data, None).await
}

/// Saves what an editor made of `original`, unless the file says something else by now.
pub(crate) async fn save_edited_profile_file(
    index: std::string::String,
    content: std::string::String,
    original: &str,
    changed: std::string::String,
) -> CmdResult<ValidationOutcome> {
    let _write = PROFILE_WRITE_LOCK.lock().await;
    if super::read_profile_file(index.clone()).await? != original {
        return Err(changed.into());
    }
    save_locked(index.into(), content.into(), None).await
}

pub(crate) async fn edit_rule(
    target: RuleTarget,
    rule: std::string::String,
    edit: RuleEdit,
    changed: std::string::String,
) -> CmdResult<ValidationOutcome> {
    update_rules(target, changed, |raw| edit_companion(raw, &rule, edit)).await
}

pub(crate) async fn update_rules(
    target: RuleTarget,
    changed: std::string::String,
    update: impl FnOnce(&str) -> anyhow::Result<std::string::String>,
) -> CmdResult<ValidationOutcome> {
    let _write = PROFILE_WRITE_LOCK.lock().await;
    let profiles = Config::profiles().await.data_arc();
    if RuleTarget::current(&profiles).as_ref() != Some(&target) {
        return Err(changed.into());
    }
    let item = profiles.get_item(&target.rules_uid).stringify_err()?;
    let original = read_profile_item_file(item.file.as_deref()).await.stringify_err()?;
    let content = update(&original).stringify_err()?;
    save_locked(target.rules_uid.into(), content.into(), Some(original)).await
}

async fn save_locked(index: String, file_data: String, expected: Option<String>) -> CmdResult<ValidationOutcome> {
    let backup_trigger = match index.as_str() {
        "Merge" => Some(AutoBackupTrigger::GlobalMerge),
        "Script" => Some(AutoBackupTrigger::GlobalScript),
        _ => None,
    };

    // 在异步操作前获取必要元数据并释放锁
    let (rel_path, is_merge_file, is_script_file, affects_runtime) = {
        let profiles = Config::profiles().await;
        let profiles_guard = profiles.latest_arc();
        let item = profiles_guard.get_item(&index).stringify_err()?;
        let is_merge = item.itype.as_ref().is_some_and(|t| t == "merge");
        let path = item.file.clone().ok_or("file field is null")?;
        let is_script = item.itype.as_ref().is_some_and(|t| t == "script") || path.ends_with(".js");
        let affects_runtime =
            Config::verge().await.latest_arc().applies_extension(&index) && profiles_guard.affects_runtime(&index);
        (path, is_merge, is_script, affects_runtime)
    };

    let profiles_dir = dirs::app_profiles_dir().stringify_err()?;
    let file_path = profiles_dir.join(rel_path.as_str());
    let file_path_str = file_path.to_string_lossy().to_string();

    // 读取原始内容（在释放profiles_guard后进行）
    let original_existed = fs::try_exists(&file_path).await.map_err(|err| {
        String::from(format!(
            "failed to check profile file \"{}\": {err}",
            file_path.display()
        ))
    })?;
    let original_content = if original_existed {
        read_profile_item_file(Some(rel_path.as_str())).await.stringify_err()?
    } else {
        String::new()
    };

    if expected.is_some_and(|text| !original_existed || text != original_content) {
        return Err("The profile changed during import. Try again.".into());
    }
    help::save_yaml_str(&file_path, &file_data, None)
        .await
        .stringify_err()?;

    let changes_applied = handle_saved_profile_file(
        &file_path_str,
        &file_path,
        &original_content,
        original_existed,
        is_merge_file,
        is_script_file,
        affects_runtime,
    )
    .await?;

    if changes_applied.is_valid()
        && let Some(trigger) = backup_trigger
    {
        auto_backup::trigger_backup(trigger);
    }

    Ok(changes_applied)
}

async fn restore_original(
    file_path: &std::path::Path,
    original_content: &str,
    original_existed: bool,
) -> CmdResult<()> {
    if original_existed {
        help::save_yaml_str(file_path, original_content, None)
            .await
            .stringify_err()
    } else {
        fs::remove_file(file_path).await.stringify_err()
    }
}

async fn handle_saved_profile_file(
    file_path_str: &str,
    file_path: &std::path::Path,
    original_content: &str,
    original_existed: bool,
    is_merge_file: bool,
    is_script_file: bool,
    affects_runtime: bool,
) -> CmdResult<ValidationOutcome> {
    let (target, file_type) = if is_script_file {
        (ValidationNoticeTarget::Script, "脚本文件")
    } else if is_merge_file {
        (ValidationNoticeTarget::Merge, "合并配置文件")
    } else {
        (ValidationNoticeTarget::Runtime, "YAML配置文件")
    };

    match CoreConfigValidator::validate_config_file_outcome(file_path_str, Some(is_merge_file)).await {
        Ok(outcome) if outcome.is_valid() => {}
        Ok(outcome) => {
            logging!(warn, Type::Config, "[cmd配置save] 文件验证失败: {}", outcome);
            restore_original(file_path, original_content, original_existed).await?;
            handle_validation_notice(&outcome, target, file_type);
            return Ok(outcome);
        }
        Err(e) => {
            logging!(error, Type::Config, "[cmd配置save] 验证过程发生错误: {e:#}");
            restore_original(file_path, original_content, original_existed).await?;
            return Err(e.to_string().into());
        }
    }

    if !affects_runtime {
        return Ok(ValidationOutcome::Valid);
    }

    logging!(
        info,
        Type::Config,
        "[cmd配置save] 保存项影响当前运行时配置，开始统一应用"
    );
    match CoreManager::global().update_config_forced().await {
        Ok(outcome) if outcome.is_valid() => {
            handle::Handle::refresh_clash();
            Ok(ValidationOutcome::Valid)
        }
        Ok(outcome) => {
            logging!(warn, Type::Config, "[cmd配置save] 运行时配置应用失败: {}", outcome);
            restore_original(file_path, original_content, original_existed).await?;
            handle_validation_notice(&outcome, ValidationNoticeTarget::Runtime, "运行时配置");
            Ok(outcome)
        }
        Err(err) => {
            logging!(error, Type::Config, "[cmd配置save] 运行时配置应用错误: {err:#}");
            restore_original(file_path, original_content, original_existed).await?;
            Err(err.to_string().into())
        }
    }
}
