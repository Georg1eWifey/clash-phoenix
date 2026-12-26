use super::FeatResult;
use crate::{
    config::{Config, IVerge, mihomo_yaml},
    core::notification::{self, FailedOperation},
};
use anyhow::{Context as _, Result};
use serde_yaml_ng::Mapping;
use tokio::sync::MutexGuard;

pub async fn patch_clash(patch: &Mapping) -> FeatResult {
    let config_write = Config::try_lock_config_write()?;
    super::executor::apply(
        &config_write,
        super::executor::Patch::Clash(patch),
        super::effects::clash_effects(patch),
    )
    .await?;
    Ok(())
}

/// [`patch_verge`] for a setting the user changed, so that a system proxy failure names the request.
pub async fn patch_verge_config(patch: IVerge) -> FeatResult {
    let operation = patch.enable_system_proxy.map(|enable| {
        if enable {
            FailedOperation::SystemProxyEnable
        } else {
            FailedOperation::SystemProxyDisable
        }
    });
    match operation {
        Some(operation) => notification::asking_for(operation, Box::pin(patch_verge(&patch, false))).await?,
        None => patch_verge(&patch, false).await?,
    }
    Ok(())
}

pub async fn runtime_yaml() -> Result<String> {
    let runtime = Config::runtime().await.latest_arc();
    let config = runtime.config.as_ref().context("failed to parse config to yaml file")?;
    mihomo_yaml::serialize_for_export(config).context("failed to convert config to yaml")
}

/// Apply a patch, then reconcile TUN when its setting changes.
///
/// TUN patches do not always produce a Run State transition, so reconciliation is explicit.
pub async fn patch_verge(patch: &IVerge, not_save_file: bool) -> Result<()> {
    patch_verge_locked(Config::lock_config_write().await, patch, not_save_file).await
}

pub(super) async fn patch_verge_locked(write: MutexGuard<'_, ()>, patch: &IVerge, not_save_file: bool) -> Result<()> {
    apply_verge_patch_locked(&write, patch, not_save_file).await?;
    drop(write);
    if patch.enable_tun_mode.is_some() {
        super::reconcile_tun_availability().await;
    }
    Ok(())
}

/// Apply a patch with the shared configuration write lock already held.
/// Callers must pass the guard returned by [`Config::lock_config_write`].
pub(super) async fn apply_verge_patch_locked(
    _config_write: &MutexGuard<'_, ()>,
    patch: &IVerge,
    not_save_file: bool,
) -> Result<()> {
    super::executor::apply(
        _config_write,
        super::executor::Patch::Verge {
            patch,
            persist: !not_save_file,
        },
        super::effects::verge_effects(patch),
    )
    .await
}

/// Forgets that the system proxy was on when the app quit, if the user wants every launch without it.
/// Runs before the core starts, so nothing has to be undone.
pub(crate) async fn apply_launch_proxy_choice() -> Result<()> {
    let _config_write = Config::lock_config_write().await;
    let verge = Config::verge().await;
    if !turns_proxy_off_at_launch(&verge.data_arc()) {
        return Ok(());
    }
    verge.edit_draft(|draft| draft.enable_system_proxy = Some(false));
    verge.apply();
    verge.data_arc().save_file().await
}

fn turns_proxy_off_at_launch(verge: &IVerge) -> bool {
    verge.start_without_system_proxy == Some(true) && verge.enable_system_proxy == Some(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_chosen_launch_turns_an_enabled_proxy_off() {
        let turns_off = |choice, proxy| {
            turns_proxy_off_at_launch(&IVerge {
                start_without_system_proxy: choice,
                enable_system_proxy: proxy,
                ..IVerge::default()
            })
        };
        assert!(turns_off(Some(true), Some(true)));
        assert!(!turns_off(Some(true), Some(false)));
        assert!(!turns_off(None, Some(true)));
        assert!(!turns_off(Some(false), Some(true)));
    }
}
