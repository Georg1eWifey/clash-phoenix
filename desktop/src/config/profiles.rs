use super::{PrfItem, PrfSelected, prfitem::missing_companions, profile_import};
use crate::core::notify::{Refresh, announce};
use crate::{
    core::{handle, tray::Tray},
    process::AsyncHandler,
    utils::{
        dirs::{self, PathBufExec as _},
        help,
    },
};
use anyhow::{Context as _, Result, bail, ensure};
use futures::FutureExt as _;
use parking_lot::Mutex;
use phoenix_logging::{Type, logging};
use phoenix_mihomo::models::{Proxies, ProxyProviders, ProxyType, VehicleType};
use phoenix_profile::RemoteProfileRefresh;
use phoenix_profile::selected_nodes::{
    SelectedGroup, SelectedNodesPlan, reconcile_selected_nodes, selected_nodes_need_confirmation, unsettled_selections,
};
use phoenix_profile::subscription::normalize_profile_home_url;
pub use phoenix_profile::{IProfilePreview, IProfiles};
use phoenix_task::draft::Draft;
use phoenix_task::retry::{RetryError, RetryPolicy, retry, retry_with_state};
use serde_yaml_ng::Mapping;
use std::num::NonZeroUsize;
use std::{
    collections::HashMap,
    panic::AssertUnwindSafe,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::{Duration, SystemTime},
};
use tokio::{
    fs,
    sync::{oneshot, watch},
    time::Instant,
};
use tristr::alias::String;

pub(crate) static PROFILE_WRITE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

static SELECTED_ACTIVATION: OnceLock<watch::Sender<SelectedActivation>> = OnceLock::new();

// The plugin already limits the request/response phase to 5 seconds. This outer timeout also covers
// lock acquisition, connection-pool waiting, and local-socket connection establishment.
const MIHOMO_OPERATION_TIMEOUT: Duration = Duration::from_secs(10);
const SELECTED_NODES_RECHECK_DELAY: Duration = Duration::from_secs(1);
/// Bounds retries while provider-backed groups finish loading.
const SELECTED_NODES_SETTLE_DEADLINE: Duration = Duration::from_secs(30);
/// How often a restore looks again while waiting for those groups.
const SELECTED_NODES_SETTLE_INTERVAL: Duration = Duration::from_secs(1);
/// Bounds startup waiting; remaining selections continue restoring in the background.
const SELECTED_NODES_FIRST_PASS_BUDGET: Duration = Duration::from_secs(3);

pub(crate) async fn cleanup_profile_files(files: Vec<String>) {
    let Ok(dir) = dirs::app_profiles_dir() else {
        return;
    };
    for file in files {
        let path = dir.join(file.as_str());
        if let Err(error) = path.remove_if_exists().await {
            logging!(
                warn,
                Type::Config,
                "Failed to remove deleted profile file {}: {error:#}",
                path.display()
            );
        }
    }
}

pub(crate) async fn load_profiles() -> IProfiles {
    let path = match dirs::profiles_path() {
        Ok(p) => p,
        Err(err) => {
            logging!(error, Type::Config, "failed to get profiles path: {err:#}");
            return IProfiles::default();
        }
    };

    match help::read_yaml::<IProfiles>(&path).await {
        Ok(mut profiles) => {
            let home_changed = profiles.apply_load_defaults(
                || help::get_uid("d").into(),
                |home| normalize_profile_home_url(home).is_some(),
            );
            if home_changed && let Err(err) = save_profiles(&profiles).await {
                logging!(error, Type::Config, "无法保存已清理的 profiles.yaml: {err:#}");
            }
            profiles
        }
        Err(err) => {
            logging!(error, Type::Config, "failed to read profiles.yaml: {err:#}");
            IProfiles::default()
        }
    }
}

pub(crate) async fn save_profiles(profiles: &IProfiles) -> Result<()> {
    help::save_yaml(
        &dirs::profiles_path()?,
        profiles,
        Some("# Profiles Config for Clash Phoenix"),
    )
    .await
}

async fn append_item(profiles: &mut IProfiles, item: &mut PrfItem) -> Result<()> {
    if item.uid.is_none() {
        bail!("the uid should not be null");
    }

    if let Some(file_data) = item.file_data.take() {
        if item.file.is_none() {
            bail!("the file should not be null");
        }

        let file = item
            .file
            .clone()
            .ok_or_else(|| anyhow::anyhow!("file field is required when file_data is provided"))?;
        let path = dirs::app_profiles_dir()?.join(file.as_str());

        fs::write(&path, file_data.as_bytes())
            .await
            .with_context(|| format!("failed to write to file \"{file}\""))?;
    }

    profiles.append_item(item);
    Ok(())
}

struct ParsedProfile {
    path: PathBuf,
    modified: SystemTime,
    len: u64,
    mapping: Arc<Mapping>,
}

/// Every render reads the current profile, so the last one parsed is the only one worth keeping.
static LAST_PARSED: Mutex<Option<ParsedProfile>> = Mutex::new(None);

async fn read_profile(cache: &Mutex<Option<ParsedProfile>>, path: &Path) -> Result<Arc<Mapping>> {
    // Taken before the read, so a write in between is noticed on the next call.
    let stamp = match fs::metadata(path).await {
        Ok(metadata) => metadata.modified().ok().map(|modified| (modified, metadata.len())),
        Err(_) => None,
    };
    if let Some((modified, len)) = stamp
        && let Some(parsed) = &*cache.lock()
        && parsed.path == path
        && parsed.modified == modified
        && parsed.len == len
    {
        return Ok(Arc::clone(&parsed.mapping));
    }
    let mapping = Arc::new(help::read_mapping(path).await?);
    *cache.lock() = stamp.map(|(modified, len)| ParsedProfile {
        path: path.to_path_buf(),
        modified,
        len,
        mapping: Arc::clone(&mapping),
    });
    Ok(mapping)
}

pub(crate) async fn current_mapping(profiles: &IProfiles) -> Result<Mapping> {
    match (profiles.current.as_ref(), profiles.items.as_ref()) {
        (Some(current), Some(items)) => {
            if let Some(item) = items.iter().find(|e| e.uid.as_ref() == Some(current)) {
                let file_path = match item.file.as_ref() {
                    Some(file) => dirs::app_profiles_dir()?.join(file.as_str()),
                    None => bail!("failed to get the file field"),
                };
                let mapping = read_profile(&LAST_PARSED, &file_path).await?;
                // Copying a large profile is pure CPU, like parsing it.
                return Ok(AsyncHandler::spawn_blocking(move || mapping.as_ref().clone()).await?);
            }
            bail!("failed to find the current profile \"uid:{current}\"");
        }
        _ => Ok(Mapping::new()),
    }
}

