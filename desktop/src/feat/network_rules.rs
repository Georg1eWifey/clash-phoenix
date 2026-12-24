//! One owner for network changes. A missing connection or a failed lookup never means "other".
mod decision;
#[cfg(any(target_os = "linux", test))]
mod linux;
#[cfg(windows)]
mod windows;

use crate::{
    cmd,
    config::{Config, IProfiles, NetworkRule, profiles::PROFILE_WRITE_LOCK},
    core::{
        CoreManager,
        handle::Handle,
        manager::{ConfigUpdateBusy, RunningMode},
        notify::desktop::{NotificationEvent, notify_event},
        validate::ValidationOutcome,
    },
    process::AsyncHandler,
};
use anyhow::{Result, anyhow};
use decision::{Last, Profile};
use phoenix_logging::{Type, logging};
use phoenix_task::retry::{RetryError, RetryPolicy, retry};
use std::{num::NonZeroUsize, time::Duration};
use tokio::{
    sync::{Mutex, Notify},
    task::JoinHandle,
    time::sleep,
};

static OWNER: Mutex<Option<JoinHandle<()>>> = Mutex::const_new(None);
static SETTINGS_CHANGED: Notify = Notify::const_new();
static INTERFACE_CHANGED: Notify = Notify::const_new();
const POLL: Duration = Duration::from_secs(if cfg!(windows) { 60 } else { 15 });
const STOP_WAIT: Duration = Duration::from_secs(3);
const RETRIES: RetryPolicy = RetryPolicy::fixed(NonZeroUsize::MIN.saturating_add(3), Duration::from_millis(500));

pub(crate) fn profiles(config: &IProfiles) -> impl Iterator<Item = (&str, &str)> {
    config
        .items
        .iter()
        .flatten()
        .filter(|item| matches!(item.itype.as_deref(), Some("local" | "remote")))
        .filter_map(|item| {
            let uid = item.uid.as_deref()?;
            Some((uid, item.name.as_deref().filter(|name| !name.is_empty()).unwrap_or(uid)))
        })
}

#[cfg(not(any(windows, target_os = "linux")))]
pub(crate) fn connected() -> impl Future<Output = Result<Vec<String>>> {
    std::future::ready(Err(anyhow!("Network detection unavailable")))
}

#[cfg(any(windows, target_os = "linux"))]
pub(crate) async fn connected() -> Result<Vec<String>> {
    #[cfg(windows)]
    let mut names = AsyncHandler::spawn_blocking(windows::connected).await??;
    #[cfg(target_os = "linux")]
    let mut names = linux::connected().await?;
    names.retain(|name| !name.trim().is_empty());
    names.sort_unstable();
    names.dedup();
    Ok(names)
}

pub(crate) fn settings_changed() {
    SETTINGS_CHANGED.notify_one();
}

pub(crate) async fn start() {
    let mut owner = OWNER.lock().await;
    if cfg!(any(windows, target_os = "linux")) && owner.is_none() && !Handle::global().is_exiting() {
        *owner = Some(AsyncHandler::spawn(run));
    }
}

pub(crate) async fn stop() {
    let task = OWNER.lock().await.take();
    if let Some(task) = task {
        settings_changed();
        // A rule may be in the middle of reloading the core. Quitting must not wait for all of that.
        if tokio::time::timeout(STOP_WAIT, task).await.is_err() {
            logging!(warn, Type::System, "Network rules were still being applied on exit");
        }
    }
}

fn ready() -> bool {
    let manager = CoreManager::global();
    !matches!(*manager.get_running_mode(), RunningMode::NotRunning)
        && manager.current_core_readiness_generation().is_some()
}

async fn run() {
    let mut last = Last::default();
    #[cfg(windows)]
    let mut monitor = None;
    while !Handle::global().is_exiting() {
        let config = Config::verge().await.data_arc();
        if config.network_rules.as_deref().unwrap_or_default().is_empty() && config.network_paused.is_none() {
            #[cfg(windows)]
            drop(monitor.take());
            last = Last::default();
            SETTINGS_CHANGED.notified().await;
            continue;
        }
        if !ready() {
            SETTINGS_CHANGED.notified().await;
            continue;
        }
        #[cfg(windows)]
        if monitor.is_none() {
            match windows::Monitor::start() {
                Ok(registration) => monitor = Some(registration),
                Err(error) => logging!(
                    warn,
                    Type::System,
                    "Network notifications unavailable, polling: {error}"
                ),
            }
        }
        let restoring = config.network_rules.as_deref().unwrap_or_default().is_empty();
        drop(config);
        if let Err(error) = evaluate(&mut last).await {
            logging!(warn, Type::System, "Network rule evaluation failed: {error:#}");
        }
        if restoring && Config::verge().await.data_arc().network_paused.is_none() {
            continue;
        }
        tokio::select! {
            () = SETTINGS_CHANGED.notified() => {},
            () = sleep(POLL) => {},
            () = INTERFACE_CHANGED.notified() => {
                loop {
                    tokio::select! {
                        () = SETTINGS_CHANGED.notified() => break,
                        () = sleep(Duration::from_secs(3)) => break,
                        () = INTERFACE_CHANGED.notified() => {},
                    }
                }
            }
        }
    }
}

