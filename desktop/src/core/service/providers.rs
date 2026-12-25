//! Copies the provider caches the Service's core downloaded back into the app directory.

use super::{
    active_service_capabilities, active_service_session,
    runtime_files::{Fetch, create_sync_temp, fetch_runtime_file, read_chunk, remove_temp},
};
use crate::{
    config::{Config, runtime::IRuntime},
    constants,
    core::{CoreManager, handle::Handle, manager::RunningMode, owner_identity::current_owner_credentials},
    process::AsyncHandler,
    utils::dirs,
};
use anyhow::{Result, anyhow, bail};
use clash_verge_service_ipc::{OwnerCredentials, OwnerSessionProof, RuntimeFileOutcome, RuntimeFileRequest};
use phoenix_config_render::runtime_bundle::{
    RemoteProviderRef,
    readback::{FileIdentity, ProviderLoadTimes},
    remote_providers_of,
};
use phoenix_logging::{Type, logging};
use phoenix_task::{
    draft::Draft,
    scheduled_task::{self, Mailbox, Next, ScheduledTask},
};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
    time::Duration,
};
use tokio::time::Instant;

static PROVIDER_SYNC_REQUESTS: LazyLock<Arc<Mailbox<Option<Instant>>>> = LazyLock::new(|| {
    AsyncHandler::start_driver(scheduled_task::new(ProviderSchedule::default(), |_| {
        sync_runtime_providers_by_service()
    }))
});
const RUNTIME_PROVIDER_SYNC_ATTEMPTS: u32 = 4;
const CONTENT_COMPARE_CHUNK: usize = 64 * 1024;

pub(crate) fn request_runtime_provider_sync(delay: Duration) {
    let due = Instant::now() + delay;
    PROVIDER_SYNC_REQUESTS.update(|pending| {
        if pending.is_some_and(|current| current <= due) {
            return false;
        }
        *pending = Some(due);
        true
    });
}

/// For callers that made the core load its providers again: only the Service keeps their caches elsewhere.
pub(crate) fn sync_reloaded_providers() {
    if matches!(*CoreManager::global().get_running_mode(), RunningMode::Service) {
        request_runtime_provider_sync(constants::timing::RUNTIME_PROVIDER_SETTLE);
    }
}

#[derive(Default)]
struct ProviderSchedule {
    requested: Option<Instant>,
    retry: Option<(Instant, u32)>,
}

impl ScheduledTask for ProviderSchedule {
    type Input = Option<Instant>;
    type Work = u32;
    type Output = Result<ProviderSync>;

    fn on_input(&mut self, requested: Self::Input, _: Instant) {
        if let Some(requested) = requested {
            self.requested = Some(self.requested.map_or(requested, |current| current.min(requested)));
        }
    }

    fn next(&mut self, now: Instant) -> Next<u32> {
        let Some(due) = self.requested.into_iter().chain(self.retry.map(|(due, _)| due)).min() else {
            return Next::Idle;
        };
        if due > now {
            return Next::At(due);
        }

        let retry_attempt = self
            .retry
            .take_if(|(due, _)| *due <= now)
            .map_or(1, |(_, attempt)| attempt);
        let fresh_request = self.requested.take_if(|due| *due <= now).is_some();
        Next::Run(if fresh_request { 1 } else { retry_attempt })
    }

    fn finished(&mut self, attempt: u32, result: std::thread::Result<Self::Output>, now: Instant) {
        match result {
            Ok(Ok(ProviderSync { pending: 0, .. })) => self.retry = None,
            Ok(Ok(ProviderSync { pending, .. })) if attempt < RUNTIME_PROVIDER_SYNC_ATTEMPTS => {
                logging!(
                    info,
                    Type::Service,
                    "{pending} provider caches are not ready yet; retrying"
                );
                self.retry = Some((now + constants::timing::RUNTIME_PROVIDER_SYNC_RETRY_DELAY, attempt + 1));
            }
            Ok(Ok(ProviderSync { pending, .. })) => {
                logging!(warn, Type::Service, "{pending} provider caches were not synced");
            }
            Ok(Err(error)) => {
                logging!(
                    warn,
                    Type::Service,
                    "failed to sync provider caches from the service: {error:#}"
                );
            }
            Err(_) => logging!(error, Type::Service, "provider cache sync panicked"),
        }
    }
}

