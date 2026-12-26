mod chain;
pub(crate) mod proxy_chain;

use self::chain::load_chain_item;
use crate::core::handle::Handle;
use crate::core::notify::NoticeStatus;
use crate::utils::dirs;
use crate::{
    config::{Config, IProfiles, IVerge, PrfItem, profiles::current_mapping},
    constants,
};
use anyhow::{Context as _, Result};
use parking_lot::Mutex;
use phoenix_config_render::dns_policy::{DnsOverrideState, ProfileDnsSettings, dns_override_source};
use phoenix_config_render::{ChainItem, RenderChain, RenderProfile, RenderSettings, RenderedConfig, ResultLog, render};
use serde_yaml_ng::Mapping;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tokio::fs;
use tristr::alias::String;

struct ConfigValues {
    render: RenderSettings,
    dns_settings: ProfileDnsSettings,
}

async fn load_optional_item(item: Option<&PrfItem>) -> Option<Arc<ChainItem>> {
    load_chain_item(item?).await
}

async fn get_config_values(profile_uid: &str) -> ConfigValues {
    let clash = Config::clash().await;
    let clash_arc = clash.latest_arc();
    let clash_config = clash_arc.0.clone();
    drop(clash_arc);
    drop(clash);

    let verge = Config::verge().await;

    let verge_arc = verge.latest_arc();
    let IVerge {
        ref enable_tun_mode,
        ref enable_builtin_enhanced,
        ref verge_socks_enabled,
        ref verge_http_enabled,
        ref enable_external_controller,
        ref enable_speed_test,
        ref direct_apps,
        ..
    } = **verge_arc;
    let enable_external_controller = enable_external_controller.unwrap_or(false);
    let speed_test = if enable_speed_test.unwrap_or(false) {
        crate::feat::speed_test::listener()
    } else {
        None
    };
    let enable_traffic_history = verge_arc.enable_traffic_history.unwrap_or(false);
    let dns_settings = verge_arc.dns_settings_for(profile_uid);
    let direct_apps = direct_apps.iter().flatten().map(ToString::to_string).collect();

    let (enable_tun, enable_builtin, socks_enabled, http_enabled) = (
        enable_tun_mode.unwrap_or(false),
        enable_builtin_enhanced.unwrap_or(true),
        verge_socks_enabled.unwrap_or(false),
        verge_http_enabled.unwrap_or(false),
    );

    #[cfg(not(target_os = "windows"))]
    let redir_enabled = verge_arc.verge_redir_enabled.unwrap_or(false);

    #[cfg(target_os = "linux")]
    let tproxy_enabled = verge_arc.verge_tproxy_enabled.unwrap_or(false);

    drop(verge_arc);
    drop(verge);

    ConfigValues {
        render: RenderSettings {
            clash_config,
            enable_tun,
            enable_builtin,
            enable_traffic_history,
            socks_enabled,
            http_enabled,
            enable_external_controller,
            speed_test,
            direct_apps,
            ad_block: Default::default(),
            #[cfg(not(target_os = "windows"))]
            redir_enabled,
            #[cfg(target_os = "linux")]
            tproxy_enabled,
        },
        dns_settings,
    }
}

/// A switched-off global extension is left out wherever the chain names it: a profile without
/// its own extension refers to the global one.
fn chain_item<'a>(profiles: &'a IProfiles, verge: &IVerge, uid: &str) -> Option<&'a PrfItem> {
    profiles.get_item(uid).ok().filter(|_| verge.applies_extension(uid))
}

async fn collect_profile_items(profiles: &IProfiles, verge: &IVerge) -> Result<RenderProfile> {
    let current_profile_uid = match profiles.current.clone() {
        Some(uid) => uid,
        None => return Ok(RenderProfile::default()),
    };

    let current = current_mapping(profiles)
        .await
        .with_context(|| format!("failed to read current profile \"{current_profile_uid}\""))?;

    let current_item = match profiles.get_item(&current_profile_uid) {
        Ok(item) => item,
        Err(err) => {
            return Err(err).with_context(|| format!("failed to get current profile \"{current_profile_uid}\""));
        }
    };

    let [merge_uid, script_uid, rules_uid, proxies_uid, groups_uid] = current_item.chain_refs();

    let name = current_item.name.clone().unwrap_or_default();

    let (merge_item, script_item, rules_item, proxies_item, groups_item, global_merge, global_script) = tokio::join!(
        load_optional_item(chain_item(profiles, verge, merge_uid)),
        load_optional_item(chain_item(profiles, verge, script_uid)),
        load_optional_item(chain_item(profiles, verge, rules_uid)),
        load_optional_item(chain_item(profiles, verge, proxies_uid)),
        load_optional_item(chain_item(profiles, verge, groups_uid)),
        load_optional_item(chain_item(profiles, verge, "Merge")),
        load_optional_item(chain_item(profiles, verge, "Script")),
    );

    Ok(RenderProfile::new(
        current,
        name,
        RenderChain {
            merge_item,
            script_item,
            rules_item,
            proxies_item,
            groups_item,
            global_merge,
            global_script,
        },
    ))
}

