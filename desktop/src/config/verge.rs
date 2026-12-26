use crate::config::Config;
use crate::{
    config::{DEFAULT_PAC, deserialize_encrypted, patch_opt_field, serialize_encrypted},
    constants::network,
    utils::{dirs, help},
};
use anyhow::Result;
use log::LevelFilter;
use phoenix_logging::{Type, logging};
use serde::{Deserialize, Deserializer, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use tristr::alias::String;

/// ### `verge.yaml` schema
#[derive(Default, Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct IVerge {
    /// silent | error | warn | info | debug | trace
    pub app_log_level: Option<String>,

    /// Maximum app log size in KiB.
    pub app_log_max_size: Option<u64>,

    pub app_log_max_count: Option<usize>,
    pub language: Option<String>,

    /// `system`, a built-in scheme id (`light`, `dark`, `moon`, ...), or `custom:<id>`
    pub theme_mode: Option<String>,
    pub tray_event: Option<String>,
    pub env_type: Option<String>,
    pub start_page: Option<String>,
    /// What a click on the sidebar logo does: `search` (default), `theme`, `home`, `settings` or `none`
    pub logo_action: Option<String>,
    pub startup_script: Option<String>,

    pub traffic_graph: Option<bool>,
    pub enable_traffic_history: Option<bool>,

    /// show memory info (only for Mihomo)
    pub enable_memory_usage: Option<bool>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub enable_group_icon: Option<bool>,

    pub pause_render_traffic_stats_on_blur: Option<bool>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub common_tray_icon: Option<bool>,

    #[cfg(target_os = "macos")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tray_icon: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub menu_icon: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub menu_order: Option<Vec<String>>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub proxy_group_tools_position: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub notice_position: Option<String>,

    pub collapse_navbar: Option<bool>,

    pub sysproxy_tray_icon: Option<bool>,

    pub tun_tray_icon: Option<bool>,

    pub enable_tun_mode: Option<bool>,

    /// Program names or full paths that never use the proxy.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direct_apps: Option<Vec<String>>,

    pub enable_auto_launch: Option<bool>,

    pub enable_silent_start: Option<bool>,

    pub enable_system_proxy: Option<bool>,

    #[serde(deserialize_with = "readable_network_rules", skip_serializing_if = "Option::is_none")]
    pub network_rules: Option<Vec<NetworkRule>>,
    #[serde(deserialize_with = "readable_pause", skip_serializing_if = "Option::is_none")]
    pub network_paused: Option<NetworkPause>,

    /// Leaves the system proxy off at launch, whatever it was when the app quit.
    pub start_without_system_proxy: Option<bool>,

    pub enable_proxy_guard: Option<bool>,

    pub enable_bypass_check: Option<bool>,

    /// Initial DNS override preference for profiles without a saved setting.
    pub enable_dns_settings: Option<bool>,

    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub profile_dns_settings: std::collections::BTreeMap<String, super::dns::ProfileDnsSettings>,

    pub use_default_bypass: Option<bool>,
    pub system_proxy_bypass: Option<String>,

    pub proxy_guard_duration: Option<u64>,

    pub proxy_auto_config: Option<bool>,
    pub pac_file_content: Option<String>,
    pub proxy_host: Option<String>,

    pub theme_setting: Option<IVergeTheme>,
    pub web_ui_list: Option<Vec<String>>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub clash_core: Option<String>,

    /// format: {func},{key}
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hotkeys: Option<Vec<String>>,

    pub enable_global_hotkey: Option<bool>,

    /// Whether a used hotkey shows a system notification. Missing means yes.
    pub enable_hotkey_notification: Option<bool>,

    pub home_cards: Option<serde_json::Value>,

    /// Unset means on.
    pub enable_global_merge: Option<bool>,
    pub enable_global_script: Option<bool>,

    /// Where local backups are kept on this device. Empty means the default folder.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backup_dir: Option<String>,

    pub auto_close_connection: Option<bool>,

    pub auto_switch_selector_group: Option<bool>,

    pub auto_check_update: Option<bool>,
    pub default_latency_test: Option<String>,

    pub default_latency_timeout: Option<i16>,

    /// How many nodes a latency check of a whole group tests at once.
    pub latency_concurrency: Option<u16>,

    /// Adds a private listener to the core that downloads through one chosen node.
    pub enable_speed_test: Option<bool>,
    pub speed_test_url: Option<String>,

    pub enable_auto_delay_detection: Option<bool>,

    /// 自动检测当前节点延迟的间隔（分钟）
    pub auto_delay_detection_interval_minutes: Option<u64>,

    pub enable_builtin_enhanced: Option<bool>,

    pub proxy_layout_column: Option<u8>,

    pub test_list: Option<Vec<IVergeTestItem>>,

    /// 0: 不清理; 1: 1天；2: 7天; 3: 30天; 4: 90天
    pub auto_log_clean: Option<i32>,

    pub enable_auto_backup_schedule: Option<bool>,

    /// Automatic backup interval in hours
    pub auto_backup_interval_hours: Option<u64>,

    pub auto_backup_on_change: Option<bool>,

    /// verge 的各种 port 用于覆盖 clash 的各种 port
    #[cfg(not(target_os = "windows"))]
    pub verge_redir_port: Option<u16>,

    #[cfg(not(target_os = "windows"))]
    pub verge_redir_enabled: Option<bool>,

    #[cfg(target_os = "linux")]
    pub verge_tproxy_port: Option<u16>,

    #[cfg(target_os = "linux")]
    pub verge_tproxy_enabled: Option<bool>,

    pub verge_mixed_port: Option<u16>,

    pub verge_socks_port: Option<u16>,

    pub verge_socks_enabled: Option<bool>,

    pub verge_port: Option<u16>,

    pub verge_http_enabled: Option<bool>,

    #[serde(
        serialize_with = "serialize_encrypted",
        deserialize_with = "deserialize_encrypted",
        skip_serializing_if = "Option::is_none",
        default
    )]
    pub webdav_url: Option<String>,

    #[serde(
        serialize_with = "serialize_encrypted",
        deserialize_with = "deserialize_encrypted",
        skip_serializing_if = "Option::is_none",
        default
    )]
    pub webdav_username: Option<String>,

    #[serde(
        serialize_with = "serialize_encrypted",
        deserialize_with = "deserialize_encrypted",
        skip_serializing_if = "Option::is_none",
        default
    )]
    pub webdav_password: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub webdav_accept_invalid_certs: Option<bool>,

    #[cfg(target_os = "macos")]
    pub enable_tray_speed: Option<bool>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub tray_proxy_groups_display_mode: Option<String>,
    pub tray_inline_outbound_modes: Option<bool>,

    pub enable_auto_light_weight_mode: Option<bool>,

    /// 自动进入轻量模式的延迟（分钟）
    pub auto_light_weight_minutes: Option<u64>,

    pub enable_hover_jump_navigator: Option<bool>,

    /// 代理页面自动滚动延迟（毫秒）
    pub hover_jump_navigator_delay: Option<u64>,

    pub enable_external_controller: Option<bool>,
}

