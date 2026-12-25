use super::model::{ClashModeKind, chainable_nodes};
use crate::config::{Config, IProfiles, IVerge};
use crate::core::{handle::Handle, manager::RunningMode, runstate::RUN_STATE, service::sync_reloaded_providers};
use phoenix_mihomo::proxy_view::{ProxyViewV1, RecordId};
use phoenix_task::draft::SharedDraft;
use std::{collections::HashSet, sync::Arc};

pub(super) struct ProxiesSnapshot {
    /// The view and those of its nodes that a chain may dial through.
    pub(super) proxy_view: Result<(Arc<ProxyViewV1>, HashSet<RecordId>), String>,
    pub(super) mode: Option<ClashModeKind>,
    pub(super) profiles: SharedDraft<IProfiles>,
    pub(super) verge: SharedDraft<IVerge>,
    pub(super) running_mode: RunningMode,
}

pub(super) async fn fetch_snapshot(proxies: crate::ui::proxy_source::ProxyRead) -> ProxiesSnapshot {
    let mihomo = Handle::mihomo();
    let (proxy_view_res, base_cfg_res, state) =
        tokio::join!(proxies.load(), mihomo.get_base_config(), RUN_STATE.settled(),);

    let live_mode = base_cfg_res
        .ok()
        .and_then(|cfg| ClashModeKind::parse(&cfg.mode.to_string()));
    let saved_mode = Config::clash()
        .await
        .data_arc()
        .get_mode()
        .and_then(|mode| ClashModeKind::parse(&mode));

    let runtime = Config::runtime().await.data_arc();
    let runtime_mapping = &runtime.config;
    let runtime_mode = runtime_mapping
        .as_ref()
        .and_then(|mapping| mapping.get("mode"))
        .and_then(|value| value.as_str())
        .and_then(ClashModeKind::parse);

    let runtime_names = runtime_mapping
        .as_ref()
        .and_then(|mapping| mapping.get("proxies"))
        .and_then(|value| value.as_sequence())
        .into_iter()
        .flatten()
        .filter_map(|item| item.get("name")?.as_str());
    let proxy_view = proxy_view_res
        .map(|view| {
            let chainable = chainable_nodes(&view, runtime_names);
            (view, chainable)
        })
        .map_err(|err| err.to_string());

    ProxiesSnapshot {
        proxy_view,
        mode: live_mode.or(saved_mode).or(runtime_mode),
        profiles: Config::profiles().await.data_arc(),
        verge: Config::verge().await.data_arc(),
        running_mode: state.mode,
    }
}

pub(super) struct ProviderBatchResult {
    pub(super) succeeded: Vec<String>,
    pub(super) failed: Vec<(String, String)>,
}

pub(super) async fn update_single_provider(name: String) -> anyhow::Result<()> {
    Handle::mihomo().update_proxy_provider(&name).await?;
    sync_reloaded_providers();
    Ok(())
}

pub(super) async fn update_all_providers(names: Vec<String>) -> ProviderBatchResult {
    let mihomo = Handle::mihomo();
    let mut succeeded = Vec::new();
    let mut failed = Vec::new();

    for name in names {
        match mihomo.update_proxy_provider(&name).await {
            Ok(()) => succeeded.push(name),
            Err(err) => failed.push((name, err.to_string())),
        }
    }

    if !succeeded.is_empty() {
        sync_reloaded_providers();
    }

    ProviderBatchResult { succeeded, failed }
}

pub(super) async fn healthcheck_provider(name: String) -> anyhow::Result<()> {
    Handle::mihomo().healthcheck_proxy_provider(&name).await?;
    Ok(())
}
