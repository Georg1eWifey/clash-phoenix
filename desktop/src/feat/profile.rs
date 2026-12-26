use super::{
    Failure, FeatResult,
    error::WithCode as _,
    proxy_chain::{self, ChainAction},
    validation_notice::{ValidationNoticeTarget, handle_validation_notice},
};
use crate::{
    config::{
        Config, PrfItem, PrfOption, build_profile, build_remote_profile,
        profiles::{
            self, PROFILE_WRITE_LOCK, append_profile, cleanup_profile_files, patch_profile_item,
            save_committed_profiles, save_profiles,
        },
    },
    core::{
        CoreManager,
        handle::Handle,
        notify::{Refresh, announce},
        timer::Timer,
        tray::Tray,
    },
    process::AsyncHandler,
    utils::help,
};
use anyhow::Result;
use phoenix_logging::{Type, logging, logging_error};
use phoenix_mihomo::models::{Proxy, ProxyType, Rule};
use phoenix_mihomo::proxy_view::parent_selector;
use std::collections::{HashMap, HashSet};
use tristr::alias::String;

fn profile_import_error(error: &anyhow::Error) -> std::string::String {
    if let Some(cause) = error.chain().find(|cause| cause.to_string().contains("TLS 1.0/1.1")) {
        return cause.to_string();
    }

    // The error code already names the operation in the user's language.
    format!("{error:#}")
}

pub(super) fn node_import_error(error: anyhow::Error) -> Failure {
    use phoenix_config_render::ImportError;
    use phoenix_profile::subscription::share_links::InvalidShareLinks;
    if let Some(InvalidShareLinks { line }) = error.downcast_ref() {
        let line = line.map_or_default(|line| line.to_string());
        return Failure::coded("PROFILE_INVALID_LINKS", line);
    }
    let code = match error.downcast_ref::<ImportError>() {
        Some(ImportError::NameConflict) => "PROFILE_NAME_CONFLICT",
        Some(ImportError::NoRules) => "PROFILE_NO_RULES",
        Some(ImportError::NoNodes) => "PROFILE_NO_NODES",
        _ => "PROFILE_SAVE_FAILED",
    };
    Failure::coded(code, format_args!("{error:#}"))
}

#[tracing::instrument(skip_all, level = "info", fields(url = %help::mask_url(url), uid = tracing::field::Empty))]
pub async fn import_profile(url: &str, option: Option<&PrfOption>) -> FeatResult {
    const CODE: &str = "PROFILE_IMPORT_FAILED";
    let mut item = build_remote_profile(url, None, None, option).await.map_err(|error| {
        logging!(error, Type::Cmd, "[导入订阅] 下载失败: {error:#}");
        Failure::coded(CODE, profile_import_error(&error))
    })?;

    append_profile(&mut item)
        .await
        .inspect_err(|error| logging!(error, Type::Cmd, "[导入订阅] 保存配置失败: {error:#}"))
        .with_code(CODE)?;
    save_committed_profiles()
        .await
        .inspect_err(|error| logging!(error, Type::Cmd, "[导入订阅] 保存配置文件失败: {error:#}"))
        .with_code(CODE)?;
    logging_error!(Type::Timer, Timer::global().refresh().await);

    if let Some(uid) = &item.uid {
        tracing::Span::current().record("uid", tracing::field::display(uid));
        Handle::notify_profile_changed(uid);
    }

    Ok(())
}

/// Creates a profile from a file, a subscription, or `node_links` with the rules of another profile.
pub async fn create_profile(
    item: &PrfItem,
    file_data: Option<std::string::String>,
    node_links: Option<std::string::String>,
    rules_from: Option<std::string::String>,
) -> FeatResult {
    let profile = build_profile(item, file_data.map(String::from))
        .await
        .map_err(|error| Failure::coded("PROFILE_CREATE_FAILED", profile_import_error(&error)))?;
    profiles::create_profile(profile, node_links, rules_from)
        .await
        .map_err(node_import_error)?;
    logging_error!(Type::Timer, Timer::global().refresh().await);
    Ok(())
}