// These helpers serialize asynchronous operations against committed profile data.
use crate::config::Config;

pub(crate) async fn create_profile(
    mut item: PrfItem,
    node_links: Option<std::string::String>,
    rules_from: Option<std::string::String>,
) -> Result<()> {
    let _write = PROFILE_WRITE_LOCK.lock().await;
    let profiles = Config::profiles().await;
    let mut companions = missing_companions(item.option.get_or_insert_default());
    if node_links.is_some() || rules_from.is_some() {
        let root = dirs::app_profiles_dir()?;
        let snapshot = profiles.data_arc();
        let prepared = tokio::task::spawn_blocking(move || {
            let yaml = profile_import::prepare_new(
                &root,
                &snapshot,
                &mut item,
                &mut companions,
                node_links.as_deref(),
                rules_from.as_deref(),
            )?;
            Ok::<_, anyhow::Error>((item, companions, yaml))
        })
        .await??;
        let yaml;
        (item, companions, yaml) = prepared;
        let outcome = crate::core::validate::CoreConfigValidator::global()
            .validate_config_outcome_with(&yaml)
            .await?;
        ensure!(outcome.is_valid(), "{outcome}");
    }
    companions.push(item);
    let mut created = Vec::new();
    let result = profiles
        .with_data_modify::<_, _, _, anyhow::Error>(|mut candidate| async {
            for mut entry in companions {
                append_new_item(&mut candidate, &mut entry, &mut created).await?;
            }
            save_profiles(&candidate).await?;
            Ok((candidate, ()))
        })
        .await;
    if result.is_err() {
        cleanup_profile_files(created).await;
    }
    result
}

async fn append_new_item(profiles: &mut IProfiles, item: &mut PrfItem, created: &mut Vec<String>) -> Result<()> {
    use tokio::io::AsyncWriteExt as _;
    let name = item.file.as_ref().context("missing profile filename")?;
    let data = item.file_data.take().context("missing profile data")?;
    let path = dirs::app_profiles_dir()?.join(name.as_str());
    // Only files this transaction actually created can be removed on failure.
    let mut file = fs::File::create_new(path).await?;
    created.push(name.clone());
    file.write_all(data.as_bytes()).await?;
    file.flush().await?;
    profiles.append_item(item);
    Ok(())
}

/// Older profiles may predate per-profile proxy companions.
pub(crate) async fn attach_proxy_companion(uid: &str, content: String) -> Result<()> {
    let mut companion = super::prfitem::from_proxies();
    companion.file_data = Some(content);
    let profiles = Config::profiles().await;
    let mut created = Vec::new();
    let result = profiles
        .with_data_modify::<_, _, _, anyhow::Error>(|mut candidate| async {
            let original = candidate.clone();
            let item = candidate.get_item_mut(uid)?;
            ensure!(
                matches!(item.itype.as_deref(), Some("local" | "remote"))
                    && item.current_proxies().is_none_or(|id| id.is_empty()),
                "profile changed during import"
            );
            item.option.get_or_insert_default().proxies.clone_from(&companion.uid);
            append_new_item(&mut candidate, &mut companion, &mut created).await?;
            let guard = if candidate.current.as_deref() == Some(uid) {
                let update = crate::core::CoreManager::global()
                    .update_config_forced_with_profiles(&candidate, &original, &[])
                    .await?;
                Some(update.map_err(|outcome| anyhow::anyhow!("{outcome}"))?)
            } else {
                save_profiles(&candidate).await?;
                None
            };
            Ok((candidate, guard))
        })
        .await;
    match result {
        Ok(guard) => {
            if guard.is_some() {
                activate_selected_nodes();
            }
            drop(guard);
            announce(Refresh::Profiles);
            Ok(())
        }
        Err(error) => {
            cleanup_profile_files(created).await;
            Err(error)
        }
    }
}

/// Applies `edit` to the committed profiles; commits only when the edit succeeds.
async fn with_profiles_edit<F, Fut>(edit: F) -> Result<()>
where
    F: FnOnce(IProfiles) -> Fut + Send,
    Fut: std::future::Future<Output = Result<IProfiles>> + Send,
{
    Config::profiles()
        .await
        .with_data_modify(|profiles| async move {
            let profiles = edit(profiles).await?;
            Ok((profiles, ()))
        })
        .await
}

pub(crate) async fn append_profile(item: &mut PrfItem) -> Result<()> {
    let profiles = Config::profiles().await;
    append_to_profile_index(&profiles, item).await
}

pub(super) async fn append_to_profile_index(profiles: &Draft<IProfiles>, item: &mut PrfItem) -> Result<()> {
    profiles
        .with_data_modify(|mut profiles| async move {
            append_item(&mut profiles, item).await?;
            Ok((profiles, ()))
        })
        .await
}

pub(crate) async fn patch_profile_item(index: &str, item: &PrfItem) -> Result<()> {
    let _write = PROFILE_WRITE_LOCK.lock().await;
    with_profiles_edit(|mut profiles| async move {
        profiles.patch_item(index, item)?;
        save_profiles(&profiles).await?;
        Ok(profiles)
    })
    .await
}

pub(crate) async fn reorder_profiles(active_id: &str, over_id: &str) -> Result<()> {
    with_profiles_edit(|mut profiles| async move {
        if profiles.reorder(active_id, over_id) {
            save_profiles(&profiles).await?;
        }
        Ok(profiles)
    })
    .await
}

pub(crate) async fn save_committed_profiles() -> Result<()> {
    with_profiles_edit(|profiles| async move { save_profiles(&profiles).await.map(|_| profiles) }).await
}

pub(crate) async fn save_remote_refresh(uid: &str, url: &str, refresh: RemoteProfileRefresh) -> Result<()> {
    with_profiles_edit(|mut profiles| async move {
        let profile = profiles.get_item_mut(uid)?;
        profile.apply_remote_refresh(url, refresh.extra, refresh.home, refresh.updated, &refresh.option)?;
        let file = profile
            .file
            .get_or_insert_with(|| format!("{}.yaml", help::get_uid("R")).into());
        let path = dirs::app_profiles_dir()?.join(file.as_str());
        help::save_yaml_str(&path, &refresh.body, None).await?;
        save_profiles(&profiles).await?;
        Ok(profiles)
    })
    .await
}

