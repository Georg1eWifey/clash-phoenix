use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::str::FromStr as _;

use gpui::{Keystroke, SharedString};
use gpui_component::select::SelectItem;
use tristr::alias::String as TriString;

use crate::{
    config::{ClashInfo, ColorScheme, IVerge, IVergeTestItem, IVergeTheme},
    feat::{self, latency},
    ui::kit,
};

pub(super) const DEFAULT_LIGHTWEIGHT_MINUTES: u64 = 10;
pub(super) const MIN_LIGHTWEIGHT_MINUTES: u64 = 1;
pub(super) const MAX_LIGHTWEIGHT_MINUTES: u64 = 1440;

pub(super) const DEFAULT_HOVER_DELAY_MS: u64 = 280;
pub(super) const MAX_HOVER_DELAY_MS: u64 = 5000;

pub(super) const DEFAULT_DELAY_INTERVAL_MINUTES: u64 = 5;
pub(super) const MIN_DELAY_INTERVAL_MINUTES: u64 = 1;
pub(super) const MAX_DELAY_INTERVAL_MINUTES: u64 = 1440;

pub(super) const DEFAULT_LATENCY_URL_PLACEHOLDER: &str = "http://cp.cloudflare.com/generate_204";
pub(super) const DEFAULT_LATENCY_TIMEOUT_MS: i16 = 10000;
pub(super) const MIN_LATENCY_TIMEOUT_MS: i16 = 100;
pub(super) const MAX_LATENCY_TIMEOUT_MS: i16 = 30000;

pub(super) const DEFAULT_LOG_MAX_SIZE_KB: u64 = 128;
pub(super) const MIN_LOG_MAX_SIZE_KB: u64 = 1;
pub(super) const MAX_LOG_MAX_SIZE_KB: u64 = 1_048_576;

pub(super) const DEFAULT_LOG_MAX_COUNT: usize = 8;
pub(super) const MIN_LOG_MAX_COUNT: usize = 1;
pub(super) const MAX_LOG_MAX_COUNT: usize = 1000;

pub(super) const DEFAULT_WEB_UI_LIST: &[&str] = &[
    "https://metacubex.github.io/metacubexd/#/setup?http=true&hostname=%host&port=%port&secret=%secret",
    "https://yacd.metacubex.one/?hostname=%host&port=%port&secret=%secret",
    "https://board.zash.run.place/#/setup?http=true&hostname=%host&port=%port&secret=%secret",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SelectOption {
    pub(super) value: String,
    pub(super) label: SharedString,
}

impl SelectOption {
    pub(super) fn new(value: impl Into<String>, label: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
        }
    }
}

