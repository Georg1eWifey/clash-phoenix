use crate::core::notify::{Refresh, announce};
use crate::{
    config::{
        Config, IClashTemp, IVerge, MixedPort, runtime::IRuntime, snapshot::capture_config_files,
        transaction::ConfigTransaction,
    },
    core::{
        CoreManager,
        handle::Handle,
        listener::{
            ListenerProbe, ListenerProbeOutcome, ProxyPortSettings, SaveProxyPortsOutcome,
            probe_listener as probe_listener_sync, probe_proxy_port_change,
        },
        manager::RunningMode,
        proxy_control::rollback_failure,
    },
    process::AsyncHandler,
};
use anyhow::{Context as _, Result, bail};
use phoenix_logging::{Type, logging};
use phoenix_task::draft::Draft;
use std::mem::DropGuard;
use std::sync::Arc;
use tokio::sync::MutexGuard;

pub(crate) struct MixedListener {
    pub address: std::net::SocketAddr,
    pub credentials: Option<(String, String)>,
    pub mode: phoenix_mihomo::models::ClashMode,
}

pub(crate) async fn mixed_listener() -> Result<MixedListener> {
    let core = Handle::mihomo().get_base_config().await?;
    anyhow::ensure!(core.mixed_port != 0, "No mixed proxy listener");
    let bind = core.bind_address.trim();
    let bind = bind.strip_circumfix('[', ']').unwrap_or(bind);
    let host = if !core.allow_lan || matches!(bind, "*" | "" | "0.0.0.0") || bind.eq_ignore_ascii_case("localhost") {
        std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)
    } else if bind == "::" {
        std::net::IpAddr::V6(std::net::Ipv6Addr::LOCALHOST)
    } else {
        bind.parse().context("Invalid proxy bind address")?
    };
    let credentials = if let Some(auth) = core.authentication.as_ref().filter(|auth| !auth.is_empty()) {
        let runtime = Config::runtime().await.data_arc();
        runtime
            .config
            .as_ref()
            .and_then(|v| v.get("authentication"))
            .and_then(serde_yaml_ng::Value::as_sequence)
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str()?.split_once(':'))
            .find(|(username, _)| auth.iter().any(|name| name == username))
            .map(|(user, password)| (user.to_owned(), password.to_owned()))
    } else {
        None
    };
    Ok(MixedListener {
        address: (host, core.mixed_port).into(),
        credentials,
        mode: core.mode,
    })
}

pub async fn probe_listener(request: ListenerProbe) -> Result<ListenerProbeOutcome> {
    AsyncHandler::spawn_blocking(move || probe_listener_sync(&request))
        .await
        .context("listener probe task failed")
}

pub async fn save_proxy_ports(settings: &ProxyPortSettings) -> Result<SaveProxyPortsOutcome> {
    settings.validate()?;
    let config_write = Config::lock_config_write().await;
    replace_proxy_ports(&config_write, settings).await
}

async fn replace_proxy_ports(
    config_write: &MutexGuard<'_, ()>,
    settings: &ProxyPortSettings,
) -> Result<SaveProxyPortsOutcome> {
    let manager = CoreManager::global();
    let _config_update = manager.claim_config_update(config_write)?;

    let clash = Config::clash().await;
    let verge = Config::verge().await;
    let runtime = Config::runtime().await;
    let current = running_mapping(&runtime.data_arc()).context("current Runtime Configuration is unavailable")?;
    // Roll back all three drafts if the candidate is rejected or fails.
    let mut transaction = ConfigTransaction::begin(&runtime, vec![&clash, &verge])?;

    stage_proxy_ports(settings, &clash, &verge);
    // Hide PAC while the staged ports are not yet serving traffic.
    manager.core_starting();
    // Recompute PAC state after every exit path.
    let _core_start = DropGuard::new((), |()| {
        manager.core_start_settled();
    });
    // A user-picked port ends the startup fallback, but only once the save lands: until then the
    // Core still serves the borrowed port, so every failing exit must put it back or the system
    // proxy and PAC point at a dead port. Declared after the PAC guard so it restores first.
    let borrowed_port = DropGuard::new(MixedPort::session_fallback(), MixedPort::restore_session_fallback);
    MixedPort::clear_session_fallback();
    transaction
        .render(None)
        .await
        .context("failed to generate candidate proxy port configuration")?;
    let candidate = running_mapping(&runtime.latest_arc()).context("candidate Runtime Configuration is unavailable")?;

    let was_running = !matches!(*manager.get_running_mode(), RunningMode::NotRunning);
    let assessment = probe_proxy_ports(Arc::clone(&current), Arc::clone(&candidate), was_running).await?;
    if let Some(outcome) = rejected_save_outcome(assessment)? {
        return Ok(outcome);
    }

    let checked = match transaction
        .check()
        .await
        .context("failed to validate candidate proxy port configuration")?
    {
        Ok(checked) => checked,
        Err(rejected) => bail!("candidate proxy port configuration is invalid: {rejected}"),
    };
    // Once files change, failures must restore both files and drafts.
    transaction.restore_on_failure(capture_config_files().await?);
    if let Err(error) = transaction.write(&checked).await {
        let error = transaction.fail(error, async || Ok(())).await;
        return Err(error.context("failed to persist candidate Runtime Configuration"));
    }

    // Not `activate`: a core that cannot serve these ports in full gives way to the previous one.
    if was_running && let Err(activation_error) = manager.restart_core_during_config_update().await {
        const CONTEXT: &str = "failed to activate the proxy port configuration";
        let rolled_back = transaction
            .roll_back(|| restore_previous_core(*borrowed_port, was_running))
            .await;
        if let Err(rollback_error) = rolled_back {
            return Err(rollback_failure(activation_error, rollback_error).context(CONTEXT));
        }

        let post_failure_assessment = probe_proxy_ports(current, candidate, was_running).await?;
        if let Some(outcome) = rejected_save_outcome(post_failure_assessment)? {
            logging!(
                warn,
                Type::Config,
                "Proxy port became unavailable while Mihomo was restarting: {activation_error:#}"
            );
            return Ok(outcome);
        }
        return Err(activation_error.context(CONTEXT));
    }

    if let Err(error) = persist_proxy_port_sources(&clash, &verge).await {
        return Err(transaction
            .fail(error, || restore_previous_core(*borrowed_port, was_running))
            .await);
    }

    transaction.commit();
    // The save landed, so the port the app had borrowed is now irrelevant.
    let _ = DropGuard::dismiss(borrowed_port);
    announce(Refresh::Clash);
    announce(Refresh::Verge);
    logging!(info, Type::Config, "Proxy port configuration applied and persisted");
    Ok(SaveProxyPortsOutcome::Saved)
}