/// Tells the user once about a set of extension keys that had no effect.
struct KeysNotice {
    status: NoticeStatus,
    state: Mutex<KeysNoticeState>,
}

struct KeysNoticeState {
    pending: Option<String>,
    last: Vec<String>,
}

static DISCARDED_KEYS_NOTICE: KeysNotice = KeysNotice::new(NoticeStatus::EnhanceDiscardedKeys);
static RETIRED_KEYS_NOTICE: KeysNotice = KeysNotice::new(NoticeStatus::EnhanceRetiredKeys);

impl KeysNotice {
    const fn new(status: NoticeStatus) -> Self {
        Self {
            status,
            state: Mutex::new(KeysNoticeState {
                pending: None,
                last: Vec::new(),
            }),
        }
    }

    fn take(&self) -> Option<String> {
        self.state.lock().pending.take()
    }

    /// One notice per distinct set, so regenerations with unchanged extensions stay quiet.
    fn report(&self, keys: Vec<String>) {
        let mut notice = self.state.lock();
        if notice.last == keys {
            return;
        }
        let should_notify = !keys.is_empty();
        if should_notify {
            notice.pending = Some(keys.join(", ").into());
        }
        notice.last = keys;
        drop(notice);

        if should_notify {
            Handle::notice(self.status, "");
        }
    }
}

pub(crate) fn take_discarded_keys_notice() -> Option<std::string::String> {
    DISCARDED_KEYS_NOTICE.take().map(Into::into)
}

pub(crate) fn take_retired_keys_notice() -> Option<std::string::String> {
    RETIRED_KEYS_NOTICE.take().map(Into::into)
}

async fn read_dns_settings(enabled: bool) -> Option<Mapping> {
    if !enabled {
        return None;
    }

    let dns_path = dirs::app_home_dir().ok()?.join(constants::files::DNS_CONFIG);
    if !dns_path.exists() {
        return None;
    }
    let yaml = fs::read_to_string(&dns_path).await.ok()?;
    serde_yaml_ng::from_str(&yaml).ok()
}

/// Returns the enhanced profile, its original keys, script logs, and DNS override decision.
pub async fn render_runtime_config(
    profiles: &IProfiles,
) -> Result<(Mapping, HashSet<String>, HashMap<String, ResultLog>, DnsOverrideState)> {
    let profile_uid = profiles.current.as_deref().unwrap_or_default();
    let mut settings = get_config_values(profile_uid).await;
    if let Ok(item) = profiles.get_item(profile_uid) {
        settings.render.ad_block = crate::feat::ad_block::render_settings(&item.ad_block).await;
    }
    let verge = Config::verge().await.latest_arc();
    let profile = collect_profile_items(profiles, &verge).await?;
    let dns_override = DnsOverrideState::new(
        profile_uid,
        dns_override_source(profile_uid, &profile.config)?,
        settings.dns_settings,
    );
    let dns_config = read_dns_settings(dns_override.enabled()).await;
    let RenderedConfig {
        mut config,
        exists_keys,
        logs,
        discarded_keys,
        retired_keys,
    } = render(profile, settings.render, dns_config, phoenix_profile_script::execute).await;
    if let Ok(item) = profiles.get_item(profile_uid) {
        proxy_chain::apply(&mut config, item);
    }
    DISCARDED_KEYS_NOTICE.report(discarded_keys);
    RETIRED_KEYS_NOTICE.report(retired_keys);

    Ok((config, exists_keys, logs, dns_override))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_switched_off_global_extension_reaches_no_part_of_the_render_input() -> Result<()> {
        let profiles: IProfiles = serde_yaml_ng::from_str(
            "items: [{uid: Merge, type: merge, file: Merge.yaml}, {uid: Script, type: script, file: Script.js}, \
             {uid: own, type: merge, file: own.yaml}]",
        )?;
        let off = IVerge {
            enable_global_merge: Some(false),
            enable_global_script: Some(false),
            ..IVerge::default()
        };
        for uid in ["Merge", "Script"] {
            assert!(chain_item(&profiles, &IVerge::default(), uid).is_some());
            assert!(load_optional_item(chain_item(&profiles, &off, uid)).await.is_none());
        }
        assert!(chain_item(&profiles, &off, "own").is_some());

        let merge_only = IVerge {
            enable_global_merge: Some(false),
            ..IVerge::default()
        };
        assert!(chain_item(&profiles, &merge_only, "Merge").is_none());
        assert!(chain_item(&profiles, &merge_only, "Script").is_some());
        Ok(())
    }
}