fn selected_group<'a>(snapshot: &'a Proxies, name: &str) -> Option<SelectedGroup<'a>> {
    let group = snapshot.proxies.get(name)?;
    Some(SelectedGroup {
        members: group.all.as_deref(),
        current: group.now.as_deref(),
        selectable: matches!(
            group.proxy_type,
            ProxyType::Selector | ProxyType::URLTest | ProxyType::Fallback | ProxyType::LoadBalance
        ),
    })
}

/// Cancels restoration so it cannot overwrite a newer selection or profile snapshot.
pub(crate) fn supersede_selected_activation() {
    if let Some(inbox) = SELECTED_ACTIVATION.get() {
        inbox.send_modify(|state| state.replace(None));
    }
}

fn is_activation_current(generation: u64) -> bool {
    SELECTED_ACTIVATION
        .get()
        .is_some_and(|inbox| inbox.borrow().generation == generation)
}

async fn fetch_proxies_with_timeout() -> Result<Proxies> {
    let interval = Duration::from_millis(500);
    let attempts =
        NonZeroUsize::MIN.saturating_add((MIHOMO_OPERATION_TIMEOUT.as_millis() / interval.as_millis()) as usize + 1);
    let mut proxies = tokio::time::timeout(
        MIHOMO_OPERATION_TIMEOUT,
        retry(RetryPolicy::fixed(attempts, interval), |_| async {
            handle::Handle::mihomo().get_proxies().await.map_err(|error| {
                logging!(debug, Type::Config, "mihomo proxies are not ready yet: {error:#}");
                RetryError::Retry(error)
            })
        }),
    )
    .await
    .context("timed out while waiting for mihomo proxies")??;
    crate::feat::speed_test::hide_groups(&mut proxies);
    Ok(proxies)
}

async fn select_node_with_timeout(group_name: &str, node: &str) -> Result<()> {
    tokio::time::timeout(MIHOMO_OPERATION_TIMEOUT, async {
        handle::Handle::mihomo().select_node_for_group(group_name, node).await
    })
    .await
    .with_context(|| format!("timed out while selecting node [{node}] for group [{group_name}]"))?
    .with_context(|| format!("failed to select node [{node}] for group [{group_name}]"))
}

// mihomo lists these first in GLOBAL, so an unpicked GLOBAL starts on DIRECT.
const GLOBAL_BUILTINS: [&str; 2] = ["DIRECT", "REJECT"];

/// GLOBAL's first visible group, else its first node, while GLOBAL is still on a built-in.
fn global_exit_target(proxies: &Proxies) -> Option<&str> {
    let global = proxies.proxies.get("GLOBAL")?;
    if !global.now.as_deref().is_some_and(|now| GLOBAL_BUILTINS.contains(&now)) {
        return None;
    }
    let members = global.all.as_deref()?;
    let is_visible_group = |name: &str| {
        proxies.proxies.get(name).is_some_and(|proxy| {
            proxy.hidden != Some(true)
                && matches!(
                    proxy.proxy_type,
                    ProxyType::Selector | ProxyType::URLTest | ProxyType::Fallback | ProxyType::LoadBalance
                )
        })
    };
    members
        .iter()
        .find(|name| is_visible_group(name))
        .or_else(|| members.iter().find(|name| !GLOBAL_BUILTINS.contains(&name.as_str())))
        .map(|name| name.as_str())
}

/// Moves GLOBAL off a built-in unless the profile records any GLOBAL choice.
pub(crate) async fn leave_default_global_exit() -> Result<()> {
    leave_default_global_exit_if(|| true).await
}

async fn leave_default_global_exit_if(is_current: impl FnOnce() -> bool) -> Result<()> {
    let profiles = Config::profiles().await.data_arc();
    let has_record = profiles
        .current
        .as_ref()
        .and_then(|current| profiles.get_item(current).ok())
        .and_then(|item| item.selected.as_deref())
        .is_some_and(|selected| selected.iter().any(|item| item.name.as_deref() == Some("GLOBAL")));
    if has_record {
        return Ok(());
    }
    let snapshot = fetch_proxies_with_timeout().await?;
    let Some(target) = global_exit_target(&snapshot).filter(|_| is_current()) else {
        return Ok(());
    };
    select_node_with_timeout(&String::from("GLOBAL"), &String::from(target)).await?;
    logging!(info, Type::Config, "moved GLOBAL off its built-in default to {target}");
    Ok(())
}

fn remaining_activations(
    activations: &[(String, String)],
    completed: &HashMap<String, String>,
) -> Vec<(String, String)> {
    activations
        .iter()
        .filter(|(group_name, node)| completed.get(group_name) != Some(node))
        .cloned()
        .collect()
}

async fn apply_activations(
    activations: &[(String, String)],
    completed: &mut HashMap<String, String>,
    generation: u64,
) -> Option<usize> {
    let mut activated_count = 0;
    for (group_name, node) in remaining_activations(activations, completed) {
        if !is_activation_current(generation) {
            return None;
        }
        match select_node_with_timeout(&group_name, &node).await {
            Ok(()) => {
                if !is_activation_current(generation) {
                    return None;
                }
                logging!(
                    info,
                    Type::Config,
                    "Selected node for proxy: {group_name}, node: {node}"
                );
                completed.insert(group_name, node);
                activated_count += 1;
            }
            Err(err) => logging!(error, Type::Config, "{err:#}"),
        }
        if !is_activation_current(generation) {
            return None;
        }
    }
    Some(activated_count)
}

/// Shows the selections the core reports now in the window and the tray.
async fn show_activation(generation: u64) {
    if !is_activation_current(generation) {
        return;
    }
    announce(Refresh::Clash);
    Tray::global().request_menu_update();
    if let Err(err) = Tray::global().update_tooltip().await {
        logging!(
            warn,
            Type::Config,
            "failed to update tray tooltip after profile switch: {err:#}"
        );
    }
}

async fn persist_selected_update<F, Fut>(supersede: bool, edit: F) -> Result<()>
where
    F: FnOnce(IProfiles) -> Fut + Send,
    Fut: std::future::Future<Output = Result<(IProfiles, bool)>> + Send,
{
    let changed = Config::profiles().await.with_data_modify(edit).await?;
    if changed {
        if supersede {
            supersede_selected_activation();
        }
        announce(Refresh::Profiles);
    }
    Ok(())
}