fn classify(error: anyhow::Error) -> RetryError<anyhow::Error> {
    if error.is::<ConfigUpdateBusy>() {
        RetryError::Retry(error)
    } else {
        RetryError::Stop(error)
    }
}

async fn evaluate(last: &mut Last) -> Result<()> {
    let names = connected().await?;
    if names.is_empty() {
        return Ok(());
    }
    let config = Config::verge().await.data_arc();
    let rules = config.network_rules.as_deref().unwrap_or_default();
    if last.names == names && last.rules == rules {
        return Ok(());
    }
    let result = retry(RETRIES, |_| apply(last, &names, rules)).await;
    // A busy writer did not evaluate this transition. Leave it pending for the safety poll.
    if result.as_ref().is_err_and(|error| error.is::<ConfigUpdateBusy>()) {
        return result;
    }
    *last = Last {
        names,
        rules: rules.to_vec(),
    };
    result
}

async fn apply(last: &Last, names: &[String], rules: &[NetworkRule]) -> Result<(), RetryError<anyhow::Error>> {
    let write = Config::try_lock_config_write().map_err(|_| RetryError::Retry(anyhow!(ConfigUpdateBusy)))?;
    let config = Config::verge().await.data_arc();
    if Handle::global().is_exiting() || config.network_rules.as_deref().unwrap_or_default() != rules {
        return Ok(());
    }
    if !ready() || CoreManager::global().is_updating_config() {
        return Err(RetryError::Retry(anyhow!(ConfigUpdateBusy)));
    }
    let current = Config::profiles().await.data_arc();
    let Some(plan) = decision::decide(last, names, &config, &current) else {
        return Ok(());
    };
    let network = plan.network;
    if let Some(patch) = plan.switches {
        super::patch_verge_locked(write, &patch, false)
            .await
            .map_err(classify)?;
        let event = if patch.network_paused.is_some_and(|p| p.system_proxy || p.tun) {
            NotificationEvent::NetworkPaused(network)
        } else {
            NotificationEvent::NetworkResumed(network)
        };
        notify_event(event).await;
    } else {
        drop(write);
    }
    match plan.profile {
        Profile::Keep => {}
        Profile::Missing => logging!(warn, Type::Config, "Network rule references a deleted profile"),
        Profile::Switch(uid) => {
            switch_profile(network, uid, rules).await?;
        }
    }
    Ok(())
}

async fn switch_profile(network: &str, uid: &str, rules: &[NetworkRule]) -> Result<(), RetryError<anyhow::Error>> {
    // The target may have been deleted while restoring the switches. Recheck under the tray's write lock.
    let write = PROFILE_WRITE_LOCK
        .try_lock()
        .map_err(|_| RetryError::Retry(anyhow!(ConfigUpdateBusy)))?;
    let current = Config::profiles().await.data_arc();
    if Handle::global().is_exiting()
        || current.current.as_deref() == Some(uid)
        || Config::verge().await.data_arc().network_rules.as_deref() != Some(rules)
    {
        return Ok(());
    }
    let Some((_, profile)) = profiles(&current).find(|(id, _)| *id == uid) else {
        logging!(warn, Type::Config, "Network rule references a deleted profile");
        return Ok(());
    };
    let outcome = cmd::patch_profiles_config_locked(&write, Some(&uid.into()))
        .await
        .map_err(|e| RetryError::Stop(e.into()))?;
    drop(write);
    match outcome {
        ValidationOutcome::Busy => Err(RetryError::Retry(anyhow!(ConfigUpdateBusy))),
        ValidationOutcome::Valid => {
            notify_event(NotificationEvent::NetworkProfile { network, profile }).await;
            Ok(())
        }
        other => Err(RetryError::Stop(anyhow!("{other}"))),
    }
}

pub(crate) async fn resume() -> Result<()> {
    retry(RETRIES, |_| async {
        let write = Config::lock_config_write().await;
        let Some(patch) = decision::restore(&Config::verge().await.data_arc()) else {
            return Ok(());
        };
        super::patch_verge_locked(write, &patch, false).await.map_err(classify)
    })
    .await
}