impl SelectItem for SelectOption {
    type Value = String;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.value
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct LanguageDef {
    pub(super) code: &'static str,
    pub(super) label: &'static str,
}

pub(super) const LANGUAGE_DEFS: &[LanguageDef] = &[
    LanguageDef {
        code: "en",
        label: "English",
    },
    LanguageDef {
        code: "ru",
        label: "Русский",
    },
    LanguageDef {
        code: "zh",
        label: "简体中文",
    },
    LanguageDef {
        code: "fa",
        label: "فارسی",
    },
    LanguageDef {
        code: "tt",
        label: "Татар",
    },
    LanguageDef {
        code: "id",
        label: "Bahasa Indonesia",
    },
    LanguageDef {
        code: "ar",
        label: "العربية",
    },
    LanguageDef {
        code: "ko",
        label: "한국어",
    },
    LanguageDef {
        code: "tr",
        label: "Türkçe",
    },
    LanguageDef {
        code: "de",
        label: "Deutsch",
    },
    LanguageDef {
        code: "es",
        label: "Español",
    },
    LanguageDef {
        code: "jp",
        label: "日本語",
    },
    LanguageDef {
        code: "zhtw",
        label: "繁體中文",
    },
    LanguageDef {
        code: "pt",
        label: "Português",
    },
    LanguageDef {
        code: "vi",
        label: "Tiếng Việt",
    },
];

pub(super) const ENV_TYPE_DEFS: &[(&str, &str)] = &[
    ("bash", "Bash"),
    ("fish", "Fish"),
    ("nushell", "Nushell"),
    ("cmd", "CMD"),
    ("powershell", "PowerShell"),
];

#[derive(Clone, Copy, Debug)]
pub(super) struct NavItemDef {
    pub(super) path: &'static str,
    pub(super) label_key: &'static str,
    pub(super) fallback: &'static str,
}

pub(super) const NAV_ITEMS: &[NavItemDef] = &[
    NavItemDef {
        path: "/",
        label_key: "layout.components.navigation.tabs.home",
        fallback: "Home",
    },
    NavItemDef {
        path: "/proxies",
        label_key: "layout.components.navigation.tabs.proxies",
        fallback: "Proxies",
    },
    NavItemDef {
        path: "/profile",
        label_key: "layout.components.navigation.tabs.profiles",
        fallback: "Profiles",
    },
    NavItemDef {
        path: "/connections",
        label_key: "layout.components.navigation.tabs.connections",
        fallback: "Connections",
    },
    NavItemDef {
        path: "/rules",
        label_key: "layout.components.navigation.tabs.rules",
        fallback: "Rules",
    },
    NavItemDef {
        path: "/logs",
        label_key: "layout.components.navigation.tabs.logs",
        fallback: "Logs",
    },
    NavItemDef {
        path: "/unlock",
        label_key: "layout.components.navigation.tabs.unlock",
        fallback: "Test",
    },
    NavItemDef {
        path: "/settings",
        label_key: "layout.components.navigation.tabs.settings",
        fallback: "Settings",
    },
];

pub(super) const APP_LOG_LEVEL_DEFS: &[(&str, &str)] = &[
    ("trace", "Trace"),
    ("debug", "Debug"),
    ("info", "Info"),
    ("warn", "Warn"),
    ("error", "Error"),
    ("silent", "Silent"),
];

#[derive(Clone, Copy, Debug)]
pub(super) struct HotkeyFuncDef {
    pub(super) id: &'static str,
    pub(super) label_key: &'static str,
    pub(super) fallback: &'static str,
}

pub(super) const HOTKEY_FUNCTIONS: &[HotkeyFuncDef] = &[
    HotkeyFuncDef {
        id: "open_or_close_dashboard",
        label_key: "settings.modals.hotkey.functions.openOrCloseDashboard",
        fallback: "Open/Close Dashboard",
    },
    HotkeyFuncDef {
        id: "clash_mode_rule",
        label_key: "settings.modals.hotkey.functions.rule",
        fallback: "Rule Mode",
    },
    HotkeyFuncDef {
        id: "clash_mode_global",
        label_key: "settings.modals.hotkey.functions.global",
        fallback: "Global Mode",
    },
    HotkeyFuncDef {
        id: "clash_mode_direct",
        label_key: "settings.modals.hotkey.functions.direct",
        fallback: "Direct Mode",
    },
    HotkeyFuncDef {
        id: "toggle_system_proxy",
        label_key: "settings.modals.hotkey.functions.toggleSystemProxy",
        fallback: "Enable/Disable System Proxy",
    },
    HotkeyFuncDef {
        id: "toggle_tun_mode",
        label_key: "settings.modals.hotkey.functions.toggleTunMode",
        fallback: "Enable/Disable Tun Mode",
    },
    HotkeyFuncDef {
        id: "entry_lightweight_mode",
        label_key: "settings.modals.hotkey.functions.entryLightweightMode",
        fallback: "Entry Lightweight Mode",
    },
    HotkeyFuncDef {
        id: "reactivate_profiles",
        label_key: "settings.modals.hotkey.functions.reactivateProfiles",
        fallback: "Reactivate Profiles",
    },
];

use super::theme::scheme;
pub(super) use crate::ui::style::{ThemeColorField, parse_hex_color};

#[derive(Clone, Copy, Debug)]
pub(super) struct ThemeColorDef {
    pub(super) field: ThemeColorField,
    pub(super) label_key: &'static str,
    pub(super) fallback: &'static str,
}

pub(super) const THEME_COLOR_DEFS: &[ThemeColorDef] = &[
    ThemeColorDef {
        field: ThemeColorField::PrimaryColor,
        label_key: "settings.components.verge.theme.fields.primaryColor",
        fallback: "Primary Color",
    },
    ThemeColorDef {
        field: ThemeColorField::SecondaryColor,
        label_key: "settings.components.verge.theme.fields.secondaryColor",
        fallback: "Secondary Color",
    },
    ThemeColorDef {
        field: ThemeColorField::PrimaryText,
        label_key: "settings.components.verge.theme.fields.primaryText",
        fallback: "Primary Text",
    },
    ThemeColorDef {
        field: ThemeColorField::SecondaryText,
        label_key: "settings.components.verge.theme.fields.secondaryText",
        fallback: "Secondary Text",
    },
    ThemeColorDef {
        field: ThemeColorField::InfoColor,
        label_key: "settings.components.verge.theme.fields.infoColor",
        fallback: "Info Color",
    },
    ThemeColorDef {
        field: ThemeColorField::WarningColor,
        label_key: "settings.components.verge.theme.fields.warningColor",
        fallback: "Warning Color",
    },
    ThemeColorDef {
        field: ThemeColorField::ErrorColor,
        label_key: "settings.components.verge.theme.fields.errorColor",
        fallback: "Error Color",
    },
    ThemeColorDef {
        field: ThemeColorField::SuccessColor,
        label_key: "settings.components.verge.theme.fields.successColor",
        fallback: "Success Color",
    },
];

#[derive(Clone, Copy, Debug)]
pub(super) struct HomeCardDef {
    pub(super) key: &'static str,
    pub(super) label_key: &'static str,
    pub(super) fallback: &'static str,
    pub(super) default_visible: bool,
}

pub(super) const HOME_CARD_DEFS: &[HomeCardDef] = &[
    HomeCardDef {
        key: "profile",
        label_key: "home.page.settings.cards.profile",
        fallback: "Profile Card",
        default_visible: true,
    },
    HomeCardDef {
        key: "proxy",
        label_key: "home.page.settings.cards.currentProxy",
        fallback: "Current Proxy Card",
        default_visible: true,
    },
    HomeCardDef {
        key: "network",
        label_key: "home.page.settings.cards.network",
        fallback: "Network Settings Card",
        default_visible: true,
    },
    HomeCardDef {
        key: "mode",
        label_key: "home.page.settings.cards.proxyMode",
        fallback: "Proxy Mode Card",
        default_visible: true,
    },
    HomeCardDef {
        key: "traffic",
        label_key: "home.page.settings.cards.traffic",
        fallback: "Traffic Stats Card",
        default_visible: true,
    },
    HomeCardDef {
        key: "test",
        label_key: "home.page.settings.cards.tests",
        fallback: "Website Tests Card",
        default_visible: true,
    },
    HomeCardDef {
        key: "ip",
        label_key: "home.page.settings.cards.ip",
        fallback: "IP Information Card",
        default_visible: true,
    },
    HomeCardDef {
        key: "clashinfo",
        label_key: "home.page.settings.cards.clashInfo",
        fallback: "Clash Info Cards",
        default_visible: true,
    },
    HomeCardDef {
        key: "systeminfo",
        label_key: "home.page.settings.cards.systemInfo",
        fallback: "System Info Cards",
        default_visible: true,
    },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum TrayIconKind {
    Common,
    SysProxy,
    Tun,
}

impl TrayIconKind {
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::Common => "common",
            Self::SysProxy => "sysproxy",
            Self::Tun => "tun",
        }
    }