fn current_item_mut(profiles: &mut IProfiles) -> Option<&mut PrfItem> {
    let current = profiles.current.clone()?;
    profiles
        .items
        .as_mut()?
        .iter_mut()
        .find(|item| item.uid.as_ref() == Some(&current))
}

/// Records a backend-made selection so the next core start restores it.
pub(crate) async fn record_selected_node(group_name: &str, node: &str) -> Result<()> {
    persist_selected_update(true, move |mut profiles| async move {
        let Some(item) = current_item_mut(&mut profiles) else {
            return Ok((profiles, false));
        };

        let selected = item.selected.get_or_insert_with(Vec::new);
        match selected
            .iter_mut()
            .find(|entry| entry.name.as_deref() == Some(group_name))
        {
            Some(entry) => {
                if entry.now.as_deref() == Some(node) {
                    return Ok((profiles, false));
                }
                entry.now = Some(node.into());
            }
            None => selected.push(PrfSelected {
                name: Some(group_name.into()),
                now: Some(node.into()),
            }),
        }
        save_profiles(&profiles).await?;
        Ok((profiles, true))
    })
    .await
}

fn remove_selected_node(selected: &mut Vec<PrfSelected>, group_name: &str) -> bool {
    let original_len = selected.len();
    selected.retain(|entry| entry.name.as_deref() != Some(group_name));
    selected.len() != original_len
}

pub(crate) async fn forget_selected_node(group_name: &str) -> Result<()> {
    persist_selected_update(true, move |mut profiles| async move {
        let Some(item) = current_item_mut(&mut profiles) else {
            return Ok((profiles, false));
        };

        let Some(mut selected) = item.selected.take() else {
            return Ok((profiles, false));
        };
        if !remove_selected_node(&mut selected, group_name) {
            item.selected = Some(selected);
            return Ok((profiles, false));
        }

        if !selected.is_empty() {
            item.selected = Some(selected);
        }
        save_profiles(&profiles).await?;
        Ok((profiles, true))
    })
    .await
}

async fn persist_reconciled_selected(
    profile_uid: &str,
    original_selected: &[PrfSelected],
    selected: Vec<PrfSelected>,
    generation: u64,
) -> Result<()> {
    if !is_activation_current(generation) {
        return Ok(());
    }

    persist_selected_update(false, move |mut profiles| async move {
        if !is_activation_current(generation) || profiles.current.as_deref() != Some(profile_uid) {
            return Ok((profiles, false));
        }

        let profile = profiles
            .items
            .as_mut()
            .and_then(|items| items.iter_mut().find(|item| item.uid.as_deref() == Some(profile_uid)))
            .with_context(|| format!("failed to find the profile item \"uid:{profile_uid}\""))?;
        if profile.selected.as_deref().unwrap_or(&[]) != original_selected {
            return Ok((profiles, false));
        }

        profile.selected = (!selected.is_empty()).then_some(selected);
        save_profiles(&profiles).await?;
        Ok((profiles, true))
    })
    .await
}

/// What a restore asks of the running core.
trait RestoreCore: Sync {
    fn is_current(&self) -> bool;
    /// Whether every proxy provider has its nodes.
    fn providers_loaded(&self) -> impl Future<Output = bool> + Send;
    fn proxies(&self) -> impl Future<Output = Result<Proxies>> + Send;
    /// Returns how many groups it switched, or `None` once a newer selection took over.
    fn select(
        &self,
        activations: &[(String, String)],
        completed: &mut HashMap<String, String>,
    ) -> impl Future<Output = Option<usize>> + Send;
    fn selections_changed(&self);
}

struct RunningCore {
    generation: u64,
}

impl RestoreCore for RunningCore {
    fn is_current(&self) -> bool {
        is_activation_current(self.generation)
    }

    async fn providers_loaded(&self) -> bool {
        let providers = handle::Handle::mihomo().get_proxy_providers();
        tokio::time::timeout(MIHOMO_OPERATION_TIMEOUT, providers)
            .await
            .is_ok_and(|providers| providers.is_ok_and(|providers| have_loaded(&providers)))
    }

    async fn proxies(&self) -> Result<Proxies> {
        fetch_proxies_with_timeout().await
    }

    async fn select(&self, activations: &[(String, String)], completed: &mut HashMap<String, String>) -> Option<usize> {
        apply_activations(activations, completed, self.generation).await
    }

    fn selections_changed(&self) {
        announce(Refresh::Clash);
        Tray::global().request_menu_update();
    }
}

/// The core lists its built-in provider as soon as it has a configuration, before the others load.
fn have_loaded(providers: &ProxyProviders) -> bool {
    !providers.providers.is_empty()
        && providers
            .providers
            .values()
            .all(|provider| provider.vehicle_type == VehicleType::Compatible || !provider.proxies.is_empty())
}

/// Groups a restore may still put back: not on their node yet, and not known to have lost it.
///
/// A group whose provider is still loading lists other nodes, or a placeholder, in the meantime.
/// Only `providers_loaded` makes a missing node final.
fn restorable_groups(
    plan: &SelectedNodesPlan,
    completed: &HashMap<String, String>,
    snapshot: &Proxies,
    providers_loaded: bool,
) -> Vec<String> {
    // The core publishes all groups of a configuration at once, and GLOBAL is always one of them.
    let groups_loaded = snapshot.proxies.contains_key("GLOBAL");
    let is_lost = |item: &PrfSelected| {
        let (Some(group_name), Some(node)) = (&item.name, &item.now) else {
            return true;
        };
        match selected_group(snapshot, group_name) {
            None => groups_loaded,
            Some(group) => {
                providers_loaded
                    && group
                        .members
                        .is_some_and(|nodes| !nodes.is_empty() && !nodes.iter().any(|member| node == member.as_str()))
            }
        }
    };
    let candidates: Vec<PrfSelected> = plan
        .selected
        .iter()
        .filter(|item| !is_lost(item) && !item.name.as_ref().is_some_and(|name| completed.contains_key(name)))
        .cloned()
        .collect();
    unsettled_selections(&candidates, snapshot, selected_group)
}

struct Restore<'a, C> {
    core: &'a C,
    selected: &'a [PrfSelected],
    completed: &'a mut HashMap<String, String>,
    deadline: Instant,
    providers_loaded: bool,
}