pub async fn reorder_profile(active_uid: &str, over_uid: &str) -> FeatResult {
    profiles::reorder_profiles(active_uid, over_uid)
        .await
        .inspect(|()| logging!(info, Type::Cmd, "重新排序配置文件: {active_uid} -> {over_uid}"))
        .inspect_err(|error| {
            logging!(
                error,
                Type::Cmd,
                "重新排序配置文件失败: {active_uid} -> {over_uid}: {error:#}"
            )
        })
        .with_code("PROFILE_REORDER_FAILED")
}

/// Downloads a subscription because the user asked for it.
pub async fn refresh_profile(uid: &str, option: Option<&PrfOption>) -> FeatResult {
    super::update_profile(uid, option, true)
        .await
        .inspect_err(|error| logging!(error, Type::Cmd, "update profile failed: {error:#}"))
        .with_code("PROFILE_UPDATE_FAILED")
}

/// Downloads several subscriptions, a few at a time, and returns those that failed.
pub async fn refresh_profiles(uids: Vec<std::string::String>) -> Vec<(std::string::String, Failure)> {
    use futures::StreamExt as _;
    const AT_ONCE: usize = 8;
    futures::stream::iter(uids)
        .map(|uid| async move {
            let result = refresh_profile(&uid, None).await;
            result.err().map(|failure| (uid, failure))
        })
        .buffer_unordered(AT_ONCE)
        .filter_map(std::future::ready)
        .collect()
        .await
}

pub async fn delete_profile(uid: &str) -> FeatResult {
    const CODE: &str = "PROFILE_DELETE_FAILED";
    let uid = String::from(uid);
    let profile_write_guard = PROFILE_WRITE_LOCK.lock().await;

    let result = Config::profiles()
        .await
        .with_data_modify::<_, _, _, anyhow::Error>(|mut candidate| async move {
            let original = candidate.clone();
            let plan = candidate.plan_delete_item(&uid)?;
            let should_update = plan.deleting_current;
            let guard = if should_update {
                match CoreManager::global()
                    .update_config_forced_with_profiles(&candidate, &original, &[])
                    .await?
                {
                    Ok(guard) => Some(guard),
                    Err(outcome) => return Ok((original, Err(outcome))),
                }
            } else {
                save_profiles(&candidate).await?;
                None
            };
            let current = candidate.current.clone();
            cleanup_profile_files(plan.files).await;
            Ok((candidate, Ok((should_update, current, guard))))
        })
        .await
        .with_code(CODE)?;
    let (should_update, current, config_update_guard) = result.map_err(|outcome| {
        handle_validation_notice(&outcome, ValidationNoticeTarget::Runtime, "运行时配置");
        Failure::coded(CODE, outcome)
    })?;
    if should_update {
        profiles::activate_selected_nodes();
    }
    drop(config_update_guard);
    drop(profile_write_guard);

    if let Err(error) = Tray::global().update_tooltip().await {
        logging!(warn, Type::Cmd, "异步更新托盘提示失败: {error:#}");
    }
    if let Err(error) = Tray::global().update_menu().await {
        logging!(warn, Type::Cmd, "异步更新托盘菜单失败: {error:#}");
    }
    if should_update {
        announce(Refresh::Clash);
        if let Some(current) = &current {
            Handle::notify_profile_changed(current);
        }
    }
    logging_error!(Type::Timer, Timer::global().refresh().await);
    Ok(())
}