#[derive(Debug, Default)]
struct ProviderSync {
    synced: usize,
    pending: usize,
}

struct FetchedCache {
    declared: RemoteProviderRef,
    temp: PathBuf,
    identity: FileIdentity,
}

#[tracing::instrument(level = "info", fields(synced = tracing::field::Empty, pending = tracing::field::Empty))]
async fn sync_runtime_providers_by_service() -> Result<ProviderSync> {
    if !active_service_capabilities().runtime_file_read {
        return Ok(ProviderSync::default());
    }
    let credentials = current_owner_credentials()?;
    let session = active_service_session()?;
    let app_dir = dirs::app_home_dir()?;
    let runtime = Config::runtime().await;
    let mut outcome = ProviderSync::default();

    let loaded_before = provider_load_times().await;
    let mut fetched = Vec::new();
    for declared in applied_remote_providers(&runtime, &app_dir)? {
        let (temp, file) = match create_sync_temp(&app_dir.join(declared.destination.as_str())).await {
            Ok(created) => created,
            Err(error) => {
                logging!(warn, Type::Service, "{error:#}");
                outcome.pending += 1;
                continue;
            }
        };
        match fetch_runtime_file(&credentials, &session, &declared.destination, file).await {
            Ok(Fetch::Complete(identity)) => fetched.push(FetchedCache {
                declared,
                temp,
                identity,
            }),
            Ok(Fetch::NotReady) => {
                outcome.pending += 1;
                remove_temp(&temp).await;
            }
            Ok(Fetch::SessionLost) => {
                remove_temp(&temp).await;
                discard_fetched(fetched).await;
                bail!("the service session ended while provider caches were being read");
            }
            Err(error) => {
                logging!(
                    warn,
                    Type::Service,
                    "failed to read provider cache {} into {}: {error:#}",
                    declared.destination,
                    temp.display()
                );
                outcome.pending += 1;
                remove_temp(&temp).await;
            }
        }
    }

    let (loaded_before, loaded_after) = match (loaded_before, provider_load_times().await) {
        (Ok(before), Ok(after)) => (before, after),
        (Err(error), _) | (_, Err(error)) => {
            logging!(warn, Type::Service, "provider caches were not synced: {error:#}");
            outcome.pending += fetched.len();
            discard_fetched(fetched).await;
            return Ok(outcome);
        }
    };
    let mut ready = Vec::new();
    for cache in fetched {
        let complete = cache.identity.provider_loaded(
            &cache.declared,
            &loaded_before,
            &loaded_after,
            constants::timing::RUNTIME_PROVIDER_SETTLE,
        ) && match recheck_identity(&credentials, &session, &cache).await {
            Ok(Fetch::Complete(_)) => true,
            Ok(Fetch::NotReady) | Err(_) => false,
            Ok(Fetch::SessionLost) => {
                remove_temp(&cache.temp).await;
                discard_fetched(ready).await;
                bail!("the service session ended while provider caches were being verified");
            }
        };
        if complete {
            ready.push(cache);
        } else {
            outcome.pending += 1;
            remove_temp(&cache.temp).await;
        }
    }

    outcome.synced = publish_fetched(&app_dir, &runtime, &session, ready).await?;
    tracing::Span::current().record("synced", outcome.synced);
    tracing::Span::current().record("pending", outcome.pending);
    Ok(outcome)
}

// The on-disk YAML may describe a rejected apply; use the committed runtime.
fn applied_remote_providers(runtime: &Draft<IRuntime>, app_dir: &Path) -> Result<Vec<RemoteProviderRef>> {
    let applied = runtime.data_arc();
    match applied.config.as_ref() {
        Some(config) => remote_providers_of(config, app_dir).map_err(Into::into),
        None => Ok(Vec::new()),
    }
}