impl<C: RestoreCore> Restore<'_, C> {
    async fn attempt(&mut self) -> Result<(), RetryError<()>> {
        if !self.core.is_current() {
            return Ok(());
        }
        // Asked before the groups, so that a group read afterwards already has its provider's nodes.
        if !self.providers_loaded {
            self.providers_loaded = self.core.providers_loaded().await;
        }
        let snapshot = self.core.proxies().await;
        let expired = Instant::now() >= self.deadline;
        let Ok(snapshot) = snapshot else {
            return if expired { Ok(()) } else { Err(RetryError::Retry(())) };
        };
        if !self.core.is_current() {
            return Ok(());
        }
        let plan = reconcile_selected_nodes(self.selected, None, &snapshot, selected_group);
        let pending = restorable_groups(&plan, self.completed, &snapshot, self.providers_loaded);
        if pending.is_empty() {
            return Ok(());
        }
        if expired {
            logging!(
                warn,
                Type::Config,
                "gave up putting back {} selected node(s) the core never loaded: {}",
                pending.len(),
                pending.iter().map(String::as_str).collect::<Vec<_>>().join(", ")
            );
            return Ok(());
        }
        match self.core.select(&plan.activations, self.completed).await {
            None => return Ok(()),
            Some(0) => {}
            Some(_) => self.core.selections_changed(),
        }
        if restorable_groups(&plan, self.completed, &snapshot, self.providers_loaded).is_empty() {
            Ok(())
        } else {
            Err(RetryError::Retry(()))
        }
    }
}

/// Retries selections while provider-backed groups finish loading. Never prunes a saved selection.
async fn settle_pending_selections(
    core: &impl RestoreCore,
    selected: &[PrfSelected],
    completed: &mut HashMap<String, String>,
) {
    let attempts = NonZeroUsize::MIN.saturating_add(
        (SELECTED_NODES_SETTLE_DEADLINE.as_millis() / SELECTED_NODES_SETTLE_INTERVAL.as_millis()) as usize,
    );
    let restore = Restore {
        core,
        selected,
        completed,
        deadline: Instant::now() + SELECTED_NODES_SETTLE_DEADLINE,
        providers_loaded: false,
    };
    tokio::time::sleep(SELECTED_NODES_SETTLE_INTERVAL).await;
    let _ = retry_with_state(
        RetryPolicy::fixed(attempts, SELECTED_NODES_SETTLE_INTERVAL),
        restore,
        |restore, _| Box::pin(restore.attempt()),
    )
    .await;
}

async fn activate_selected_nodes_worker(
    profile_uid: String,
    selected: Vec<PrfSelected>,
    generation: u64,
    request: ActivationRequest,
) -> Result<()> {
    let first_snapshot = fetch_proxies_with_timeout().await?;
    if !is_activation_current(generation) {
        return Ok(());
    }

    let needs_confirmation = selected_nodes_need_confirmation(&selected, &first_snapshot, selected_group);
    let immediate_plan = reconcile_selected_nodes(&selected, None, &first_snapshot, selected_group);
    logging!(
        debug,
        Type::Config,
        "immediate selected nodes activation plan: {immediate_plan:?}"
    );

    let mut completed_activations = HashMap::new();
    if apply_activations(&immediate_plan.activations, &mut completed_activations, generation)
        .await
        .is_none()
    {
        return Ok(());
    }

    if let ActivationRequest::Restore(first_pass) = request {
        // The rest depends on providers, which must not keep the caller from enabling the system proxy.
        let _ = first_pass.send(());
        show_activation(generation).await;
        if !restorable_groups(&immediate_plan, &completed_activations, &first_snapshot, false).is_empty() {
            let core = RunningCore { generation };
            settle_pending_selections(&core, &selected, &mut completed_activations).await;
        }
        return Ok(());
    }

    // The configuration itself is new, and nothing else announces that after a profile switch.
    show_activation(generation).await;

    let plan = if needs_confirmation {
        tokio::time::sleep(SELECTED_NODES_RECHECK_DELAY).await;
        if !is_activation_current(generation) {
            return Ok(());
        }
        let second_snapshot = fetch_proxies_with_timeout().await?;
        if !is_activation_current(generation) {
            return Ok(());
        }
        let confirmed_plan =
            reconcile_selected_nodes(&selected, Some(&first_snapshot), &second_snapshot, selected_group);
        logging!(
            debug,
            Type::Config,
            "confirmed selected nodes activation plan: {confirmed_plan:?}"
        );
        let Some(confirmed_activated_count) =
            apply_activations(&confirmed_plan.activations, &mut completed_activations, generation).await
        else {
            return Ok(());
        };
        if confirmed_activated_count > 0 && is_activation_current(generation) {
            RunningCore { generation }.selections_changed();
        }
        confirmed_plan
    } else {
        immediate_plan
    };
    if !is_activation_current(generation) {
        return Ok(());
    }

    if plan.repaired_count > 0 && is_activation_current(generation) {
        logging!(
            info,
            Type::Config,
            "repairing {} invalid selected node record(s) for profile {profile_uid}",
            plan.repaired_count
        );
        persist_reconciled_selected(&profile_uid, &selected, plan.selected, generation).await?;
    }

    Ok(())
}

enum ActivationRequest {
    /// Prune records after a fully loaded profile switch.
    Prune,
    /// Preserve records at startup and release the first-pass waiter on early exit.
    Restore(oneshot::Sender<()>),
}

#[derive(Default)]
struct SelectedActivation {
    generation: u64,
    pending: Option<ActivationRequest>,
}

impl SelectedActivation {
    fn replace(&mut self, request: Option<ActivationRequest>) {
        self.generation = self.generation.wrapping_add(1);
        self.pending = request;
    }
}

pub(crate) fn activate_selected_nodes() {
    submit_selected_activation(ActivationRequest::Prune);
}

/// Restores available selections before the system proxy points at the core, then retries the rest.
pub(crate) async fn restore_selected_nodes() {
    let (first_pass, done) = oneshot::channel();
    submit_selected_activation(ActivationRequest::Restore(first_pass));
    if tokio::time::timeout(SELECTED_NODES_FIRST_PASS_BUDGET, done)
        .await
        .is_err()
    {
        logging!(
            warn,
            Type::Config,
            "starting without having put the selected nodes back yet; still trying"
        );
    }
}

