//! Makes a profile the current one, or returns to the previous one when the core rejects it.

use super::{
    FeatResult,
    error::WithCode as _,
    validation_notice::{ValidationNoticeTarget, handle_validation_notice},
};
use crate::{
    config::{
        Config, IProfiles,
        profiles::{PROFILE_WRITE_LOCK, activate_selected_nodes, save_committed_profiles},
    },
    core::{
        CoreManager,
        handle::Handle,
        notify::{NoticeStatus, Refresh, announce},
        validate::ValidationOutcome,
    },
    process::AsyncHandler,
    utils::window_manager::WindowManager,
};
use anyhow::Result;
use phoenix_logging::{Type, logging};
use phoenix_task::draft::Draft;
use std::{
    mem::DropGuard,
    sync::atomic::{AtomicBool, Ordering},
};
use tokio::sync::MutexGuard;
use tristr::alias::String;

static CURRENT_SWITCHING_PROFILE: AtomicBool = AtomicBool::new(false);

/// Applies the current profile again.
pub async fn enhance_profiles() -> FeatResult<ValidationOutcome> {
    let outcome = CoreManager::global()
        .update_config_forced()
        .await
        .inspect_err(|error| logging!(error, Type::Cmd, "enhance profiles failed: {error:#}"))
        .with_code("PROFILE_ENHANCE_FAILED")?;
    if outcome.is_valid() {
        announce(Refresh::Clash);
    } else {
        logging!(
            warn,
            Type::Cmd,
            "Reactivate profiles command failed validation: {outcome}"
        );
        handle_validation_notice(&outcome, ValidationNoticeTarget::Runtime, "运行时配置");
    }
    Ok(outcome)
}

/// For the tray and hotkeys, which have nowhere to show a failure.
pub async fn toggle_proxy_profile(uid: String) {
    if let Err(error) = switch_profile(&uid).await {
        logging!(error, Type::Config, "toggle proxy profile {uid} failed: {error}");
    }
}

#[tracing::instrument(skip_all, level = "info", fields(target = %target))]
pub async fn switch_profile(target: &String) -> FeatResult<ValidationOutcome> {
    if CURRENT_SWITCHING_PROFILE
        .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
        .is_err()
    {
        logging!(info, Type::Cmd, "当前正在切换配置，放弃请求");
        return Ok(ValidationOutcome::Busy);
    }
    let _switching_profile = DropGuard::new((), |()| {
        CURRENT_SWITCHING_PROFILE.store(false, Ordering::Release);
    });
    let profile_write = PROFILE_WRITE_LOCK.lock().await;
    switch_profile_locked(&profile_write, target)
        .await
        .with_code("PROFILE_SWITCH_FAILED")
}

pub(super) async fn switch_profile_locked(
    _profile_write: &MutexGuard<'_, ()>,
    target: &String,
) -> Result<ValidationOutcome> {
    let profiles = Config::profiles().await;
    let previous = profiles.data_arc().current.clone();
    profiles.edit_draft(|draft| draft.patch_current(Some(target)));

    match CoreManager::global().update_config_forced().await {
        Ok(outcome) if outcome.is_valid() => {
            commit_current_profile(&profiles, target.clone()).await?;
            // Runtime refresh and tray rebuilding happen after saved node selections are restored.
            activate_selected_nodes();
            if let Err(error) = save_committed_profiles().await {
                logging!(warn, Type::Cmd, "异步保存配置文件失败: {error:#}");
            }
            if WindowManager::has_main_window() {
                Handle::notify_profile_changed(target);
            }
            Ok(outcome)
        }
        Ok(outcome) => {
            logging!(warn, Type::Cmd, "配置验证失败: {outcome}");
            restore_previous_profile(&profiles, previous.as_ref());
            if !matches!(outcome, ValidationOutcome::Busy) {
                handle_validation_notice(&outcome, ValidationNoticeTarget::Runtime, "运行时配置");
            }
            Ok(outcome)
        }
        Err(error) => {
            logging!(warn, Type::Cmd, "更新过程发生错误: {error}");
            restore_previous_profile(&profiles, previous.as_ref());
            let message = error.to_string();
            Handle::notice(NoticeStatus::ConfigValidateBootError, message.as_str());
            Ok(ValidationOutcome::invalid_from_message(message))
        }
    }
}

fn restore_previous_profile(profiles: &Draft<IProfiles>, previous: Option<&String>) {
    profiles.discard();
    let Some(previous) = previous else {
        return;
    };
    logging!(info, Type::Cmd, "尝试恢复到之前的配置: {previous}");
    profiles.edit_draft(|draft| draft.patch_current(Some(previous)));
    profiles.apply();
    AsyncHandler::spawn(|| async {
        if let Err(error) = save_committed_profiles().await {
            logging!(warn, Type::Cmd, "异步保存恢复配置文件失败: {error:#}");
        }
    });
}

async fn commit_current_profile(profiles: &Draft<IProfiles>, current: String) -> Result<()> {
    profiles.discard();
    profiles
        .with_data_modify(|mut committed| async move {
            committed.patch_current(Some(&current));
            Ok((committed, ()))
        })
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::PrfItem;

    fn profile(uid: &str) -> PrfItem {
        PrfItem {
            uid: Some(uid.into()),
            ..PrfItem::default()
        }
    }

    #[tokio::test]
    async fn committing_profile_switch_preserves_profiles_added_after_draft_creation() -> Result<()> {
        let profiles = Draft::new(IProfiles {
            current: Some("a".into()),
            items: Some(vec![profile("a"), profile("b")]),
        });
        profiles.edit_draft(|draft| draft.patch_current(Some(&"b".into())));
        profiles
            .with_data_modify(|mut committed| async move {
                committed.items.get_or_insert_with(Vec::new).push(profile("new"));
                Ok::<_, phoenix_task::draft::DraftConflict>((committed, ()))
            })
            .await?;

        commit_current_profile(&profiles, "b".into()).await?;

        let committed = profiles.data_arc();
        assert_eq!(committed.current.as_deref(), Some("b"));
        assert!(committed.get_item("new").is_ok());
        Ok(())
    }
}