pub async fn patch_profile(uid: String, patch: &PrfItem) -> FeatResult {
    let profiles = Config::profiles().await;
    let should_refresh_timer = profiles.latest_arc().patch_changes_timer(&uid, patch);

    patch_profile_item(&uid, patch)
        .await
        .with_code("PROFILE_UPDATE_FAILED")?;

    if patch.selected.is_some() {
        // Prevent an in-flight restore from overwriting a newer UI or chain selection.
        profiles::supersede_selected_activation();
    }

    if should_refresh_timer {
        AsyncHandler::spawn(move || async move {
            logging!(info, Type::Timer, "Timer update settings changed, refreshing timer...");
            if let Err(error) = Timer::global().refresh().await {
                logging!(error, Type::Timer, "Failed to refresh timer: {error:#}");
            } else {
                Handle::notify_timer_updated(&uid);
            }
        });
    }

    Ok(())
}

/// Whether rule traffic passes through `group_name`, following each group's current selection.
fn rules_reach(groups: &[Proxy], rules: &[Rule], group_name: &str) -> bool {
    let by_name: HashMap<&str, &Proxy> = groups.iter().map(|group| (group.name.as_str(), group)).collect();
    let mut seen = HashSet::new();
    rules.iter().any(|rule| {
        let mut hop = by_name.get(rule.proxy.as_str()).copied();
        while let Some(group) = hop.filter(|group| seen.insert(group.name.as_str())) {
            if group.name == group_name {
                return true;
            }
            hop = group.now.as_deref().and_then(|now| by_name.get(now).copied());
        }
        false
    })
}

/// A pick in a group no rule reaches only carries traffic once the first `select` group listing that group
/// points at it. Returns that `select` group, whose connections are then stale.
async fn selector_to_follow(group_name: &str) -> Option<std::string::String> {
    if !Config::verge()
        .await
        .data_arc()
        .auto_switch_selector_group
        .unwrap_or(true)
    {
        return None;
    }
    if Config::clash()
        .await
        .data_arc()
        .get_mode()
        .is_some_and(|mode| mode != "rule")
    {
        return None;
    }
    let selector = {
        let runtime = Config::runtime().await.latest_arc();
        parent_selector(runtime.config.as_ref()?, group_name)?.to_owned()
    };

    let mihomo = Handle::mihomo();
    let groups = mihomo.get_groups().await.ok()?.proxies;
    let current = groups.iter().find(|group| group.name == selector)?;
    // The runtime config can lag the core, which alone knows what this group is now.
    if current.proxy_type != ProxyType::Selector {
        return None;
    }
    if current.now.as_deref() == Some(group_name)
        || rules_reach(&groups, &mihomo.get_rules().await.ok()?.rules, group_name)
    {
        return None;
    }
    Some(selector)
}

#[derive(Default)]
pub(super) struct ProxySwitch {
    pub reloaded: bool,
    pub stale_proxies: Vec<(std::string::String, std::string::String)>,
    pub deleted: Vec<String>,
}

async fn apply_proxy_selection(
    group_name: &str,
    proxy_name: &str,
    unfix: bool,
    parent: Option<&str>,
) -> Result<ProxySwitch> {
    if let Some((uid, action)) = proxy_chain::chain_selection(group_name, proxy_name, unfix).await {
        return proxy_chain::apply_proxy_chain(&uid, &[group_name.into()], action, parent).await;
    }
    let mihomo = Handle::mihomo();
    let mut change = ProxySwitch::default();
    if Config::verge().await.data_arc().auto_close_connection.unwrap_or(false) {
        match mihomo.get_proxy_by_name(group_name).await {
            Ok(group) => {
                if let Some(now) = group.now.filter(|name| !name.is_empty()) {
                    change.stale_proxies.push((group_name.to_owned(), now));
                }
            }
            Err(err) => logging!(
                warn,
                Type::Core,
                "Failed to read previous proxy selection for {group_name}: {err}"
            ),
        }
    }
    if unfix {
        mihomo.unfixed_proxy(group_name).await?;
    } else {
        mihomo.select_node_for_group(group_name, proxy_name).await?;
    }

    let save_result = if unfix {
        profiles::forget_selected_node(group_name).await
    } else {
        profiles::record_selected_node(group_name, proxy_name).await
    };
    // The core selection is already applied; persistence failure must not report it as failed.
    if let Err(error) = save_result {
        logging!(
            warn,
            Type::Config,
            "Failed to persist proxy selection for {group_name}: {error:#}"
        );
    }
    Ok(change)
}