// Hold the lifecycle lock through publication to exclude mode and config switches.
async fn publish_fetched(
    app_dir: &Path,
    runtime: &Draft<IRuntime>,
    session: &OwnerSessionProof,
    fetched: Vec<FetchedCache>,
) -> Result<usize> {
    let manager = CoreManager::global();
    let _lifecycle = manager.lifecycle_lock.lock().await;
    let unchanged = matches!(*manager.get_running_mode(), RunningMode::Service)
        && active_service_session().is_ok_and(|current| *current == *session);
    let declared = if unchanged {
        match applied_remote_providers(runtime, app_dir) {
            Ok(declared) => declared,
            Err(error) => {
                discard_fetched(fetched).await;
                return Err(error);
            }
        }
    } else {
        Vec::new()
    };
    let mut synced = 0;
    for cache in fetched {
        let target = app_dir.join(cache.declared.destination.as_str());
        if !declared.contains(&cache.declared) || same_contents(&cache.temp, &target).await {
            remove_temp(&cache.temp).await;
            continue;
        }
        match tokio::fs::rename(&cache.temp, &target).await {
            Ok(()) => synced += 1,
            Err(error) => {
                logging!(
                    warn,
                    Type::Service,
                    "failed to rename provider cache {} to {}: {error}",
                    cache.temp.display(),
                    target.display()
                );
                remove_temp(&cache.temp).await;
            }
        }
    }
    Ok(synced)
}

async fn recheck_identity(
    credentials: &OwnerCredentials,
    session: &OwnerSessionProof,
    cache: &FetchedCache,
) -> Result<Fetch> {
    let request = RuntimeFileRequest {
        destination: cache.declared.destination.as_str().to_owned(),
        offset: cache.identity.len,
    };
    Ok(match read_chunk(credentials, session, &request).await? {
        None => Fetch::SessionLost,
        Some(RuntimeFileOutcome::Chunk { hex, len, mtime_ns })
            if cache
                .identity
                .matches_eof(FileIdentity { len, mtime_ns }, hex.is_empty()) =>
        {
            Fetch::Complete(cache.identity)
        }
        Some(_) => Fetch::NotReady,
    })
}

// updatedAt changes after cache writes; compare it before and after readback.
async fn provider_load_times() -> Result<ProviderLoadTimes> {
    let mihomo = Handle::mihomo();
    let (rules, proxies) = tokio::join!(mihomo.get_rule_providers(), mihomo.get_proxy_providers());
    let rules = rules.map_err(|error| anyhow!("failed to query rule providers: {error}"))?;
    let proxies = proxies.map_err(|error| anyhow!("failed to query proxy providers: {error}"))?;
    let mut loaded = ProviderLoadTimes::new();
    for (name, provider) in rules.providers {
        loaded.insert(("rule-providers", name), epoch_nanos(&provider.updated_at));
    }
    for (name, provider) in proxies.providers {
        loaded.insert(
            ("proxy-providers", name),
            provider.updated_at.as_deref().and_then(epoch_nanos),
        );
    }
    Ok(loaded)
}

fn epoch_nanos(rfc3339: &str) -> Option<u64> {
    let parsed = chrono::DateTime::parse_from_rfc3339(rfc3339).ok()?;
    u64::try_from(parsed.timestamp_nanos_opt()?).ok()
}

async fn same_contents(temp: &Path, target: &Path) -> bool {
    use tokio::io::AsyncReadExt as _;

    let (Ok(mut left), Ok(mut right)) = (tokio::fs::File::open(temp).await, tokio::fs::File::open(target).await) else {
        return false;
    };
    let (Ok(left_meta), Ok(right_meta)) = (left.metadata().await, right.metadata().await) else {
        return false;
    };
    if left_meta.len() != right_meta.len() {
        return false;
    }
    let mut remaining = left_meta.len();
    let mut left_buf = vec![0_u8; CONTENT_COMPARE_CHUNK];
    let mut right_buf = vec![0_u8; CONTENT_COMPARE_CHUNK];
    while remaining > 0 {
        let take = usize::try_from(remaining).map_or(CONTENT_COMPARE_CHUNK, |rest| rest.min(CONTENT_COMPARE_CHUNK));
        if left.read_exact(&mut left_buf[..take]).await.is_err()
            || right.read_exact(&mut right_buf[..take]).await.is_err()
        {
            return false;
        }
        if left_buf[..take] != right_buf[..take] {
            return false;
        }
        remaining -= take as u64;
    }
    true
}

async fn discard_fetched(fetched: Vec<FetchedCache>) {
    for cache in fetched {
        remove_temp(&cache.temp).await;
    }
}
