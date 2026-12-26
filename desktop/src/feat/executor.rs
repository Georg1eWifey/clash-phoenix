use super::effects::{AfterCommit, Effect, EffectPlan, Effects};
use crate::core::notify::{Refresh, announce};
use crate::{
    config::{Config, IVerge, snapshot::capture_runtime_file, transaction::ConfigTransaction},
    core::auto_backup,
    core::{
        CoreManager, SilentUpdater, autostart, hotkey, lightweight, logger, manager::ConfigUpdateGuard, proxy_control,
        tray,
    },
};
use anyhow::Result;
use phoenix_logging::{Type, logging_error};
use phoenix_task::draft::DraftLayer;
use serde_yaml_ng::Mapping;
use tokio::sync::MutexGuard;

pub(super) enum Patch<'a> {
    Verge { patch: &'a IVerge, persist: bool },
    Clash(&'a Mapping),
}

async fn ensure_effect(
    effect: Effect,
    patch: &IVerge,
    manager: &CoreManager,
    update: &ConfigUpdateGuard<'_>,
    transaction: &ConfigTransaction<'_>,
) -> Result<()> {
    match effect {
        Effect::RestartCore => {
            // A starting core writes and loads the staged runtime itself.
            transaction.render(None).await?;
            transaction
                .activate(manager.restart_core_during_config_update())
                .await?;
        }
        Effect::ClashConfig => manager.update_config_in_patch(update, transaction).await?,
        Effect::Autostart => autostart::update_launch().await?,
        Effect::Language => {
            if let Some(language) = &patch.language {
                phoenix_i18n::set_locale(language.as_str());
            }
        }
        Effect::SystemProxy => {
            let _lifecycle = manager.lifecycle_lock.lock().await;
            // Disabling only writes OS state and must remain available when the Core is stopped.
            if Config::verge()
                .await
                .latest_arc()
                .enable_system_proxy
                .unwrap_or_default()
            {
                manager.apply_proxy_after_start().await?;
            } else {
                proxy_control::apply().await?;
                proxy_control::refresh_guard().await?;
            }
        }
        Effect::Hotkey => {
            if let Some(hotkeys) = &patch.hotkeys {
                hotkey::Hotkey::global().update(hotkeys.to_owned()).await?;
            }
        }
        Effect::TrayMenu => tray::Tray::global().request_menu_update(),
        Effect::TrayIcon => {
            tray::Tray::global()
                .update_icon(&Config::verge().await.latest_arc())
                .await?;
            #[cfg(target_os = "macos")]
            if let Some(enabled) = patch.enable_tray_speed {
                tray::Tray::global().update_speed_task(enabled);
            }
        }
        Effect::TrayTooltip => tray::Tray::global().update_tooltip().await?,
        Effect::TrayClick => tray::Tray::global().update_click_behavior().await?,
        Effect::Lightweight => {
            if patch.enable_auto_light_weight_mode.unwrap_or(false) {
                lightweight::enable_auto_light_weight_mode().await;
            } else {
                lightweight::disable_auto_light_weight_mode();
            }
        }
        Effect::LogLevel => logger::Logger::global().update_log_level(patch.get_log_level())?,
        Effect::LogFile => {
            logger::update_log_config(
                patch.app_log_max_size.unwrap_or(128),
                patch.app_log_max_count.unwrap_or(8),
            )
            .await?;
        }
    }
    Ok(())
}

/// Only a core reload or restart changes a file before the last step, which replaces the settings
/// file in one step. Nothing else needs a copy to roll back to.
fn rewrites_runtime_file(effects: &Effects) -> bool {
    effects.contains(&Effect::RestartCore) || effects.contains(&Effect::ClashConfig)
}

pub(super) async fn apply(config_write: &MutexGuard<'_, ()>, patch: Patch<'_>, effects: EffectPlan) -> Result<()> {
    let manager = CoreManager::global();
    let update = manager.claim_config_update(config_write)?;
    let clash = Config::clash().await;
    let verge = Config::verge().await;
    let runtime = Config::runtime().await;
    let source: &dyn DraftLayer = match patch {
        Patch::Verge { .. } => &verge,
        Patch::Clash(_) => &clash,
    };
    let mut transaction = ConfigTransaction::begin(&runtime, vec![source])?;
    if rewrites_runtime_file(&effects.before_commit) {
        transaction.restore_on_failure(capture_runtime_file().await?);
    }
    let empty = IVerge::default();
    let verge_patch = match &patch {
        Patch::Verge { patch, .. } => patch,
        Patch::Clash(_) => &empty,
    };
    match &patch {
        Patch::Verge { patch, .. } => verge.edit_draft(|draft| draft.patch_config(patch)),
        Patch::Clash(patch) => clash.edit_draft(|draft| draft.patch_config(patch)),
    }
    let result: Result<()> = async {
        for effect in effects.before_commit.iter().copied() {
            let result = Box::pin(ensure_effect(effect, verge_patch, manager, &update, &transaction)).await;
            if matches!(patch, Patch::Clash(_)) && matches!(effect, Effect::TrayMenu | Effect::TrayIcon) {
                // Tray failures must not reject an applied Clash mode change.
                logging_error!(Type::Tray, result);
            } else {
                result?;
            }
        }
        match patch {
            Patch::Verge { persist: true, .. } => verge.latest_arc().save_file().await?,
            Patch::Verge { persist: false, .. } => {}
            Patch::Clash(_) => clash.latest_arc().save_config().await?,
        }
        Ok(())
    }
    .await;
    if let Err(error) = result {
        let error = transaction.fail(error, async || Ok(())).await;
        if effects.before_commit.contains(&Effect::TrayMenu) {
            // The menu may show the draft that was just discarded.
            tray::Tray::global().request_menu_update();
        }
        return Err(error);
    }
    transaction.commit();
    match patch {
        Patch::Verge { patch, .. } => {
            if patch.auto_check_update == Some(false) {
                SilentUpdater::global().discard_pending().await;
            }
            if effects.before_commit.contains(&Effect::ClashConfig) {
                announce(Refresh::Clash);
            }
            for effect in effects.after_commit {
                match effect {
                    AfterCommit::TrafficHistory => crate::core::traffic_history::publish_settings(&verge.data_arc()),
                    AfterCommit::BackupSettings => auto_backup::publish_settings(&verge.data_arc()),
                    AfterCommit::NetworkRules => super::network_rules::settings_changed(),
                }
            }
            announce(Refresh::Verge);
        }
        Patch::Clash(_) => announce(Refresh::Clash),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feat::effects::verge_effects;

    #[test]
    fn only_core_changes_keep_a_copy_of_the_runtime_file() {
        let needs_copy = |patch: IVerge| rewrites_runtime_file(&verge_effects(&patch).before_commit);

        assert!(!needs_copy(IVerge {
            theme_mode: Some("dark".into()),
            language: Some("en".into()),
            enable_system_proxy: Some(true),
            ..IVerge::default()
        }));
        assert!(needs_copy(IVerge {
            enable_tun_mode: Some(true),
            ..IVerge::default()
        }));
        assert!(needs_copy(IVerge {
            verge_mixed_port: Some(7890),
            ..IVerge::default()
        }));
    }

    #[tokio::test]
    async fn config_claim_is_exclusive_and_released_on_drop() -> Result<()> {
        let write_lock = tokio::sync::Mutex::new(());
        let write = write_lock.lock().await;
        let manager = CoreManager::default();
        let first = manager.claim_config_update(&write)?;
        assert!(manager.claim_config_update(&write).is_err());
        drop(first);
        assert!(manager.claim_config_update(&write).is_ok());
        drop(write);
        Ok(())
    }
}