fn running_mapping(runtime: &IRuntime) -> Option<Arc<serde_yaml_ng::Mapping>> {
    runtime.config.clone().map(Arc::new)
}

async fn probe_proxy_ports(
    current: Arc<serde_yaml_ng::Mapping>,
    candidate: Arc<serde_yaml_ng::Mapping>,
    current_core_is_running: bool,
) -> Result<ListenerProbeOutcome> {
    AsyncHandler::spawn_blocking(move || probe_proxy_port_change(&current, &candidate, current_core_is_running))
        .await
        .context("proxy port probe task failed")
}

fn rejected_save_outcome(assessment: ListenerProbeOutcome) -> Result<Option<SaveProxyPortsOutcome>> {
    match assessment {
        ListenerProbeOutcome::Available => Ok(None),
        ListenerProbeOutcome::Conflict { port, transport } => {
            Ok(Some(SaveProxyPortsOutcome::Conflict { port, transport }))
        }
        ListenerProbeOutcome::Invalid { message } => bail!("{message}"),
        ListenerProbeOutcome::Indeterminate { message } => bail!("{message}"),
    }
}

fn stage_proxy_ports(settings: &ProxyPortSettings, clash: &Draft<IClashTemp>, verge: &Draft<IVerge>) {
    clash.edit_draft(|draft| {
        draft.0.insert("mixed-port".into(), settings.mixed_port.into());
        draft.0.insert("socks-port".into(), settings.socks.port.into());
        draft.0.insert("port".into(), settings.http.port.into());
        #[cfg(not(target_os = "windows"))]
        draft.0.insert("redir-port".into(), settings.redir.port.into());
        #[cfg(target_os = "linux")]
        draft.0.insert("tproxy-port".into(), settings.tproxy.port.into());
    });
    verge.edit_draft(|draft| {
        draft.verge_mixed_port = Some(settings.mixed_port);
        draft.verge_socks_port = Some(settings.socks.port);
        draft.verge_socks_enabled = Some(settings.socks.enabled);
        draft.verge_port = Some(settings.http.port);
        draft.verge_http_enabled = Some(settings.http.enabled);
        #[cfg(not(target_os = "windows"))]
        {
            draft.verge_redir_port = Some(settings.redir.port);
            draft.verge_redir_enabled = Some(settings.redir.enabled);
        }
        #[cfg(target_os = "linux")]
        {
            draft.verge_tproxy_port = Some(settings.tproxy.port);
            draft.verge_tproxy_enabled = Some(settings.tproxy.enabled);
        }
    });
}

async fn persist_proxy_port_sources(clash: &Draft<IClashTemp>, verge: &Draft<IVerge>) -> Result<()> {
    clash
        .latest_arc()
        .save_config()
        .await
        .context("failed to persist Application Merge Configuration")?;
    verge
        .latest_arc()
        .save_file()
        .await
        .context("failed to persist selected proxy ports")
}

async fn restore_previous_core(borrowed_port: Option<u16>, was_running: bool) -> Result<()> {
    // Ahead of the core: its start re-applies the system proxy from `MixedPort::desired()`, which
    // must already name the borrowed port.
    MixedPort::restore_session_fallback(borrowed_port);
    if !was_running {
        return Ok(());
    }
    let manager = CoreManager::global();
    if matches!(*manager.get_running_mode(), RunningMode::NotRunning) {
        manager.start_core_during_config_update().await
    } else {
        manager.restart_core_during_config_update().await
    }
    .context("failed to restore the previous core")
}