    pub(super) const fn patch_key(self) -> &'static str {
        match self {
            Self::Common => "common_tray_icon",
            Self::SysProxy => "sysproxy_tray_icon",
            Self::Tun => "tun_tray_icon",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct ThemePaletteDraft {
    pub(super) primary_color: String,
    pub(super) secondary_color: String,
    pub(super) primary_text: String,
    pub(super) secondary_text: String,
    pub(super) info_color: String,
    pub(super) warning_color: String,
    pub(super) error_color: String,
    pub(super) success_color: String,
    pub(super) font_family: String,
}

impl ThemePaletteDraft {
    pub(super) fn from_theme(theme: Option<&IVergeTheme>) -> Self {
        let Some(theme) = theme else {
            return Self::default();
        };
        Self {
            primary_color: opt_tristr(theme.primary_color.as_ref()),
            secondary_color: opt_tristr(theme.secondary_color.as_ref()),
            primary_text: opt_tristr(theme.primary_text.as_ref()),
            secondary_text: opt_tristr(theme.secondary_text.as_ref()),
            info_color: opt_tristr(theme.info_color.as_ref()),
            warning_color: opt_tristr(theme.warning_color.as_ref()),
            error_color: opt_tristr(theme.error_color.as_ref()),
            success_color: opt_tristr(theme.success_color.as_ref()),
            font_family: opt_tristr(theme.font_family.as_ref()),
        }
    }

    pub(super) fn color_str(&self, field: ThemeColorField) -> &str {
        match field {
            ThemeColorField::PrimaryColor => &self.primary_color,
            ThemeColorField::SecondaryColor => &self.secondary_color,
            ThemeColorField::PrimaryText => &self.primary_text,
            ThemeColorField::SecondaryText => &self.secondary_text,
            ThemeColorField::InfoColor => &self.info_color,
            ThemeColorField::WarningColor => &self.warning_color,
            ThemeColorField::ErrorColor => &self.error_color,
            ThemeColorField::SuccessColor => &self.success_color,
        }
    }

    pub(super) fn set_color(&mut self, field: ThemeColorField, value: String) {
        match field {
            ThemeColorField::PrimaryColor => self.primary_color = value,
            ThemeColorField::SecondaryColor => self.secondary_color = value,
            ThemeColorField::PrimaryText => self.primary_text = value,
            ThemeColorField::SecondaryText => self.secondary_text = value,
            ThemeColorField::InfoColor => self.info_color = value,
            ThemeColorField::WarningColor => self.warning_color = value,
            ThemeColorField::ErrorColor => self.error_color = value,
            ThemeColorField::SuccessColor => self.success_color = value,
        }
    }

    /// The colours in the form they are stored, or the first field that is not a colour.
    pub(super) fn normalized(&self) -> Result<Self, ThemeColorDef> {
        let mut normalized = Self {
            font_family: self.font_family.trim().to_owned(),
            ..Self::default()
        };
        for def in THEME_COLOR_DEFS {
            let raw = self.color_str(def.field);
            let parsed = normalize_hex_color(raw).map_err(|()| *def)?;
            normalized.set_color(def.field, parsed.unwrap_or_default());
        }
        Ok(normalized)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TestItemModel {
    pub(super) uid: String,
    pub(super) name: String,
    pub(super) url: String,
    pub(super) icon: String,
}

impl TestItemModel {
    pub(super) fn to_verge_item(&self) -> IVergeTestItem {
        IVergeTestItem {
            uid: Some(TriString::from(self.uid.as_str())),
            name: Some(TriString::from(self.name.as_str())),
            url: Some(TriString::from(self.url.as_str())),
            icon: non_empty_tristr(&self.icon),
        }
    }
}

pub(super) fn default_test_items() -> Vec<TestItemModel> {
    [
        (
            "Apple",
            "https://www.apple.com",
            include_str!("../../../assets/interface/test/apple.svg"),
        ),
        (
            "GitHub",
            "https://www.github.com",
            include_str!("../../../assets/interface/test/github.svg"),
        ),
        (
            "Google",
            "https://www.google.com",
            include_str!("../../../assets/interface/test/google.svg"),
        ),
        (
            "YouTube",
            "https://www.youtube.com",
            include_str!("../../../assets/interface/test/youtube.svg"),
        ),
    ]
    .into_iter()
    .map(|(name, url, icon)| TestItemModel {
        uid: nanoid::nanoid!(),
        name: name.to_owned(),
        url: url.to_owned(),
        icon: icon.trim().to_owned(),
    })
    .collect()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct TrayIconPaths {
    pub(super) common: Option<String>,
    pub(super) sysproxy: Option<String>,
    pub(super) tun: Option<String>,
}

impl TrayIconPaths {
    pub(super) fn get(&self, kind: TrayIconKind) -> Option<&str> {
        match kind {
            TrayIconKind::Common => self.common.as_deref(),
            TrayIconKind::SysProxy => self.sysproxy.as_deref(),
            TrayIconKind::Tun => self.tun.as_deref(),
        }
    }

    pub(super) fn set(&mut self, kind: TrayIconKind, value: Option<String>) {
        match kind {
            TrayIconKind::Common => self.common = value,
            TrayIconKind::SysProxy => self.sysproxy = value,
            TrayIconKind::Tun => self.tun = value,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PreferencesSnapshot {
    // Startup & Application
    pub(super) enable_auto_launch: bool,
    pub(super) enable_silent_start: bool,
    pub(super) start_without_system_proxy: bool,
    pub(super) startup_script: String,
    pub(super) language: String,
    pub(super) env_type: String,
    pub(super) start_page: String,
    pub(super) logo_action: String,
    pub(super) auto_check_update: bool,

    // Lightweight mode
    pub(super) enable_auto_light_weight_mode: bool,
    pub(super) auto_light_weight_minutes: u64,

    // Behavior & UX
    pub(super) enable_traffic_history: bool,
    pub(super) auto_close_connection: bool,
    pub(super) auto_switch_selector_group: bool,
    pub(super) enable_builtin_enhanced: bool,
    pub(super) enable_hover_jump_navigator: bool,
    pub(super) hover_jump_navigator_delay: u64,

    // Latency & Test list
    pub(super) enable_auto_delay_detection: bool,
    pub(super) auto_delay_detection_interval_minutes: u64,
    pub(super) default_latency_test: String,
    pub(super) default_latency_timeout: i16,
    pub(super) latency_concurrency: u16,
    pub(super) enable_speed_test: bool,
    pub(super) speed_test_url: String,
    pub(super) test_list: Vec<TestItemModel>,
    pub(super) has_custom_test_list: bool,

    // Logging
    pub(super) app_log_level: String,
    pub(super) app_log_max_size: u64,
    pub(super) app_log_max_count: usize,
    pub(super) auto_log_clean: i32,

    // Hotkeys
    pub(super) enable_global_hotkey: bool,
    pub(super) enable_hotkey_notification: bool,
    pub(super) hotkeys: BTreeMap<&'static str, String>,
    pub(super) extra_hotkeys: Vec<String>,

    // Web UI
    pub(super) web_ui_list: Vec<String>,

    // Appearance: Theme
    pub(super) theme_mode: String,
    pub(super) theme_palette: ThemePaletteDraft,
    pub(super) custom_schemes: Vec<ColorScheme>,
    pub(super) preserved_css_injection: Option<String>,

    // Appearance: Traffic & Display
    pub(super) traffic_graph: bool,
    pub(super) enable_memory_usage: bool,
    pub(super) enable_group_icon: bool,
    pub(super) pause_render_traffic_stats_on_blur: bool,

    // Appearance: Layout & Navigation
    pub(super) collapse_navbar: bool,
    pub(super) menu_icon: String,
    pub(super) notice_position: String,
    pub(super) proxy_layout_column: u8,
    pub(super) proxy_group_tools_position: String,
    pub(super) menu_order: Vec<String>,
    pub(super) home_cards: serde_json::Map<String, serde_json::Value>,

    // Appearance: Tray & Icons
    pub(super) tray_event: String,
    #[cfg(target_os = "macos")]
    pub(super) tray_icon: String,
    #[cfg(target_os = "macos")]
    pub(super) enable_tray_speed: bool,
    pub(super) tray_proxy_groups_display_mode: String,
    pub(super) tray_inline_outbound_modes: bool,
    pub(super) common_tray_icon: bool,
    pub(super) sysproxy_tray_icon: bool,
    pub(super) tun_tray_icon: bool,
}

impl Default for PreferencesSnapshot {
    fn default() -> Self {
        Self::from_verge(&IVerge::template())
    }
}

impl PreferencesSnapshot {
    pub(super) fn from_verge(verge: &IVerge) -> Self {
        let default_env = if cfg!(windows) { "powershell" } else { "bash" };
        let language = normalize_language_code(verge.language.as_deref());
        let env_type = verge
            .env_type
            .as_deref()
            .filter(|v| ENV_TYPE_DEFS.iter().any(|(code, _)| code == v))
            .unwrap_or(default_env)
            .to_owned();
        let start_page = normalize_start_page(verge.start_page.as_deref());
        let logo_action = verge
            .logo_action
            .as_deref()
            .filter(|action| ["theme", "home", "settings", "none"].contains(action))
            .unwrap_or("search")
            .to_owned();
        let app_log_level = verge
            .app_log_level
            .as_deref()
            .map(str::to_ascii_lowercase)
            .filter(|v| APP_LOG_LEVEL_DEFS.iter().any(|(code, _)| code == v))
            .unwrap_or_else(|| "warn".to_owned());

        let (hotkeys, extra_hotkeys) = parse_hotkeys_list(verge.hotkeys.as_deref());
        let web_ui_list = verge.web_ui_list.as_ref().map_or_else(
            || DEFAULT_WEB_UI_LIST.iter().map(|s| (*s).to_owned()).collect(),
            |items| items.iter().map(|s| s.as_str().to_owned()).collect(),
        );
        let (has_custom_test_list, test_list) = match verge.test_list.as_ref() {
            Some(items) => (
                true,
                items
                    .iter()
                    .map(|item| TestItemModel {
                        uid: opt_tristr(item.uid.as_ref()),
                        name: opt_tristr(item.name.as_ref()),
                        url: opt_tristr(item.url.as_ref()),
                        icon: opt_tristr(item.icon.as_ref()),
                    })
                    .collect(),
            ),
            None => (false, default_test_items()),
        };

        let custom_schemes = verge
            .theme_setting
            .as_ref()
            .map_or_default(|theme| theme.custom_schemes.clone());
        let theme_mode = verge
            .theme_mode
            .as_deref()
            .filter(|id| scheme::find(id, &custom_schemes).is_some())
            .unwrap_or(scheme::SYSTEM)
            .to_owned();
        let theme_palette = ThemePaletteDraft::from_theme(verge.theme_setting.as_ref());
        let preserved_css_injection = verge
            .theme_setting
            .as_ref()
            .and_then(|t| t.css_injection.as_deref())
            .map(str::to_owned);

        let menu_icon = match verge.menu_icon.as_deref() {
            Some("colorful") => "colorful",
            Some("disable") => "disable",
            _ => "monochrome",
        }
        .to_owned();
        let notice_position = match verge.notice_position.as_deref() {
            Some("top-left") => "top-left",
            Some("bottom-right") => "bottom-right",
            Some("bottom-left") => "bottom-left",
            _ => "top-right",
        }
        .to_owned();
        let proxy_layout_column = verge
            .proxy_layout_column
            .filter(|col| (1..=5).contains(col))
            .unwrap_or(6);
        let proxy_group_tools_position = match verge.proxy_group_tools_position.as_deref() {
            Some("left") => "left",
            _ => "right",
        }
        .to_owned();
        let tray_event = match verge.tray_event.as_deref() {
            Some("tray_menu") => "tray_menu",
            Some("system_proxy") => "system_proxy",
            Some("tun_mode") => "tun_mode",
            Some("disable") => "disable",
            _ => "main_window",
        }
        .to_owned();
        let tray_proxy_groups_display_mode = match verge.tray_proxy_groups_display_mode.as_deref() {
            Some("inline") => "inline",
            Some("disable") => "disable",
            _ => "default",
        }
        .to_owned();

        Self {
            enable_auto_launch: verge.enable_auto_launch.unwrap_or(false),
            enable_silent_start: verge.enable_silent_start.unwrap_or(false),
            start_without_system_proxy: verge.start_without_system_proxy.unwrap_or(false),
            startup_script: opt_tristr(verge.startup_script.as_ref()),
            language,
            env_type,
            start_page,
            logo_action,
            auto_check_update: verge.auto_check_update.unwrap_or(true),

            enable_auto_light_weight_mode: verge.enable_auto_light_weight_mode.unwrap_or(false),
            auto_light_weight_minutes: verge
                .auto_light_weight_minutes
                .unwrap_or(DEFAULT_LIGHTWEIGHT_MINUTES)
                .clamp(MIN_LIGHTWEIGHT_MINUTES, MAX_LIGHTWEIGHT_MINUTES),

            enable_traffic_history: verge.enable_traffic_history.unwrap_or(false),
            auto_close_connection: verge.auto_close_connection.unwrap_or(true),
            auto_switch_selector_group: verge.auto_switch_selector_group.unwrap_or(true),
            enable_builtin_enhanced: verge.enable_builtin_enhanced.unwrap_or(true),
            enable_hover_jump_navigator: verge.enable_hover_jump_navigator.unwrap_or(true),
            hover_jump_navigator_delay: verge
                .hover_jump_navigator_delay
                .unwrap_or(DEFAULT_HOVER_DELAY_MS)
                .min(MAX_HOVER_DELAY_MS),

            enable_auto_delay_detection: verge.enable_auto_delay_detection.unwrap_or(false),
            auto_delay_detection_interval_minutes: verge
                .auto_delay_detection_interval_minutes
                .unwrap_or(DEFAULT_DELAY_INTERVAL_MINUTES)
                .clamp(MIN_DELAY_INTERVAL_MINUTES, MAX_DELAY_INTERVAL_MINUTES),
            default_latency_test: opt_tristr(verge.default_latency_test.as_ref()),
            default_latency_timeout: verge
                .default_latency_timeout
                .unwrap_or(DEFAULT_LATENCY_TIMEOUT_MS)
                .clamp(MIN_LATENCY_TIMEOUT_MS, MAX_LATENCY_TIMEOUT_MS),
            latency_concurrency: verge
                .latency_concurrency
                .unwrap_or(latency::DEFAULT_CONCURRENCY)
                .clamp(latency::MIN_CONCURRENCY, latency::MAX_CONCURRENCY),
            enable_speed_test: verge.enable_speed_test.unwrap_or(false),
            speed_test_url: opt_tristr(verge.speed_test_url.as_ref()),
            test_list,
            has_custom_test_list,

            app_log_level,
            app_log_max_size: verge
                .app_log_max_size
                .unwrap_or(DEFAULT_LOG_MAX_SIZE_KB)
                .clamp(MIN_LOG_MAX_SIZE_KB, MAX_LOG_MAX_SIZE_KB),
            app_log_max_count: verge
                .app_log_max_count
                .unwrap_or(DEFAULT_LOG_MAX_COUNT)
                .clamp(MIN_LOG_MAX_COUNT, MAX_LOG_MAX_COUNT),
            auto_log_clean: verge.auto_log_clean.unwrap_or(0).clamp(0, 4),

            enable_global_hotkey: verge.enable_global_hotkey.unwrap_or(true),
            enable_hotkey_notification: verge.enable_hotkey_notification.unwrap_or(true),
            hotkeys,
            extra_hotkeys,

            web_ui_list,

            theme_mode,
            theme_palette,
            custom_schemes,
            preserved_css_injection,

            traffic_graph: verge.traffic_graph.unwrap_or(true),
            enable_memory_usage: verge.enable_memory_usage.unwrap_or(true),
            enable_group_icon: verge.enable_group_icon.unwrap_or(true),
            pause_render_traffic_stats_on_blur: verge.pause_render_traffic_stats_on_blur.unwrap_or(true),

            collapse_navbar: verge.collapse_navbar.unwrap_or(false),
            menu_icon,
            notice_position,
            proxy_layout_column,
            proxy_group_tools_position,
            menu_order: resolve_menu_order(verge.menu_order.as_deref()),
            home_cards: parse_home_cards(verge.home_cards.as_ref()),

            tray_event,
            #[cfg(target_os = "macos")]
            tray_icon: match verge.tray_icon.as_deref() {
                Some("colorful") => "colorful".to_owned(),
                _ => "monochrome".to_owned(),
            },
            #[cfg(target_os = "macos")]
            enable_tray_speed: verge.enable_tray_speed.unwrap_or(false),
            tray_proxy_groups_display_mode,
            tray_inline_outbound_modes: verge.tray_inline_outbound_modes.unwrap_or(false),
            common_tray_icon: verge.common_tray_icon.unwrap_or(false),
            sysproxy_tray_icon: verge.sysproxy_tray_icon.unwrap_or(false),
            tun_tray_icon: verge.tun_tray_icon.unwrap_or(false),
        }
    }

    /// `theme_setting` is replaced as a whole, so each patch carries everything stored in it.
    pub(super) fn theme_setting(&self) -> IVergeTheme {
        let palette = &self.theme_palette;
        IVergeTheme {
            primary_color: non_empty_tristr(&palette.primary_color),
            secondary_color: non_empty_tristr(&palette.secondary_color),
            primary_text: non_empty_tristr(&palette.primary_text),
            secondary_text: non_empty_tristr(&palette.secondary_text),
            info_color: non_empty_tristr(&palette.info_color),
            warning_color: non_empty_tristr(&palette.warning_color),
            error_color: non_empty_tristr(&palette.error_color),
            success_color: non_empty_tristr(&palette.success_color),
            font_family: non_empty_tristr(&palette.font_family),
            css_injection: self.preserved_css_injection.as_deref().map(TriString::from),
            custom_schemes: self.custom_schemes.clone(),
        }
    }

    pub(super) fn home_card_visible(&self, key: &str, default_visible: bool) -> bool {
        self.home_cards
            .get(key)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(default_visible)
    }

    pub(super) const fn tray_icon_enabled(&self, kind: TrayIconKind) -> bool {
        match kind {
            TrayIconKind::Common => self.common_tray_icon,
            TrayIconKind::SysProxy => self.sysproxy_tray_icon,
            TrayIconKind::Tun => self.tun_tray_icon,
        }
    }

    pub(super) const fn set_tray_icon_enabled(&mut self, kind: TrayIconKind, enabled: bool) {
        match kind {
            TrayIconKind::Common => self.common_tray_icon = enabled,
            TrayIconKind::SysProxy => self.sysproxy_tray_icon = enabled,
            TrayIconKind::Tun => self.tun_tray_icon = enabled,
        }
    }
}

pub(super) fn language_options() -> Vec<SelectOption> {
    LANGUAGE_DEFS
        .iter()
        .map(|def| SelectOption::new(def.code, def.label))
        .collect()
}

pub(super) fn env_type_options() -> Vec<SelectOption> {
    ENV_TYPE_DEFS
        .iter()
        .map(|(code, label)| SelectOption::new(*code, *label))
        .collect()
}

pub(super) fn start_page_options() -> Vec<SelectOption> {
    NAV_ITEMS
        .iter()
        .map(|def| SelectOption::new(def.path, kit::tr(def.label_key, def.fallback)))
        .collect()
}

pub(super) fn logo_action_options() -> Vec<SelectOption> {
    vec![
        SelectOption::new("search", kit::tr("layout.components.navigation.find", "Search")),
        SelectOption::new(
            "theme",
            kit::tr("settings.components.verge.basic.fields.themeMode", "Color Scheme"),
        ),
        SelectOption::new("home", kit::tr("layout.components.navigation.tabs.home", "Home")),
        SelectOption::new(
            "settings",
            kit::tr("layout.components.navigation.tabs.settings", "Settings"),
        ),
        SelectOption::new(
            "none",
            // Only the Windows title bar is part of the sidebar.
            if cfg!(windows) {
                kit::tr("settings.components.verge.basic.logoOptions.moveWindow", "Move Window")
            } else {
                kit::tr("settings.components.verge.basic.trayOptions.disable", "Disable")
            },
        ),
    ]
}

pub(super) fn app_log_level_options() -> Vec<SelectOption> {
    APP_LOG_LEVEL_DEFS
        .iter()
        .map(|(code, label)| SelectOption::new(*code, *label))
        .collect()
}

pub(super) fn auto_log_clean_options() -> Vec<SelectOption> {
    let never = kit::tr("settings.modals.misc.options.autoLogClean.never", "Never Clean");
    let retain = kit::tr(
        "settings.modals.misc.options.autoLogClean.retainDays",
        "Retain {{n}} Days",
    );
    vec![
        SelectOption::new("0", never),
        SelectOption::new("1", format_template(&retain, &[("{{n}}", "1")])),
        SelectOption::new("2", format_template(&retain, &[("{{n}}", "7")])),
        SelectOption::new("3", format_template(&retain, &[("{{n}}", "30")])),
        SelectOption::new("4", format_template(&retain, &[("{{n}}", "90")])),
    ]
}

pub(super) fn menu_icon_options() -> Vec<SelectOption> {
    vec![
        SelectOption::new(
            "monochrome",
            kit::tr("settings.components.verge.layout.options.icon.monochrome", "Monochrome"),
        ),
        SelectOption::new(
            "colorful",
            kit::tr("settings.components.verge.layout.options.icon.colorful", "Colorful"),
        ),
        SelectOption::new(
            "disable",
            kit::tr("settings.components.verge.layout.options.icon.disable", "Disable"),
        ),
    ]
}

pub(super) fn notice_position_options() -> Vec<SelectOption> {
    vec![
        SelectOption::new(
            "top-right",
            kit::tr(
                "settings.components.verge.layout.options.toastPosition.topRight",
                "Top Right",
            ),
        ),
        SelectOption::new(
            "top-left",
            kit::tr(
                "settings.components.verge.layout.options.toastPosition.topLeft",
                "Top Left",
            ),
        ),
        SelectOption::new(
            "bottom-right",
            kit::tr(
                "settings.components.verge.layout.options.toastPosition.bottomRight",
                "Bottom Right",
            ),
        ),
        SelectOption::new(
            "bottom-left",
            kit::tr(
                "settings.components.verge.layout.options.toastPosition.bottomLeft",
                "Bottom Left",
            ),
        ),
    ]
}

pub(super) fn proxy_layout_column_options() -> Vec<SelectOption> {
    let mut items = vec![SelectOption::new(
        "6",
        kit::tr("settings.modals.misc.options.proxyLayoutColumns.auto", "Auto Columns"),
    )];
    for col in 1..=5 {
        let s = col.to_string();
        items.push(SelectOption::new(s.clone(), s));
    }
    items
}

#[cfg(not(target_os = "linux"))]
pub(super) fn tray_event_options() -> Vec<SelectOption> {
    vec![
        SelectOption::new(
            "main_window",
            kit::tr(
                "settings.components.verge.basic.trayOptions.showMainWindow",
                "Show Main Window",
            ),
        ),
        SelectOption::new(
            "tray_menu",
            kit::tr(
                "settings.components.verge.basic.trayOptions.showTrayMenu",
                "Show Tray Menu",
            ),
        ),
        SelectOption::new(
            "system_proxy",
            kit::tr("settings.sections.system.toggles.systemProxy", "System Proxy"),
        ),
        SelectOption::new(
            "tun_mode",
            kit::tr("settings.sections.system.toggles.tunMode", "Tun Mode"),
        ),
        SelectOption::new(
            "disable",
            kit::tr("settings.components.verge.basic.trayOptions.disable", "Disable"),
        ),
    ]
}

pub(super) fn tray_proxy_groups_options() -> Vec<SelectOption> {
    vec![
        SelectOption::new(
            "default",
            kit::tr(
                "settings.components.verge.layout.options.proxyGroupsDisplayMode.default",
                "Default",
            ),
        ),
        SelectOption::new(
            "inline",
            kit::tr(
                "settings.components.verge.layout.options.proxyGroupsDisplayMode.inline",
                "Inline",
            ),
        ),
        SelectOption::new(
            "disable",
            kit::tr(
                "settings.components.verge.layout.options.proxyGroupsDisplayMode.disable",
                "Disable",
            ),
        ),
    ]
}

pub(super) fn nav_item_label(path: &str) -> String {
    NAV_ITEMS
        .iter()
        .find(|item| item.path == path)
        .map_or_else(|| path.to_owned(), |item| kit::tr(item.label_key, item.fallback))
}

pub(super) fn default_menu_order() -> Vec<String> {
    NAV_ITEMS.iter().map(|item| item.path.to_owned()).collect()
}

pub(super) fn resolve_menu_order(stored: Option<&[TriString]>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut resolved = Vec::with_capacity(NAV_ITEMS.len());

    if let Some(order) = stored {
        for raw in order {
            let path = raw.as_str();
            if NAV_ITEMS.iter().any(|item| item.path == path) && seen.insert(path) {
                resolved.push(path.to_owned());
            }
        }
    }

    for item in NAV_ITEMS {
        if seen.insert(item.path) {
            resolved.push(item.path.to_owned());
        }
    }

    resolved
}

pub(super) fn is_default_menu_order(order: &[String]) -> bool {
    order.len() == NAV_ITEMS.len()
        && order
            .iter()
            .zip(NAV_ITEMS.iter())
            .all(|(current, def)| current == def.path)
}

fn parse_home_cards(value: Option<&serde_json::Value>) -> serde_json::Map<String, serde_json::Value> {
    let mut map = serde_json::Map::new();
    for def in HOME_CARD_DEFS {
        map.insert(def.key.to_owned(), serde_json::Value::Bool(def.default_visible));
    }
    if let Some(serde_json::Value::Object(existing)) = value {
        for (k, v) in existing {
            map.insert(k.clone(), v.clone());
        }
    }
    map
}

fn normalize_language_code(raw: Option<&str>) -> String {
    let resolved = phoenix_i18n::current_language(raw);
    if LANGUAGE_DEFS.iter().any(|d| d.code == resolved.as_ref()) {
        resolved.into_owned()
    } else {
        "en".to_owned()
    }
}

fn normalize_start_page(raw: Option<&str>) -> String {
    match raw {
        Some("/home") | None => "/".to_owned(),
        Some(path) if NAV_ITEMS.iter().any(|item| item.path == path) => path.to_owned(),
        _ => "/".to_owned(),
    }
}

pub(super) fn opt_tristr(value: Option<&TriString>) -> String {
    value.map_or_else(String::new, |s| s.as_str().to_owned())
}

pub(super) fn non_empty_tristr(value: &str) -> Option<TriString> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(TriString::from(trimmed))
    }
}

pub(super) fn format_template(template: &str, replacements: &[(&str, &str)]) -> String {
    let mut output = template.to_owned();
    for (needle, value) in replacements {
        output = output.replace(needle, value);
    }
    output
}

pub(super) fn parse_u64_clamped(raw: &str, min: u64, max: u64) -> Option<u64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parsed: u64 = trimmed.parse().ok()?;
    Some(parsed.clamp(min, max))
}

pub(super) fn parse_usize_clamped(raw: &str, min: usize, max: usize) -> Option<usize> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parsed: usize = trimmed.parse().ok()?;
    Some(parsed.clamp(min, max))
}

pub(super) fn parse_latency_timeout(raw: &str) -> Option<i16> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parsed: i32 = trimmed.parse().ok()?;
    let clamped = parsed.clamp(i32::from(MIN_LATENCY_TIMEOUT_MS), i32::from(MAX_LATENCY_TIMEOUT_MS));
    i16::try_from(clamped).ok()
}

pub(super) fn is_valid_http_url(raw: &str) -> bool {
    let Ok(parsed) = url::Url::parse(raw) else {
        return false;
    };
    matches!(parsed.scheme(), "http" | "https")
        && parsed.has_host()
        && parsed.host_str().is_some_and(|host| !host.is_empty())
}

/// Validate and normalize a user-entered hex color string for `IVergeTheme`.
/// Empty input returns `Ok(None)` (meaning reset to default).
pub(super) fn normalize_hex_color(raw: &str) -> Result<Option<String>, ()> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let hex = trimmed.trim_start_matches('#');
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(());
    }
    match hex.len() {
        3 => {
            let mut expanded = String::with_capacity(7);
            expanded.push('#');
            for ch in hex.chars() {
                let up = ch.to_ascii_uppercase();
                expanded.push(up);
                expanded.push(up);
            }
            Ok(Some(expanded))
        }
        6 | 8 => Ok(Some(format!("#{}", hex.to_ascii_uppercase()))),
        _ => Err(()),
    }
}

pub(super) fn parse_hotkeys_list(list: Option<&[TriString]>) -> (BTreeMap<&'static str, String>, Vec<String>) {
    let mut map = BTreeMap::new();
    let mut extras = Vec::new();
    let Some(list) = list else {
        return (map, extras);
    };

    for entry in list {
        let text = entry.as_str();
        let Some((func_raw, key_raw)) = text.split_once(',') else {
            continue;
        };
        let func = func_raw.trim();
        let key = key_raw.trim();
        if func.is_empty() || key.is_empty() {
            continue;
        }
        if let Some(def) = HOTKEY_FUNCTIONS.iter().find(|def| def.id == func) {
            map.insert(def.id, key.to_owned());
        } else {
            extras.push(format!("{func},{key}"));
        }
    }
    (map, extras)
}

pub(super) fn serialize_hotkeys_list(map: &BTreeMap<&'static str, String>, extras: &[String]) -> Vec<TriString> {
    let mut result = Vec::with_capacity(map.len() + extras.len());
    for def in HOTKEY_FUNCTIONS {
        if let Some(combo) = map.get(def.id) {
            let trimmed = combo.trim();
            if !trimmed.is_empty() {
                result.push(TriString::from(format!("{},{trimmed}", def.id)));
            }
        }
    }
    for extra in extras {
        if !extra.trim().is_empty() {
            result.push(TriString::from(extra.as_str()));
        }
    }
    result
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum HotkeyValidationError {
    Invalid { func: &'static str, combo: String },
    Duplicate { combo: String },
}

pub(super) fn validate_hotkeys_map(map: &BTreeMap<&'static str, String>) -> Result<(), HotkeyValidationError> {
    let mut seen_ids = HashSet::new();
    for def in HOTKEY_FUNCTIONS {
        let Some(raw) = map.get(def.id) else {
            continue;
        };
        let combo = raw.trim();
        if combo.is_empty() {
            continue;
        }
        let parsed = global_hotkey::hotkey::HotKey::from_str(combo).map_err(|_| HotkeyValidationError::Invalid {
            func: def.id,
            combo: combo.to_owned(),
        })?;
        if !seen_ids.insert(parsed.id()) {
            return Err(HotkeyValidationError::Duplicate {
                combo: combo.to_owned(),
            });
        }
    }
    Ok(())
}

/// Convert a GPUI `Keystroke` into a canonical `global-hotkey` combination string.
/// Returns `None` for bare modifier presses or unsupported keys.
pub(super) fn keystroke_to_hotkey(keystroke: &Keystroke) -> Option<String> {
    let key_token = map_gpui_key_token(keystroke.key.as_str())?;

    let mut parts: Vec<&str> = Vec::with_capacity(5);
    if keystroke.modifiers.control {
        parts.push("CTRL");
    }
    if keystroke.modifiers.alt {
        parts.push(if cfg!(target_os = "macos") { "OPTION" } else { "ALT" });
    }
    if keystroke.modifiers.shift {
        parts.push("SHIFT");
    }
    if keystroke.modifiers.platform {
        parts.push("CMD");
    }
    parts.push(key_token);

    let combo = parts.join("+");
    global_hotkey::hotkey::HotKey::from_str(&combo).ok()?;
    Some(combo)
}

fn map_gpui_key_token(raw: &str) -> Option<&'static str> {
    let lower = raw.to_ascii_lowercase();
    match lower.as_str() {
        "a" => Some("A"),
        "b" => Some("B"),
        "c" => Some("C"),
        "d" => Some("D"),
        "e" => Some("E"),
        "f" => Some("F"),
        "g" => Some("G"),
        "h" => Some("H"),
        "i" => Some("I"),
        "j" => Some("J"),
        "k" => Some("K"),
        "l" => Some("L"),
        "m" => Some("M"),
        "n" => Some("N"),
        "o" => Some("O"),
        "p" => Some("P"),
        "q" => Some("Q"),
        "r" => Some("R"),
        "s" => Some("S"),
        "t" => Some("T"),
        "u" => Some("U"),
        "v" => Some("V"),
        "w" => Some("W"),
        "x" => Some("X"),
        "y" => Some("Y"),
        "z" => Some("Z"),
        "0" => Some("0"),
        "1" => Some("1"),
        "2" => Some("2"),
        "3" => Some("3"),
        "4" => Some("4"),
        "5" => Some("5"),
        "6" => Some("6"),
        "7" => Some("7"),
        "8" => Some("8"),
        "9" => Some("9"),
        "f1" => Some("F1"),
        "f2" => Some("F2"),
        "f3" => Some("F3"),
        "f4" => Some("F4"),
        "f5" => Some("F5"),
        "f6" => Some("F6"),
        "f7" => Some("F7"),
        "f8" => Some("F8"),
        "f9" => Some("F9"),
        "f10" => Some("F10"),
        "f11" => Some("F11"),
        "f12" => Some("F12"),
        "f13" => Some("F13"),
        "f14" => Some("F14"),
        "f15" => Some("F15"),
        "f16" => Some("F16"),
        "f17" => Some("F17"),
        "f18" => Some("F18"),
        "f19" => Some("F19"),
        "f20" => Some("F20"),
        "f21" => Some("F21"),
        "f22" => Some("F22"),
        "f23" => Some("F23"),
        "f24" => Some("F24"),
        "space" | " " => Some("SPACE"),
        "enter" | "return" => Some("ENTER"),
        "tab" => Some("TAB"),
        "backspace" => Some("BACKSPACE"),
        "delete" => Some("DELETE"),
        "insert" => Some("INSERT"),
        "home" => Some("HOME"),
        "end" => Some("END"),
        "pageup" => Some("PAGEUP"),
        "pagedown" => Some("PAGEDOWN"),
        "up" => Some("UP"),
        "down" => Some("DOWN"),
        "left" => Some("LEFT"),
        "right" => Some("RIGHT"),
        "`" | "backquote" => Some("BACKQUOTE"),
        "-" | "minus" => Some("MINUS"),
        "=" | "equal" => Some("EQUAL"),
        "[" | "bracketleft" => Some("BRACKETLEFT"),
        "]" | "bracketright" => Some("BRACKETRIGHT"),
        "\\" | "backslash" => Some("BACKSLASH"),
        ";" | "semicolon" => Some("SEMICOLON"),
        "'" | "quote" => Some("QUOTE"),
        "," | "comma" => Some("COMMA"),
        "." | "period" => Some("PERIOD"),
        "/" | "slash" => Some("SLASH"),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum WebUiUrlError {
    Empty,
    ClashInfoUnavailable,
    InvalidServer(String),
    InvalidUrl,
}

pub(super) fn expand_web_ui_url(template: &str, clash_info: Option<&ClashInfo>) -> Result<String, WebUiUrlError> {
    let trimmed = template.trim();
    if trimmed.is_empty() {
        return Err(WebUiUrlError::Empty);
    }

    let mut url = trimmed.replace("%host", "127.0.0.1");
    if url.contains("%port") || url.contains("%secret") {
        let info = clash_info.ok_or(WebUiUrlError::ClashInfoUnavailable)?;
        let Some((_, port_part)) = info.server.rsplit_once(':') else {
            return Err(WebUiUrlError::InvalidServer(info.server.clone()));
        };
        let port = port_part.trim();
        let port = if port.is_empty() { "9097" } else { port };
        let secret = info.secret.as_deref().unwrap_or_default();
        url = url.replace("%port", port);
        url = url.replace("%secret", &percent_encode(secret));
    }

    if !is_valid_http_url(&url) {
        return Err(WebUiUrlError::InvalidUrl);
    }

    Ok(url)
}

pub(super) fn percent_encode(input: &str) -> String {
    let mut encoded = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(char::from(byte));
        } else {
            use std::fmt::Write as _;
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

pub(super) fn split_web_ui_segments(raw: &str) -> Vec<(String, bool)> {
    const PLACEHOLDERS: [&str; 3] = ["%host", "%port", "%secret"];
    let mut parts = Vec::new();
    let mut rest = raw;

    while !rest.is_empty() {
        let next = PLACEHOLDERS
            .iter()
            .filter_map(|needle| rest.find(needle).map(|idx| (idx, *needle)))
            .min_by_key(|(idx, _)| *idx);

        match next {
            Some((0, needle)) => {
                parts.push((needle.to_owned(), true));
                rest = &rest[needle.len()..];
            }
            Some((idx, needle)) => {
                parts.push((rest[..idx].to_owned(), false));
                parts.push((needle.to_owned(), true));
                rest = &rest[idx + needle.len()..];
            }
            None => {
                parts.push((rest.to_owned(), false));
                break;
            }
        }
    }

    parts
}

pub(super) fn extract_icon_timestamp(path: &str, name: &str) -> String {
    let Some(stem) = Path::new(path).file_stem().and_then(|s| s.to_str()) else {
        return String::new();
    };
    let prefix = format!("{name}-");
    stem.strip_prefix(&prefix).unwrap_or_default().to_owned()
}

pub(super) fn build_icon_info(name: &str, previous_t: &str, current_t: &str) -> anyhow::Result<feat::IconInfo> {
    serde_json::from_value(serde_json::json!({
        "name": name,
        "previous_t": previous_t,
        "current_t": current_t,
    }))
    .map_err(anyhow::Error::from)
}

pub(super) fn display_file_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .and_then(|s| s.to_str())
        .map_or_else(|| path.to_owned(), str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_color_normalization_and_preview() {
        assert_eq!(normalize_hex_color("  "), Ok(None));
        assert_eq!(normalize_hex_color("#abc"), Ok(Some("#AABBCC".to_owned())));
        assert_eq!(normalize_hex_color("375ee7"), Ok(Some("#375EE7".to_owned())));
        assert_eq!(normalize_hex_color("#3c3c4399"), Ok(Some("#3C3C4399".to_owned())));
        assert!(normalize_hex_color("#12345").is_err());
        assert!(normalize_hex_color("#ZZZZZZ").is_err());

        assert!(parse_hex_color("#007AFF").is_some());
        assert!(parse_hex_color("#3C3C4399").is_some());
        assert!(parse_hex_color("#abc").is_some());
        assert!(parse_hex_color("not-a-color").is_none());
    }

    #[test]
    fn theme_patches_keep_everything_stored_with_the_theme() {
        let mine = ColorScheme {
            id: "custom:a".to_owned(),
            name: "Mine".to_owned(),
            dark: true,
            colors: [7; 10],
        };
        let stored = IVergeTheme {
            // Not a colour this form accepts, but still the user's data.
            primary_color: Some("rebeccapurple".into()),
            font_family: Some("Inter".into()),
            css_injection: Some("body {}".into()),
            custom_schemes: vec![mine],
            ..IVergeTheme::default()
        };
        let verge = |mode: &str| IVerge {
            theme_mode: Some(mode.into()),
            theme_setting: Some(stored.clone()),
            ..IVerge::default()
        };
        let snapshot = PreferencesSnapshot::from_verge(&verge("custom:a"));
        assert_eq!(snapshot.theme_mode, "custom:a");
        assert_eq!(snapshot.theme_setting(), stored);
        for (mode, shown) in [("moon", "moon"), ("custom:gone", "system"), ("system", "system")] {
            assert_eq!(PreferencesSnapshot::from_verge(&verge(mode)).theme_mode, shown);
        }
    }

    #[test]
    fn menu_order_deduplicates_and_appends_missing_routes() {
        let stored = vec![
            TriString::from("/settings"),
            TriString::from("/unknown"),
            TriString::from("/settings"),
            TriString::from("/proxies"),
        ];
        let resolved = resolve_menu_order(Some(&stored));
        assert_eq!(resolved.len(), NAV_ITEMS.len());
        assert_eq!(resolved[0], "/settings");
        assert_eq!(resolved[1], "/proxies");
        assert!(resolved.contains(&"/".to_owned()));
        assert!(!is_default_menu_order(&resolved));
        assert!(is_default_menu_order(&default_menu_order()));
    }

    #[test]
    fn hotkey_parsing_validation_and_serialization() {
        let raw = vec![
            TriString::from("open_or_close_dashboard,CTRL+ALT+D"),
            TriString::from("toggle_tun_mode,CTRL+SHIFT+T"),
            TriString::from("quit,CMD+Q"),
        ];
        let (map, extras) = parse_hotkeys_list(Some(&raw));
        assert_eq!(
            map.get("open_or_close_dashboard").map(String::as_str),
            Some("CTRL+ALT+D")
        );
        assert_eq!(extras, vec!["quit,CMD+Q".to_owned()]);
        assert_eq!(validate_hotkeys_map(&map), Ok(()));

        let mut dup = map.clone();
        dup.insert("clash_mode_rule", "ctrl+alt+d".to_owned());
        assert!(matches!(
            validate_hotkeys_map(&dup),
            Err(HotkeyValidationError::Duplicate { .. })
        ));

        let serialized = serialize_hotkeys_list(&map, &extras);
        assert!(serialized.iter().any(|s| s.as_str() == "quit,CMD+Q"));
        assert!(
            serialized
                .iter()
                .any(|s| s.as_str() == "open_or_close_dashboard,CTRL+ALT+D")
        );
    }

    #[test]
    fn web_ui_expansion_encodes_secret_and_validates_server() {
        let info = ClashInfo {
            mixed_port: 7897,
            socks_port: 7898,
            port: 7899,
            server: "127.0.0.1:9097".to_owned(),
            secret: Some("a b+c&d".to_owned()),
        };
        let url = expand_web_ui_url(
            "https://yacd.metacubex.one/?hostname=%host&port=%port&secret=%secret",
            Some(&info),
        );
        assert_eq!(
            url,
            Ok("https://yacd.metacubex.one/?hostname=127.0.0.1&port=9097&secret=a%20b%2Bc%26d".to_owned())
        );

        let bad_info = ClashInfo {
            server: "invalid".to_owned(),
            ..ClashInfo::default()
        };
        assert_eq!(
            expand_web_ui_url("https://example.com/?port=%port", Some(&bad_info)),
            Err(WebUiUrlError::InvalidServer("invalid".to_owned()))
        );
    }

    #[test]
    fn icon_timestamp_extraction() {
        assert_eq!(
            extract_icon_timestamp("/tmp/icons/common-1710000123.png", "common"),
            "1710000123"
        );
        assert_eq!(extract_icon_timestamp("/tmp/icons/other.png", "common"), "");
    }
}