#[derive(Default, Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct IVergeTestItem {
    pub uid: Option<String>,
    pub name: Option<String>,
    pub icon: Option<String>,
    pub url: Option<String>,
}

/// Saved colour scheme palette.
///
/// `colors` holds ten packed `0xRRGGBB` entries in order:
/// `[base, surface, primary, secondary, text, muted_text, info, warning, error, success]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColorScheme {
    pub id: std::string::String,
    pub name: std::string::String,
    pub dark: bool,
    pub colors: [u32; 10],
}

impl ColorScheme {
    /// Starts the id of every saved scheme, so none can stand in for a built-in one.
    pub const ID_PREFIX: &'static str = "custom:";
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct NetworkRule {
    pub network: std::string::String,
    #[serde(flatten)]
    pub action: NetworkAction,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "lowercase")]
pub enum NetworkAction {
    Pause,
    Profile { uid: std::string::String },
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub struct NetworkPause {
    pub system_proxy: bool,
    pub tun: bool,
}

fn readable_network_rules<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Vec<NetworkRule>>, D::Error> {
    use serde_yaml_ng::Value;
    let Value::Sequence(entries) = Value::deserialize(deserializer)? else {
        return Ok(None);
    };
    Ok(Some(
        entries
            .into_iter()
            .filter_map(|entry| serde_yaml_ng::from_value::<NetworkRule>(entry).ok())
            .filter(|rule| {
                !rule.network.trim().is_empty()
                    && !matches!(&rule.action, NetworkAction::Profile { uid } if uid.trim().is_empty())
            })
            .collect(),
    ))
}

fn readable_pause<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<NetworkPause>, D::Error> {
    let value = serde_yaml_ng::Value::deserialize(deserializer)?;
    Ok(serde_yaml_ng::from_value::<NetworkPause>(value)
        .ok()
        .filter(|p| p.system_proxy || p.tun))
}

/// An unreadable settings file is replaced by the defaults, so skip a bad scheme instead of failing.
fn readable_schemes<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<ColorScheme>, D::Error> {
    use serde_yaml_ng::Value;
    let Value::Sequence(entries) = Value::deserialize(deserializer)? else {
        return Ok(Vec::new());
    };
    let total = entries.len();
    let schemes: Vec<ColorScheme> = entries
        .into_iter()
        .filter_map(|entry| serde_yaml_ng::from_value(entry).ok())
        .filter(|scheme: &ColorScheme| scheme.id.starts_with(ColorScheme::ID_PREFIX))
        .collect();
    if schemes.len() < total {
        logging!(
            warn,
            Type::Config,
            "ignored {} unreadable color schemes",
            total - schemes.len()
        );
    }
    Ok(schemes)
}

#[derive(Default, Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct IVergeTheme {
    pub primary_color: Option<String>,
    pub secondary_color: Option<String>,
    pub primary_text: Option<String>,
    pub secondary_text: Option<String>,
    pub info_color: Option<String>,
    pub error_color: Option<String>,
    pub warning_color: Option<String>,
    pub success_color: Option<String>,
    pub font_family: Option<String>,
    pub css_injection: Option<String>,
    #[serde(deserialize_with = "readable_schemes", skip_serializing_if = "Vec::is_empty")]
    pub custom_schemes: Vec<ColorScheme>,
}