fn submit_selected_activation(request: ActivationRequest) {
    logging!(debug, Type::Config, "starting activating selected nodes");
    let inbox = SELECTED_ACTIVATION.get_or_init(|| {
        let (inbox, changes) = watch::channel(SelectedActivation::default());
        let worker_inbox = inbox.clone();
        AsyncHandler::spawn(move || run_selected_activation(worker_inbox, changes));
        inbox
    });
    inbox.send_modify(|state| state.replace(Some(request)));
}

async fn run_selected_activation(
    inbox: watch::Sender<SelectedActivation>,
    mut changes: watch::Receiver<SelectedActivation>,
) {
    while changes.changed().await.is_ok() {
        let mut activation = None;
        inbox.send_if_modified(|state| {
            activation = state.pending.take().map(|request| (state.generation, request));
            // Taking the request leaves the active generation unchanged.
            false
        });
        if let Some((generation, request)) = activation
            && AssertUnwindSafe(activate_selected_request(generation, request))
                .catch_unwind()
                .await
                .is_err()
        {
            logging!(error, Type::Config, "selected nodes activation panicked");
        }
    }
}

async fn activate_selected_request(generation: u64, request: ActivationRequest) {
    if !is_activation_current(generation) {
        return;
    }

    let result = async {
        // A draft may be a profile switch that has not passed validation yet.
        let profiles = Config::profiles().await.data_arc();
        let current = profiles.current.clone().context("no current profile running")?;
        let selected = profiles
            .get_item(&current)
            .context("failed to get current profile")?
            .selected
            .clone()
            .unwrap_or_default();

        if Config::clash().await.latest_arc().get_mode().as_deref() == Some("global")
            && is_activation_current(generation)
            && let Err(err) = leave_default_global_exit_if(|| is_activation_current(generation)).await
        {
            logging!(warn, Type::Config, "failed to move GLOBAL off its default: {err:#}");
        }

        if !is_activation_current(generation) {
            return Ok(());
        }
        if selected.is_empty() {
            show_activation(generation).await;
            return Ok(());
        }
        activate_selected_nodes_worker(current, selected, generation, request).await
    }
    .await;

    if is_activation_current(generation) {
        if let Err(err) = result {
            logging!(error, Type::Config, "failed to activate selected nodes: {err:#}");
            // The profile itself is already active even if node restoration failed.
            show_activation(generation).await;
        }
        logging!(debug, Type::Config, "activating selected nodes done!");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use phoenix_mihomo::models::{Proxy, ProxyProvider};
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn selected(group: &str, node: &str) -> PrfSelected {
        PrfSelected {
            name: Some(group.into()),
            now: Some(node.into()),
        }
    }

    #[test]
    fn removes_only_the_requested_group_selection() {
        let mut selections = vec![selected("Proxy", "Node A"), selected("Fallback", "Node B")];

        assert!(remove_selected_node(&mut selections, "Proxy"));
        assert_eq!(selections, vec![selected("Fallback", "Node B")]);
    }

    #[test]
    fn removing_a_missing_group_is_idempotent() {
        let mut selections = vec![selected("Proxy", "Node A")];

        assert!(!remove_selected_node(&mut selections, "Missing"));
        assert_eq!(selections, vec![selected("Proxy", "Node A")]);
    }

    fn proxies(groups: Vec<(&str, &[&str], Option<&str>)>) -> Proxies {
        Proxies {
            proxies: groups
                .into_iter()
                .map(|(name, all, now)| {
                    (
                        name.to_owned(),
                        Proxy {
                            name: name.to_owned(),
                            all: Some(all.iter().map(|node| (*node).to_owned()).collect()),
                            now: now.map(str::to_owned),
                            proxy_type: ProxyType::Selector,
                            ..Proxy::default()
                        },
                    )
                })
                .collect::<HashMap<_, _>>(),
        }
    }

    /// A core whose only provider loads by its `loads_at`th poll.
    struct WarmingCore {
        loads_at: usize,
        loaded_nodes: &'static [&'static str],
        polls: AtomicUsize,
        changes: AtomicUsize,
    }

    impl WarmingCore {
        fn new(loads_at: usize, loaded_nodes: &'static [&'static str]) -> Self {
            Self {
                loads_at,
                loaded_nodes,
                polls: AtomicUsize::new(0),
                changes: AtomicUsize::new(0),
            }
        }

        async fn restore(&self, node: &str) -> (usize, usize) {
            settle_pending_selections(self, &[selected("Proxy", node)], &mut HashMap::new()).await;
            (self.polls.load(Ordering::Relaxed), self.changes.load(Ordering::Relaxed))
        }
    }

    impl RestoreCore for WarmingCore {
        fn is_current(&self) -> bool {
            true
        }

        async fn providers_loaded(&self) -> bool {
            self.polls.load(Ordering::Relaxed) + 1 >= self.loads_at
        }

        async fn proxies(&self) -> Result<Proxies> {
            let loaded = self.polls.fetch_add(1, Ordering::Relaxed) + 1 >= self.loads_at;
            // What mihomo lists for a group whose provider has no nodes yet.
            let nodes = if loaded { self.loaded_nodes } else { &["COMPATIBLE"] };
            Ok(proxies(vec![
                ("GLOBAL", &["Proxy"], Some("Proxy")),
                ("Proxy", nodes, nodes.first().copied()),
            ]))
        }

        async fn select(
            &self,
            activations: &[(String, String)],
            completed: &mut HashMap<String, String>,
        ) -> Option<usize> {
            completed.extend(activations.iter().cloned());
            Some(activations.len())
        }

        fn selections_changed(&self) {
            self.changes.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_removed_node_is_given_up_once_its_provider_loaded() {
        let core = WarmingCore::new(3, &["Node A", "Node B"]);
        assert_eq!(
            core.restore("renamed").await,
            (3, 0),
            "polls until the provider loads, then stops without announcing anything"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_node_that_loads_late_is_put_back_and_announced_once() {
        let core = WarmingCore::new(5, &["Node A", "Node B"]);
        assert_eq!(core.restore("Node B").await, (5, 1));
    }

    #[tokio::test(start_paused = true)]
    async fn a_provider_that_never_loads_is_retried_quietly_until_the_deadline() {
        let started = Instant::now();
        let (polls, changes) = WarmingCore::new(usize::MAX, &[]).restore("Node A").await;
        assert_eq!(changes, 0);
        assert!(polls >= 30, "gave up after {polls} polls");
        assert!(started.elapsed() >= SELECTED_NODES_SETTLE_DEADLINE);
    }

    #[test]
    fn only_loaded_groups_can_prove_a_selection_gone() {
        let saved = [selected("Proxy", "gone")];
        let pending = |snapshot: &Proxies, providers_loaded| {
            let plan = reconcile_selected_nodes(&saved, None, snapshot, selected_group);
            !restorable_groups(&plan, &HashMap::new(), snapshot, providers_loaded).is_empty()
        };
        let global = ("GLOBAL", &["DIRECT"][..], Some("DIRECT"));

        assert!(pending(&proxies(vec![]), true), "the core has no configuration yet");
        assert!(!pending(&proxies(vec![global]), false), "the group was removed");
        assert!(pending(&proxies(vec![global, ("Proxy", &[], None)]), true));
        let without_node = proxies(vec![global, ("Proxy", &["other"], Some("other"))]);
        assert!(pending(&without_node, false), "its provider may still bring the node");
        assert!(!pending(&without_node, true));
    }

    #[test]
    fn providers_count_as_loaded_only_with_nodes() {
        let providers = |entries: &[(VehicleType, usize)]| ProxyProviders {
            providers: entries
                .iter()
                .enumerate()
                .map(|(index, (vehicle_type, nodes))| {
                    let provider = ProxyProvider {
                        vehicle_type: vehicle_type.clone(),
                        proxies: std::iter::repeat_with(Proxy::default).take(*nodes).collect(),
                        ..ProxyProvider::default()
                    };
                    (index.to_string(), provider)
                })
                .collect(),
        };

        assert!(!have_loaded(&providers(&[])), "the core has no configuration yet");
        assert!(have_loaded(&providers(&[(VehicleType::Compatible, 0)])));
        assert!(!have_loaded(&providers(&[
            (VehicleType::Compatible, 2),
            (VehicleType::HTTP, 0)
        ])));
        assert!(have_loaded(&providers(&[
            (VehicleType::Compatible, 2),
            (VehicleType::HTTP, 1)
        ])));
    }

    #[tokio::test]
    async fn a_profile_is_parsed_again_only_after_it_changed() -> Result<()> {
        let root = std::env::temp_dir().join(help::get_uid("phoenix-parsed-profile-"));
        fs::create_dir_all(&root).await?;
        let path = root.join("profile.yaml");
        let cache = Mutex::new(None);

        fs::write(&path, "mode: rule").await?;
        let first = read_profile(&cache, &path).await?;
        assert!(Arc::ptr_eq(&first, &read_profile(&cache, &path).await?));

        fs::write(&path, "mode: global").await?;
        let edited = read_profile(&cache, &path).await?;
        assert_eq!(edited.get("mode").and_then(|mode| mode.as_str()), Some("global"));

        fs::remove_file(&path).await?;
        assert!(
            read_profile(&cache, &path).await.is_err(),
            "a removed file is not served"
        );
        fs::remove_dir_all(&root).await?;
        Ok(())
    }

    #[test]
    fn a_group_the_core_has_not_loaded_is_still_unsettled() {
        // The regression this pins. A provider-backed group is present but empty until its
        // provider loads, which on a cold start is exactly when restoring runs. Reconciling
        // produces no activation for it, so a restore that stopped after one re-check reported
        // success having left the group on the first entry of its `proxies:` list.
        let saved = vec![selected("provider-group", "saved")];
        let unloaded = proxies(vec![("provider-group", &[], None)]);

        assert!(
            reconcile_selected_nodes(&saved, Some(&unloaded), &unloaded, selected_group)
                .activations
                .is_empty(),
            "nothing can be activated while the group is empty"
        );
        assert_eq!(
            unsettled_selections(&saved, &unloaded, selected_group),
            vec![String::from("provider-group")],
            "so the restore must keep looking rather than call it done"
        );
    }

    #[test]
    fn a_group_the_core_is_already_on_is_settled() {
        let saved = vec![selected("Proxy", "Node A")];
        let loaded = proxies(vec![("Proxy", &["Node A", "Node B"], Some("Node A"))]);

        assert!(
            unsettled_selections(&saved, &loaded, selected_group).is_empty(),
            "a group already on its node needs nothing, even though it produces no activation"
        );
    }

    #[test]
    fn a_group_on_the_wrong_node_is_unsettled() {
        // Covers a `select` that failed transiently: the group is loaded, the node exists, and
        // the core is simply not on it. Retrying is the only thing that fixes that.
        let saved = vec![selected("Proxy", "Node A")];
        let wrong = proxies(vec![("Proxy", &["Node A", "Node B"], Some("Node B"))]);

        assert_eq!(
            unsettled_selections(&saved, &wrong, selected_group),
            vec![String::from("Proxy")]
        );
    }

    #[test]
    fn a_record_without_a_group_or_node_is_not_waited_on() {
        // A malformed record cannot be satisfied by waiting, and holding the settle loop open
        // for it would delay giving up on everything else.
        let malformed = vec![
            PrfSelected {
                name: Some("Proxy".into()),
                now: None,
            },
            PrfSelected {
                name: None,
                now: Some("Node A".into()),
            },
        ];

        assert!(unsettled_selections(&malformed, &proxies(vec![]), selected_group).is_empty());
    }

    #[test]
    fn a_group_missing_from_both_snapshots_is_dropped_from_the_records() {
        // This is the pruning a profile switch wants and a core start must not do: the record is
        // gone from the plan, and `persist_reconciled_selected` writes the plan back. Pinned here
        // because it is why `ActivationRequest` distinguishes these cases — the predicate is right, the question is
        // only who is entitled to act on it.
        let saved = vec![selected("provider-group", "saved")];
        let empty = proxies(vec![]);

        let plan = reconcile_selected_nodes(&saved, Some(&empty), &empty, selected_group);

        assert!(
            plan.selected.is_empty(),
            "a group absent from both looks invalid, so the record is dropped"
        );
        assert_eq!(plan.repaired_count, 1, "and dropping it counts as a repair");
    }

    #[test]
    fn a_group_missing_from_only_the_second_snapshot_is_kept() {
        // Absent once is not evidence: only a group that was already absent when the first
        // snapshot was taken is treated as gone.
        let saved = vec![selected("provider-group", "saved")];
        let had_it = proxies(vec![("provider-group", &["saved"], Some("saved"))]);
        let lost_it = proxies(vec![]);

        let plan = reconcile_selected_nodes(&saved, Some(&had_it), &lost_it, selected_group);

        assert_eq!(plan.selected, saved);
        assert_eq!(plan.repaired_count, 0);
    }

    #[test]
    fn replacement_releases_a_pending_first_pass_and_invalidates_its_generation() {
        let mut activation = SelectedActivation::default();
        let (first_pass, mut done) = oneshot::channel();
        activation.replace(Some(ActivationRequest::Restore(first_pass)));
        let generation = activation.generation;

        activation.replace(None);

        assert_ne!(activation.generation, generation);
        assert!(matches!(done.try_recv(), Err(oneshot::error::TryRecvError::Closed)));
    }

    #[test]
    fn keeps_valid_selection_and_activates_when_needed() {
        let saved = vec![selected("group", "saved")];
        let plan = reconcile_selected_nodes(
            &saved,
            None,
            &proxies(vec![("group", &["current", "saved"], Some("current"))]),
            selected_group,
        );

        assert_eq!(plan.selected, saved);
        assert_eq!(plan.activations, vec![("group".into(), "saved".into())]);
        assert_eq!(plan.repaired_count, 0);
    }

    #[test]
    fn replaces_missing_node_with_valid_current_node() {
        let snapshot = proxies(vec![("group", &["current"], Some("current"))]);
        let plan = reconcile_selected_nodes(
            &[selected("group", "renamed-node")],
            Some(&snapshot),
            &snapshot,
            selected_group,
        );

        assert_eq!(plan.selected, vec![selected("group", "current")]);
        assert!(plan.activations.is_empty());
        assert_eq!(plan.repaired_count, 1);
    }

    #[test]
    fn validates_membership_in_group_not_global_existence() {
        let snapshot = proxies(vec![
            ("group", &["current"], Some("current")),
            ("other-node", &[], None),
        ]);
        let plan = reconcile_selected_nodes(
            &[selected("group", "other-node")],
            Some(&snapshot),
            &snapshot,
            selected_group,
        );

        assert_eq!(plan.selected, vec![selected("group", "current")]);
        assert!(plan.activations.is_empty());
        assert_eq!(plan.repaired_count, 1);
    }

    #[test]
    fn does_not_activate_non_selectable_groups() {
        let snapshot = Proxies {
            proxies: HashMap::from([(
                "group".to_owned(),
                Proxy {
                    name: "group".to_owned(),
                    all: Some(vec!["current".to_owned(), "saved".to_owned()]),
                    now: Some("current".to_owned()),
                    proxy_type: ProxyType::Direct,
                    ..Proxy::default()
                },
            )]),
        };

        let plan = reconcile_selected_nodes(&[selected("group", "saved")], None, &snapshot, selected_group);

        assert_eq!(plan.selected, vec![selected("group", "current")]);
        assert!(plan.activations.is_empty());
        assert_eq!(plan.repaired_count, 1);
    }

    #[test]
    fn removes_selection_when_group_or_fallback_is_invalid() {
        let snapshot = proxies(vec![("group", &["valid"], Some("invalid-current"))]);
        let plan = reconcile_selected_nodes(
            &[
                selected("missing-group", "node"),
                selected("group", "missing-node"),
                PrfSelected::default(),
            ],
            Some(&snapshot),
            &snapshot,
            selected_group,
        );

        assert!(plan.selected.is_empty());
        assert!(plan.activations.is_empty());
        assert_eq!(plan.repaired_count, 3);
    }

    #[test]
    fn preserves_selection_until_missing_node_is_confirmed() {
        let saved = vec![selected("group", "saved")];
        let incomplete = proxies(vec![("group", &[], None)]);
        let complete = proxies(vec![("group", &["current"], Some("current"))]);

        let incomplete_plan = reconcile_selected_nodes(&saved, None, &incomplete, selected_group);
        let one_snapshot_plan = reconcile_selected_nodes(&saved, None, &complete, selected_group);

        assert_eq!(incomplete_plan.selected, saved);
        assert_eq!(incomplete_plan.repaired_count, 0);
        assert_eq!(one_snapshot_plan.selected, saved);
        assert_eq!(one_snapshot_plan.repaired_count, 0);
    }

    #[test]
    fn recovers_when_group_appears_in_second_snapshot() {
        let saved = vec![selected("group", "saved")];
        let incomplete = Proxies::default();
        let complete = proxies(vec![("group", &["current", "saved"], Some("current"))]);

        let plan = reconcile_selected_nodes(&saved, Some(&incomplete), &complete, selected_group);

        assert_eq!(plan.selected, saved);
        assert_eq!(plan.activations, vec![("group".into(), "saved".into())]);
        assert_eq!(plan.repaired_count, 0);
    }

    #[test]
    fn keeps_last_selection_for_duplicate_group_entries() {
        let saved = vec![selected("group", "old"), selected("group", "new")];
        let snapshot = proxies(vec![("group", &["old", "new"], Some("old"))]);

        let plan = reconcile_selected_nodes(&saved, None, &snapshot, selected_group);

        assert_eq!(plan.selected, vec![selected("group", "new")]);
        assert_eq!(plan.activations, vec![("group".into(), "new".into())]);
        assert_eq!(plan.repaired_count, 1);
    }

    #[test]
    fn activates_valid_nodes_before_confirming_invalid_records() {
        let saved = vec![selected("valid-group", "saved"), selected("stale-group", "missing")];
        let first_snapshot = proxies(vec![
            ("valid-group", &["current", "saved"], Some("current")),
            ("stale-group", &["fallback"], Some("fallback")),
        ]);

        assert!(selected_nodes_need_confirmation(
            &saved,
            &first_snapshot,
            selected_group
        ));
        let immediate_plan = reconcile_selected_nodes(&saved, None, &first_snapshot, selected_group);

        assert_eq!(immediate_plan.selected, saved);
        assert_eq!(immediate_plan.activations, vec![("valid-group".into(), "saved".into())]);
        assert_eq!(immediate_plan.repaired_count, 0);
    }

    #[test]
    fn skips_only_activations_that_already_succeeded() {
        let activations = vec![
            ("first-group".into(), "saved".into()),
            ("second-group".into(), "new".into()),
            ("first-group".into(), "replacement".into()),
        ];
        let completed = HashMap::from([("first-group".into(), "saved".into())]);

        assert_eq!(
            remaining_activations(&activations, &completed),
            vec![
                ("second-group".into(), "new".into()),
                ("first-group".into(), "replacement".into()),
            ]
        );
    }
}