pub async fn switch_proxy_node(group_name: &str, proxy_name: &str, unfix: bool) -> Result<()> {
    let write = PROFILE_WRITE_LOCK.lock().await;
    let parent = if unfix {
        None
    } else {
        selector_to_follow(group_name).await
    };
    let mut change = apply_proxy_selection(group_name, proxy_name, unfix, parent.as_deref()).await?;
    // A chain reload includes its parent in the same profile transaction.
    if !change.reloaded
        && let Some(selector) = parent
    {
        match apply_proxy_selection(&selector, group_name, false, None).await {
            Ok(followed) => {
                change.reloaded = followed.reloaded;
                change.stale_proxies.extend(followed.stale_proxies);
            }
            Err(err) => logging!(warn, Type::Core, "Failed to point {selector} at {group_name}: {err:#}"),
        }
    }
    drop(write);
    finish_proxy_switch(change.stale_proxies, change.reloaded).await;
    Ok(())
}

pub async fn set_proxy_chain(uid: &str, groups: &[String], action: ChainAction) -> Result<Vec<String>> {
    let write = PROFILE_WRITE_LOCK.lock().await;
    let parent = match (&action, groups) {
        (ChainAction::Connect(_), [group]) => selector_to_follow(group).await,
        _ => None,
    };
    let change = proxy_chain::apply_proxy_chain(uid, groups, action, parent.as_deref()).await?;
    drop(write);
    let deleted = change.deleted;
    finish_proxy_switch(change.stale_proxies, change.reloaded).await;
    Ok(deleted)
}

async fn finish_proxy_switch(stale_proxies: Vec<(std::string::String, std::string::String)>, reloaded: bool) {
    if !reloaded {
        announce(Refresh::Proxies);
    }
    if !stale_proxies.is_empty() && Config::verge().await.data_arc().auto_close_connection.unwrap_or(false) {
        let mihomo = Handle::mihomo();
        AsyncHandler::spawn(move || async move {
            let connections = match mihomo.get_connections().await {
                Ok(connections) => connections,
                Err(err) => {
                    logging!(
                        warn,
                        Type::Core,
                        "Failed to read connections after switching proxy: {err}"
                    );
                    return;
                }
            };
            futures::future::join_all(
                connections
                    .connections
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|connection| {
                        stale_proxies
                            .iter()
                            .any(|(group, node)| connection.chains.contains(group) && connection.chains.contains(node))
                    })
                    .map(|connection| async move {
                        if let Err(err) = mihomo.close_connection(&connection.id).await {
                            logging!(
                                warn,
                                Type::Core,
                                "Failed to close connection {} after switching proxy: {err}",
                                connection.id
                            );
                        }
                    }),
            )
            .await;
        });
    }
    if !reloaded && let Err(err) = Tray::global().update_menu().await {
        logging!(
            warn,
            Type::Tray,
            "Failed to refresh tray after switching proxy: {err:#}"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_reach_the_groups_on_their_current_path() -> Result<()> {
        let groups: Vec<Proxy> = serde_yaml_ng::from_str(
            "
- { name: Proxy, type: Selector, now: Auto }
- { name: Auto, type: URLTest, now: Node }
- { name: Spare, type: Selector, now: Node }
",
        )?;
        let rules: Vec<Rule> = serde_yaml_ng::from_str("[{ proxy: DIRECT }, { proxy: Proxy }]")?;

        assert!(rules_reach(&groups, &rules, "Auto"));
        assert!(!rules_reach(&groups, &rules, "Spare"));
        Ok(())
    }
}