/// Set when startup replaced a selected core that is no longer installed.
static PENDING_CORE_FALLBACK_NOTICE: AtomicBool = AtomicBool::new(false);

pub(crate) fn take_core_fallback_notice() -> bool {
    PENDING_CORE_FALLBACK_NOTICE.swap(false, Ordering::Relaxed)
}

impl IVerge {
    pub const VALID_CLASH_CORES: &'static [&'static str] = &["verge-mihomo", "verge-mihomo-alpha"];
    /// The only core shipped with the app; the others are downloaded on demand.
    pub const BUNDLED_CLASH_CORE: &'static str = "verge-mihomo";

    pub async fn validate_and_fix_config() -> Result<()> {
        let config_path = dirs::verge_path()?;
        let mut config = match help::read_yaml::<Self>(&config_path).await {
            Ok(config) => config,
            Err(_) => Self::template(),
        };

        let mut needs_fix = false;

        if let Some(ref core) = config.clash_core {
            let core_str = core.trim();
            if core_str.is_empty() || !Self::VALID_CLASH_CORES.contains(&core_str) {
                logging!(
                    warn,
                    Type::Config,
                    "启动时发现无效的clash_core配置: '{}', 将自动修正为 'verge-mihomo'",
                    core
                );
                config.clash_core = Some("verge-mihomo".into());
                needs_fix = true;
            } else if core_str != Self::BUNDLED_CLASH_CORE
                && !dirs::clash_core_path(core_str).is_ok_and(|path| path.is_file())
                && dirs::adopt_legacy_core(core_str).is_err()
            {
                logging!(
                    warn,
                    Type::Config,
                    "clash core {core} is not installed, falling back to {}",
                    Self::BUNDLED_CLASH_CORE
                );
                config.clash_core = Some(Self::BUNDLED_CLASH_CORE.into());
                needs_fix = true;
                PENDING_CORE_FALLBACK_NOTICE.store(true, Ordering::Relaxed);
            }
        } else {
            logging!(
                info,
                Type::Config,
                "启动时发现未配置clash_core, 将设置为默认值 'verge-mihomo'"
            );
            config.clash_core = Some("verge-mihomo".into());
            needs_fix = true;
        }

        if needs_fix {
            logging!(debug, Type::Config, "正在保存修正后的配置文件...");
            help::save_yaml(&config_path, &config, Some("# Clash Phoenix Config")).await?;
            logging!(info, Type::Config, "配置文件修正完成，需要重新加载配置");

            Self::reload_config_after_fix(config).await;
        } else {
            logging!(debug, Type::Config, "clash_core配置验证通过: {:?}", config.clash_core);
        }

        Ok(())
    }

    async fn reload_config_after_fix(updated_config: Self) {
        logging!(
            info,
            Type::Config,
            "内存配置已强制更新，新的clash_core: {:?}",
            &updated_config.clash_core
        );

        let config_draft = Config::verge().await;
        config_draft.replace_draft(updated_config);
        config_draft.apply();
    }

    pub fn get_valid_clash_core(&self) -> String {
        self.clash_core.clone().unwrap_or_else(|| "verge-mihomo".into())
    }

    pub async fn new() -> Self {
        match dirs::verge_path() {
            Ok(path) => match help::read_yaml::<Self>(&path).await {
                Ok(mut config) => {
                    if let Some(start_page) = config.start_page.clone()
                        && start_page == "/home"
                    {
                        config.start_page = Some(String::from("/"));
                    }
                    config
                }
                Err(err) => {
                    logging!(error, Type::Config, "failed to read verge config: {err:#}");
                    Self::template()
                }
            },
            Err(err) => {
                logging!(error, Type::Config, "failed to get verge config path: {err:#}");
                Self::template()
            }
        }
    }

    pub fn template() -> Self {
        Self {
            app_log_max_size: Some(128),
            app_log_max_count: Some(8),
            clash_core: Some("verge-mihomo".into()),
            language: Some(phoenix_i18n::system_language().into()),
            theme_mode: Some("dracula".into()),
            #[cfg(not(target_os = "windows"))]
            env_type: Some("bash".into()),
            #[cfg(target_os = "windows")]
            env_type: Some("powershell".into()),
            start_page: Some("/".into()),
            traffic_graph: Some(true),
            enable_memory_usage: Some(true),
            enable_group_icon: Some(true),
            // An unfocused window is often still in view, such as on another monitor.
            pause_render_traffic_stats_on_blur: Some(false),
            #[cfg(target_os = "macos")]
            tray_icon: Some("monochrome".into()),
            menu_icon: Some("monochrome".into()),
            notice_position: Some("top-right".into()),
            collapse_navbar: Some(false),
            common_tray_icon: Some(false),
            sysproxy_tray_icon: Some(false),
            tun_tray_icon: Some(false),
            enable_auto_launch: Some(false),
            enable_silent_start: Some(false),
            enable_hover_jump_navigator: Some(true),
            hover_jump_navigator_delay: Some(280),
            enable_system_proxy: Some(false),
            proxy_auto_config: Some(false),
            pac_file_content: Some(DEFAULT_PAC.into()),
            proxy_host: Some("127.0.0.1".into()),
            #[cfg(not(target_os = "windows"))]
            verge_redir_port: Some(7895),
            #[cfg(not(target_os = "windows"))]
            verge_redir_enabled: Some(false),
            #[cfg(target_os = "linux")]
            verge_tproxy_port: Some(7896),
            #[cfg(target_os = "linux")]
            verge_tproxy_enabled: Some(false),
            verge_mixed_port: Some(network::ports::DEFAULT_MIXED),
            verge_socks_port: Some(7898),
            verge_socks_enabled: Some(false),
            verge_port: Some(7899),
            verge_http_enabled: Some(false),
            enable_proxy_guard: Some(false),
            enable_bypass_check: Some(true),
            use_default_bypass: Some(true),
            proxy_guard_duration: Some(30),
            auto_close_connection: Some(true),
            auto_switch_selector_group: Some(true),
            auto_check_update: Some(true),
            enable_builtin_enhanced: Some(true),
            auto_log_clean: Some(2), // 1: 1天, 2: 7天, 3: 30天, 4: 90天
            enable_auto_backup_schedule: Some(false),
            auto_backup_interval_hours: Some(24),
            auto_backup_on_change: Some(true),
            webdav_url: None,
            webdav_username: None,
            webdav_password: None,
            webdav_accept_invalid_certs: None,
            #[cfg(target_os = "macos")]
            enable_tray_speed: Some(false),
            tray_proxy_groups_display_mode: Some("default".into()),
            tray_inline_outbound_modes: Some(false),
            enable_global_hotkey: Some(true),
            enable_auto_light_weight_mode: Some(false),
            auto_light_weight_minutes: Some(10),
            enable_dns_settings: Some(false),
            home_cards: None,
            enable_external_controller: Some(false),
            ..Self::default()
        }
    }

    pub async fn save_file(&self) -> Result<()> {
        help::save_yaml(&dirs::verge_path()?, &self, Some("# Clash Phoenix Config")).await
    }

    #[allow(clippy::cognitive_complexity)]
    pub fn patch_config(&mut self, patch: &Self) {
        patch_opt_field!(self, patch, app_log_level);
        patch_opt_field!(self, patch, app_log_max_size);
        patch_opt_field!(self, patch, app_log_max_count);

        patch_opt_field!(self, patch, language);
        patch_opt_field!(self, patch, theme_mode);
        patch_opt_field!(self, patch, tray_event);
        patch_opt_field!(self, patch, env_type);
        patch_opt_field!(self, patch, start_page);
        patch_opt_field!(self, patch, logo_action);
        patch_opt_field!(self, patch, startup_script);
        patch_opt_field!(self, patch, traffic_graph);
        patch_opt_field!(self, patch, enable_traffic_history);
        patch_opt_field!(self, patch, enable_memory_usage);
        patch_opt_field!(self, patch, enable_group_icon);
        patch_opt_field!(self, patch, pause_render_traffic_stats_on_blur);
        #[cfg(target_os = "macos")]
        patch_opt_field!(self, patch, tray_icon);
        patch_opt_field!(self, patch, menu_icon);
        patch_opt_field!(self, patch, menu_order);
        patch_opt_field!(self, patch, proxy_group_tools_position);
        patch_opt_field!(self, patch, notice_position);
        patch_opt_field!(self, patch, collapse_navbar);
        patch_opt_field!(self, patch, common_tray_icon);
        patch_opt_field!(self, patch, sysproxy_tray_icon);
        patch_opt_field!(self, patch, tun_tray_icon);

        patch_opt_field!(self, patch, network_rules);
        // Only a rule transition supplies a record. Other writers take ownership of the switches they change.
        self.network_paused = patch
            .network_paused
            .or_else(|| {
                self.network_paused.map(|mut paused| {
                    if patch
                        .enable_system_proxy
                        .is_some_and(|on| on != self.enable_system_proxy.unwrap_or_default())
                    {
                        paused.system_proxy = false;
                    }
                    if patch
                        .enable_tun_mode
                        .is_some_and(|on| on != self.enable_tun_mode.unwrap_or_default())
                    {
                        paused.tun = false;
                    }
                    paused
                })
            })
            .filter(|p| p.system_proxy || p.tun);

        patch_opt_field!(self, patch, enable_tun_mode);
        patch_opt_field!(self, patch, direct_apps);
        patch_opt_field!(self, patch, enable_auto_launch);
        patch_opt_field!(self, patch, enable_silent_start);
        patch_opt_field!(self, patch, enable_hover_jump_navigator);
        patch_opt_field!(self, patch, hover_jump_navigator_delay);
        #[cfg(not(target_os = "windows"))]
        patch_opt_field!(self, patch, verge_redir_port);
        #[cfg(not(target_os = "windows"))]
        patch_opt_field!(self, patch, verge_redir_enabled);
        #[cfg(target_os = "linux")]
        patch_opt_field!(self, patch, verge_tproxy_port);
        #[cfg(target_os = "linux")]
        patch_opt_field!(self, patch, verge_tproxy_enabled);
        patch_opt_field!(self, patch, verge_mixed_port);
        patch_opt_field!(self, patch, verge_socks_port);
        patch_opt_field!(self, patch, verge_socks_enabled);
        patch_opt_field!(self, patch, verge_port);
        patch_opt_field!(self, patch, verge_http_enabled);
        patch_opt_field!(self, patch, enable_system_proxy);
        patch_opt_field!(self, patch, start_without_system_proxy);
        patch_opt_field!(self, patch, enable_proxy_guard);
        patch_opt_field!(self, patch, enable_bypass_check);
        patch_opt_field!(self, patch, use_default_bypass);
        patch_opt_field!(self, patch, system_proxy_bypass);
        patch_opt_field!(self, patch, proxy_guard_duration);
        patch_opt_field!(self, patch, proxy_auto_config);
        patch_opt_field!(self, patch, pac_file_content);
        patch_opt_field!(self, patch, proxy_host);
        patch_opt_field!(self, patch, theme_setting);
        patch_opt_field!(self, patch, web_ui_list);
        patch_opt_field!(self, patch, clash_core);
        patch_opt_field!(self, patch, hotkeys);
        patch_opt_field!(self, patch, enable_global_hotkey);
        patch_opt_field!(self, patch, enable_hotkey_notification);

        patch_opt_field!(self, patch, auto_close_connection);
        patch_opt_field!(self, patch, auto_switch_selector_group);
        patch_opt_field!(self, patch, auto_check_update);
        patch_opt_field!(self, patch, default_latency_test);
        patch_opt_field!(self, patch, default_latency_timeout);
        patch_opt_field!(self, patch, latency_concurrency);
        patch_opt_field!(self, patch, enable_speed_test);
        patch_opt_field!(self, patch, speed_test_url);
        patch_opt_field!(self, patch, enable_auto_delay_detection);
        patch_opt_field!(self, patch, auto_delay_detection_interval_minutes);
        patch_opt_field!(self, patch, enable_builtin_enhanced);
        patch_opt_field!(self, patch, proxy_layout_column);
        patch_opt_field!(self, patch, test_list);
        patch_opt_field!(self, patch, auto_log_clean);
        patch_opt_field!(self, patch, enable_auto_backup_schedule);
        patch_opt_field!(self, patch, auto_backup_interval_hours);
        patch_opt_field!(self, patch, auto_backup_on_change);

        patch_opt_field!(self, patch, webdav_url);
        patch_opt_field!(self, patch, webdav_username);
        patch_opt_field!(self, patch, webdav_password);
        patch_opt_field!(self, patch, webdav_accept_invalid_certs);
        #[cfg(target_os = "macos")]
        patch_opt_field!(self, patch, enable_tray_speed);
        patch_opt_field!(self, patch, tray_proxy_groups_display_mode);
        patch_opt_field!(self, patch, tray_inline_outbound_modes);
        patch_opt_field!(self, patch, enable_auto_light_weight_mode);
        patch_opt_field!(self, patch, auto_light_weight_minutes);
        patch_opt_field!(self, patch, enable_dns_settings);
        patch_opt_field!(self, patch, home_cards);
        patch_opt_field!(self, patch, enable_global_merge);
        patch_opt_field!(self, patch, enable_global_script);
        patch_opt_field!(self, patch, backup_dir);
        patch_opt_field!(self, patch, enable_external_controller);
    }

    /// False only for a global extension that is switched off.
    pub fn applies_extension(&self, uid: &str) -> bool {
        let switch = match uid {
            "Merge" => self.enable_global_merge,
            "Script" => self.enable_global_script,
            _ => None,
        };
        switch.unwrap_or(true)
    }

    pub fn get_log_level(&self) -> LevelFilter {
        if let Some(level) = self.app_log_level.as_ref() {
            match level.to_lowercase().as_str() {
                "silent" => LevelFilter::Off,
                "error" => LevelFilter::Error,
                "warn" => LevelFilter::Warn,
                "info" => LevelFilter::Info,
                "debug" => LevelFilter::Debug,
                "trace" => LevelFilter::Trace,
                _ => LevelFilter::Info,
            }
        } else {
            LevelFilter::Info
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ColorScheme, IVerge, IVergeTheme};

    #[test]
    fn custom_schemes_default_empty_and_skip_when_empty() -> anyhow::Result<()> {
        let legacy: IVergeTheme = serde_yaml_ng::from_str("primary_color: '#112233'\n")?;
        assert!(legacy.custom_schemes.is_empty());

        let yaml = serde_yaml_ng::to_string(&legacy)?;
        assert!(!yaml.contains("custom_schemes"));
        Ok(())
    }

    #[test]
    fn custom_schemes_round_trip_through_yaml() -> anyhow::Result<()> {
        let scheme = ColorScheme {
            id: "custom:aurora".to_owned(),
            name: "Aurora".to_owned(),
            dark: true,
            colors: [
                0x10141c, 0x171d28, 0x7aa2f7, 0xbb9af7, 0xd8dee9, 0x8b95ab, 0x7dcfff, 0xe0af68, 0xf7768e, 0x9ece6a,
            ],
        };
        let theme = IVergeTheme {
            custom_schemes: vec![scheme.clone()],
            ..IVergeTheme::default()
        };

        let yaml = serde_yaml_ng::to_string(&theme)?;
        assert!(yaml.contains("custom_schemes"));
        let decoded: IVergeTheme = serde_yaml_ng::from_str(&yaml)?;
        assert_eq!(decoded.custom_schemes, vec![scheme]);
        Ok(())
    }

    #[test]
    fn a_bad_scheme_does_not_take_the_other_settings_with_it() -> anyhow::Result<()> {
        let colors = "colors: [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]";
        let good = format!("{{id: 'custom:ok', name: Ok, dark: true, {colors}}}");
        let short = "{id: 'custom:bad', name: Short, dark: true, colors: [1]}";
        let shadow = format!("{{id: dark, name: Shadow, dark: true, {colors}}}");
        for (schemes, kept) in [
            (format!("[{short}, {shadow}, 7, {good}]"), 1),
            ("null".to_owned(), 0),
            ("oops".to_owned(), 0),
        ] {
            let yaml = format!("language: en\ntheme_setting: {{custom_schemes: {schemes}}}");
            let verge: IVerge = serde_yaml_ng::from_str(&yaml)?;
            assert_eq!(verge.language.as_deref(), Some("en"));
            assert_eq!(verge.theme_setting.unwrap_or_default().custom_schemes.len(), kept);
        }
        Ok(())
    }
}
