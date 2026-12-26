//! Every preference, described once. A line in one of the tables below is enough for a setting to
//! be shown, loaded, validated, saved and reverted.

use std::hash::{Hash, Hasher};

use gpui::SharedString;

use super::model::{NAV_ITEMS, SelectOption, is_valid_http_url};
use crate::{
    config::IVerge,
    feat::{latency, speed_test},
    ui::{
        format::template,
        locale::{t, tr_dynamic, validate_key as key},
    },
};

/// A switch, on or off by default.
#[derive(Clone, Copy)]
pub(super) struct Toggle {
    pub(super) key: &'static str,
    default: bool,
    get: fn(&IVerge) -> Option<bool>,
    pub(super) patch: fn(bool) -> IVerge,
}

impl Toggle {
    pub(super) fn value(self, verge: &IVerge) -> bool {
        (self.get)(verge).unwrap_or(self.default)
    }
}

macro_rules! toggle {
    ($field:ident, $default:literal) => {
        Toggle {
            key: stringify!($field),
            default: $default,
            get: |verge| verge.$field,
            patch: |on| IVerge {
                $field: Some(on),
                ..IVerge::default()
            },
        }
    };
}

#[derive(Clone, Copy)]
pub(super) enum Label {
    Text(&'static str),
    Key(&'static str),
    /// How long logs are kept.
    Days(&'static str),
}

impl Label {
    fn show(self) -> SharedString {
        match self {
            Self::Text(text) => text.into(),
            Self::Key(key) => tr_dynamic(key),
            Self::Days(days) => template(
                &t!("settings.modals.misc.options.autoLogClean.retainDays"),
                &[("{{n}}", days)],
            )
            .into(),
        }
    }
}

/// A stored value and what it is called.
type Choosable = (&'static str, Label);

const fn plain(value: &'static str, text: &'static str) -> Choosable {
    (value, Label::Text(text))
}

const fn keyed(value: &'static str, label: &'static str) -> Choosable {
    (value, Label::Key(key(label)))
}

const fn days(value: &'static str, days: &'static str) -> Choosable {
    (value, Label::Days(days))
}

/// One of a fixed list of values. A missing or unknown value reads as the default.
#[derive(Clone, Copy)]
pub(super) struct Choice {
    pub(super) key: &'static str,
    default: &'static str,
    options: &'static [Choosable],
    get: fn(&IVerge) -> Option<String>,
    pub(super) patch: fn(&str) -> IVerge,
}

impl Choice {
    pub(super) fn value(self, verge: &IVerge) -> &'static str {
        (self.get)(verge)
            .and_then(|stored| self.option(&stored))
            .unwrap_or(self.default)
    }

    pub(super) fn option(self, value: &str) -> Option<&'static str> {
        self.options
            .iter()
            .map(|(option, _)| *option)
            .find(|option| *option == value)
    }

    pub(super) fn options(self) -> Vec<SelectOption> {
        self.options
            .iter()
            .map(|(value, label)| SelectOption::new(*value, label.show()))
            .collect()
    }
}

macro_rules! choice {
    ($field:ident, $default:expr, $options:expr) => {
        choice!($field, $default, $options, |verge| verge
            .$field
            .as_ref()
            .map(ToString::to_string))
    };
    ($field:ident, $default:expr, $options:expr, $get:expr) => {
        Choice {
            key: stringify!($field),
            default: $default,
            options: $options,
            get: $get,
            patch: |value| IVerge {
                $field: value.parse().ok(),
                ..IVerge::default()
            },
        }
    };
}

/// Text that is saved on Enter and on blur.
#[derive(Clone, Copy)]
pub(super) struct Field {
    pub(super) key: &'static str,
    kind: Kind,
}

#[derive(Clone, Copy)]
enum Kind {
    /// Clamped to its range.
    Number {
        default: u64,
        min: u64,
        max: u64,
        get: fn(&IVerge) -> Option<u64>,
        patch: fn(u64, &IVerge) -> IVerge,
    },
    /// Empty text uses the default.
    Url {
        default: &'static str,
        get: fn(&IVerge) -> Option<&str>,
        patch: fn(&str) -> IVerge,
    },
}

impl PartialEq for Field {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

impl Eq for Field {}

impl Hash for Field {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.key.hash(state);
    }
}

impl Field {
    pub(super) fn text(self, verge: &IVerge) -> String {
        match self.kind {
            Kind::Number {
                default, min, max, get, ..
            } => get(verge).unwrap_or(default).clamp(min, max).to_string(),
            Kind::Url { get, .. } => get(verge).unwrap_or_default().to_owned(),
        }
    }

    pub(super) const fn placeholder(self) -> &'static str {
        match self.kind {
            Kind::Number { .. } => "",
            Kind::Url { default, .. } => default,
        }
    }

    fn range(self) -> String {
        match self.kind {
            Kind::Number { min, max, .. } => format!("{min}–{max}"),
            Kind::Url { .. } => String::new(),
        }
    }

    /// The change `raw` asks for, or `None` when it reads as the value already in `verge`.
    pub(super) fn parse(self, raw: &str, verge: &IVerge) -> Result<Option<IVerge>, SharedString> {
        let raw = raw.trim();
        let patch = match self.kind {
            Kind::Number { min, max, patch, .. } => {
                let value = raw
                    .parse::<u64>()
                    .map_err(|_| SharedString::from(format!("{} {}", t!("shared.validation.range"), self.range())))?;
                patch(value.clamp(min, max), verge)
            }
            Kind::Url { .. } if !raw.is_empty() && !is_valid_http_url(raw) => {
                return Err(t!("shared.validation.invalidUrl"));
            }
            Kind::Url { patch, .. } => patch(raw),
        };
        let mut next = verge.clone();
        next.patch_config(&patch);
        Ok((self.text(&next) != self.text(verge)).then_some(patch))
    }
}

macro_rules! number {
    ($field:ident, $default:expr, $min:expr, $max:expr) => {
        number!($field, $default, $min, $max, |_| IVerge::default())
    };
    ($field:ident, $default:expr, $min:expr, $max:expr, $rest:expr) => {
        Field {
            key: stringify!($field),
            kind: Kind::Number {
                default: $default,
                min: $min,
                max: $max,
                get: |verge| verge.$field.map(|value| value.try_into().unwrap_or_default()),
                patch: |value, verge| IVerge {
                    $field: value.try_into().ok(),
                    ..($rest)(verge)
                },
            },
        }
    };
}

macro_rules! url {
    ($field:ident, $default:expr) => {
        Field {
            key: stringify!($field),
            kind: Kind::Url {
                default: $default,
                get: |verge| verge.$field.as_deref(),
                patch: |value| IVerge {
                    $field: Some(value.into()),
                    ..IVerge::default()
                },
            },
        }
    };
}

/// The logger takes both limits at once and resets one missing from the patch.
fn log_limits(verge: &IVerge) -> IVerge {
    IVerge {
        app_log_max_size: LOG_MAX_SIZE.text(verge).parse().ok(),
        app_log_max_count: LOG_MAX_COUNT.text(verge).parse().ok(),
        ..IVerge::default()
    }
}

#[derive(Clone, Copy)]
pub(super) enum Control {
    Switch(Toggle),
    /// A dropdown of the given width.
    Select(Choice, f32),
    #[cfg(target_os = "macos")]
    Segmented(Choice),
    /// A short input with the key of its unit.
    Input(Field, f32, Option<&'static str>),
    /// An input that spans the row below its label.
    Wide(Field),
}

/// One row of a dialog.
#[derive(Clone, Copy)]
pub(super) struct Setting {
    pub(super) title: &'static str,
    hint: Option<&'static str>,
    pub(super) control: Control,
    show_range: bool,
    /// The row is hidden while this switch is off.
    pub(super) needs: Option<Toggle>,
}

impl Setting {
    const fn new(title: &'static str, control: Control) -> Self {
        Self {
            title: key(title),
            hint: None,
            control,
            show_range: false,
            needs: None,
        }
    }

    const fn hint(mut self, hint: &'static str) -> Self {
        self.hint = Some(key(hint));
        self
    }

    /// Describe the row with the numbers it accepts.
    const fn range(mut self) -> Self {
        self.show_range = true;
        self
    }

    const fn needs(mut self, toggle: Toggle) -> Self {
        self.needs = Some(toggle);
        self
    }

    pub(super) fn description(&self) -> Option<SharedString> {
        if let Control::Input(field, _, unit) = self.control
            && self.show_range
        {
            let unit = unit.map_or_default(tr_dynamic);
            return Some(format!("{} {unit}", field.range()).into());
        }
        self.hint.map(tr_dynamic)
    }
}

const fn switch(title: &'static str, toggle: Toggle) -> Setting {
    Setting::new(title, Control::Switch(toggle))
}

const fn select(title: &'static str, width: f32, choice: Choice) -> Setting {
    Setting::new(title, Control::Select(choice, width))
}

const fn input(title: &'static str, width: f32, unit: Option<&'static str>, field: Field) -> Setting {
    Setting::new(title, Control::Input(field, width, unit))
}

const MILLISECONDS: Option<&str> = Some(key("shared.units.milliseconds"));
const MINUTES: Option<&str> = Some(key("shared.units.minutes"));

// Settings with their own place on the Settings page.

pub(super) const AUTO_LAUNCH: Toggle = toggle!(enable_auto_launch, false);
pub(super) const SILENT_START: Toggle = toggle!(enable_silent_start, false);
pub(super) const START_WITHOUT_PROXY: Toggle = toggle!(start_without_system_proxy, false);

pub(super) const LANGUAGE: Choice = choice!(
    language,
    "en",
    &[
        plain("en", "English"),
        plain("ru", "Русский"),
        plain("zh", "简体中文"),
        plain("fa", "فارسی"),
        plain("tt", "Татар"),
        plain("id", "Bahasa Indonesia"),
        plain("ar", "العربية"),
        plain("ko", "한국어"),
        plain("tr", "Türkçe"),
        plain("de", "Deutsch"),
        plain("es", "Español"),
        plain("jp", "日本語"),
        plain("zhtw", "繁體中文"),
        plain("pt", "Português"),
        plain("vi", "Tiếng Việt"),
    ],
    |verge| Some(phoenix_i18n::current_language(verge.language.as_deref()).into_owned())
);
pub(super) const ENV_TYPE: Choice = choice!(
    env_type,
    if cfg!(windows) { "powershell" } else { "bash" },
    &[
        plain("bash", "Bash"),
        plain("fish", "Fish"),
        plain("nushell", "Nushell"),
        plain("cmd", "CMD"),
        plain("powershell", "PowerShell"),
    ]
);
pub(super) const START_PAGE: Choice = choice!(start_page, "/", &{
    let mut pages = [plain("", ""); NAV_ITEMS.len()];
    let mut index = 0;
    while index < pages.len() {
        let (path, label) = NAV_ITEMS[index];
        pages[index] = (path, Label::Key(label));
        index += 1;
    }
    pages
});
pub(super) const LOGO_ACTION: Choice = choice!(
    logo_action,
    "search",
    &[
        keyed("search", "layout.components.navigation.find"),
        keyed("theme", "settings.components.verge.basic.fields.themeMode"),
        keyed("home", "layout.components.navigation.tabs.home"),
        keyed("settings", "layout.components.navigation.tabs.settings"),
        (
            "none",
            // Only the Windows title bar is part of the sidebar.
            Label::Key(if cfg!(windows) {
                key("settings.components.verge.basic.logoOptions.moveWindow")
            } else {
                key("settings.components.verge.basic.trayOptions.disable")
            }),
        ),
    ]
);
#[cfg(not(target_os = "linux"))]
pub(super) const TRAY_EVENT: Choice = choice!(
    tray_event,
    "main_window",
    &[
        keyed(
            "main_window",
            "settings.components.verge.basic.trayOptions.showMainWindow"
        ),
        keyed("tray_menu", "settings.components.verge.basic.trayOptions.showTrayMenu"),
        keyed("system_proxy", "settings.sections.system.toggles.systemProxy"),
        keyed("tun_mode", "settings.sections.system.toggles.tunMode"),
        keyed("disable", "settings.components.verge.basic.trayOptions.disable"),
    ]
);

const OVERVIEW: &[Choice] = &[
    LANGUAGE,
    ENV_TYPE,
    START_PAGE,
    LOGO_ACTION,
    #[cfg(not(target_os = "linux"))]
    TRAY_EVENT,
];

// Lightweight mode

const AUTO_LIGHTWEIGHT: Toggle = toggle!(enable_auto_light_weight_mode, false);

pub(super) const LIGHTWEIGHT: &[Setting] = &[
    switch("settings.modals.liteMode.toggles.autoEnter", AUTO_LIGHTWEIGHT)
        .hint("settings.modals.liteMode.tooltips.autoEnter"),
    input(
        "settings.modals.liteMode.fields.delay",
        90.,
        MINUTES,
        number!(auto_light_weight_minutes, 10, 1, 1440),
    )
    .range()
    .needs(AUTO_LIGHTWEIGHT),
];

// Miscellaneous

const LOG_MAX_SIZE: Field = number!(app_log_max_size, 128, 1, 1_048_576, log_limits);
const LOG_MAX_COUNT: Field = number!(app_log_max_count, 8, 1, 1000, log_limits);

pub(super) const LOGGING: &[Setting] = &[
    select(
        "settings.modals.misc.fields.appLogLevel",
        140.,
        choice!(
            app_log_level,
            "warn",
            &[
                plain("trace", "Trace"),
                plain("debug", "Debug"),
                plain("info", "Info"),
                plain("warn", "Warn"),
                plain("error", "Error"),
                plain("silent", "Silent"),
            ],
            |verge| verge.app_log_level.as_deref().map(str::to_ascii_lowercase)
        ),
    ),
    input(
        "settings.modals.misc.fields.appLogMaxSize",
        100.,
        Some(key("shared.units.kilobytes")),
        LOG_MAX_SIZE,
    ),
    input(
        "settings.modals.misc.fields.appLogMaxCount",
        100.,
        Some(key("shared.units.files")),
        LOG_MAX_COUNT,
    ),
    select(
        "settings.modals.misc.fields.autoLogClean",
        160.,
        choice!(
            auto_log_clean,
            "0",
            &[
                keyed("0", "settings.modals.misc.options.autoLogClean.never"),
                days("1", "1"),
                days("2", "7"),
                days("3", "30"),
                days("4", "90"),
            ],
            |verge| verge.auto_log_clean.map(|value| value.clamp(0, 4).to_string())
        ),
    ),
];

pub(super) const BEHAVIOR: &[Setting] = &[
    switch(
        "settings.modals.misc.fields.trafficHistory",
        toggle!(enable_traffic_history, false),
    )
    .hint("connections.usage.privacy"),
    switch(
        "settings.modals.misc.fields.autoCloseConnections",
        toggle!(auto_close_connection, true),
    )
    .hint("settings.modals.misc.tooltips.autoCloseConnections"),
    switch(
        "settings.modals.misc.fields.autoSwitchSelectorGroup",
        toggle!(auto_switch_selector_group, true),
    )
    .hint("settings.modals.misc.tooltips.autoSwitchSelectorGroup"),
    switch(
        "settings.modals.misc.fields.enableBuiltinEnhanced",
        toggle!(enable_builtin_enhanced, true),
    )
    .hint("settings.modals.misc.tooltips.enableBuiltinEnhanced"),
    switch(
        "settings.modals.misc.fields.autoCheckUpdate",
        toggle!(auto_check_update, true),
    ),
    select(
        "settings.modals.misc.fields.proxyLayoutColumns",
        140.,
        choice!(
            proxy_layout_column,
            "6",
            &[
                keyed("6", "settings.modals.misc.options.proxyLayoutColumns.auto"),
                plain("1", "1"),
                plain("2", "2"),
                plain("3", "3"),
                plain("4", "4"),
                plain("5", "5"),
            ]
        ),
    ),
];

const AUTO_DELAY: Toggle = toggle!(enable_auto_delay_detection, false);

pub(super) const LATENCY: &[Setting] = &[
    Setting::new(
        "settings.modals.misc.fields.defaultLatencyTest",
        Control::Wide(url!(default_latency_test, "http://cp.cloudflare.com/generate_204")),
    )
    .hint("settings.modals.misc.tooltips.defaultLatencyTest"),
    input(
        "settings.modals.misc.fields.defaultLatencyTimeout",
        90.,
        MILLISECONDS,
        number!(default_latency_timeout, 10_000, 100, 30_000),
    ),
    input(
        "settings.modals.misc.fields.latencyConcurrency",
        90.,
        None,
        number!(
            latency_concurrency,
            latency::DEFAULT_CONCURRENCY as u64,
            latency::MIN_CONCURRENCY as u64,
            latency::MAX_CONCURRENCY as u64
        ),
    )
    .hint("settings.modals.misc.tooltips.latencyConcurrency"),
    switch("settings.modals.misc.fields.autoDelayDetection", AUTO_DELAY)
        .hint("settings.modals.misc.tooltips.autoDelayDetection"),
    input(
        "settings.modals.misc.fields.autoDelayDetectionInterval",
        90.,
        MINUTES,
        number!(auto_delay_detection_interval_minutes, 5, 1, 1440),
    )
    .range()
    .needs(AUTO_DELAY),
];

const SPEED_TEST: Toggle = toggle!(enable_speed_test, false);

pub(super) const SPEED: &[Setting] = &[
    switch("settings.modals.misc.fields.enableSpeedTest", SPEED_TEST)
        .hint("settings.modals.misc.tooltips.enableSpeedTest"),
    Setting::new(
        "settings.modals.misc.fields.speedTestUrl",
        Control::Wide(url!(speed_test_url, speed_test::DEFAULT_URL)),
    )
    .hint("settings.modals.misc.tooltips.speedTestUrl")
    .needs(SPEED_TEST),
];

// Hotkeys

pub(super) const GLOBAL_HOTKEY: Toggle = toggle!(enable_global_hotkey, true);

pub(super) const HOTKEY_OPTIONS: &[Setting] = &[switch(
    "settings.modals.hotkey.toggles.notification",
    toggle!(enable_hotkey_notification, true),
)];

// Layout

const HOVER_JUMP: Toggle = toggle!(enable_hover_jump_navigator, true);

pub(super) const DISPLAY: &[Setting] = &[
    switch(
        "settings.components.verge.layout.fields.trafficGraph",
        toggle!(traffic_graph, true),
    ),
    switch(
        "settings.components.verge.layout.fields.memoryUsage",
        toggle!(enable_memory_usage, true),
    ),
    switch(
        "settings.components.verge.layout.fields.pauseRenderTrafficStatsOnBlur",
        toggle!(pause_render_traffic_stats_on_blur, false),
    ),
    switch("settings.components.verge.layout.fields.hoverNavigator", HOVER_JUMP)
        .hint("settings.components.verge.layout.tooltips.hoverNavigator"),
    input(
        "settings.components.verge.layout.fields.hoverNavigatorDelay",
        90.,
        MILLISECONDS,
        number!(hover_jump_navigator_delay, 280, 0, 5000),
    )
    .range()
    .needs(HOVER_JUMP),
    select(
        "settings.components.verge.layout.fields.toastPosition",
        140.,
        choice!(
            notice_position,
            "top-right",
            &[
                keyed(
                    "top-right",
                    "settings.components.verge.layout.options.toastPosition.topRight"
                ),
                keyed(
                    "top-left",
                    "settings.components.verge.layout.options.toastPosition.topLeft"
                ),
                keyed(
                    "bottom-right",
                    "settings.components.verge.layout.options.toastPosition.bottomRight"
                ),
                keyed(
                    "bottom-left",
                    "settings.components.verge.layout.options.toastPosition.bottomLeft"
                ),
            ]
        ),
    ),
];

const MONOCHROME: Choosable = keyed("monochrome", "settings.components.verge.layout.options.icon.monochrome");
const COLORFUL: Choosable = keyed("colorful", "settings.components.verge.layout.options.icon.colorful");

pub(super) const NAVIGATION: &[Setting] = &[
    switch(
        "settings.components.verge.layout.fields.collapseNavBar",
        toggle!(collapse_navbar, false),
    ),
    select(
        "settings.components.verge.layout.fields.navIcon",
        140.,
        choice!(
            menu_icon,
            "monochrome",
            &[
                MONOCHROME,
                COLORFUL,
                keyed("disable", "settings.components.verge.layout.options.icon.disable"),
            ]
        ),
    ),
];

pub(super) const TRAY: &[Setting] = &[
    #[cfg(target_os = "macos")]
    Setting::new(
        "settings.components.verge.layout.fields.trayIcon",
        Control::Segmented(choice!(tray_icon, "monochrome", &[MONOCHROME, COLORFUL])),
    ),
    #[cfg(target_os = "macos")]
    switch(
        "settings.components.verge.layout.fields.enableTraySpeed",
        toggle!(enable_tray_speed, false),
    ),
    select(
        "settings.components.verge.layout.fields.proxyGroupsDisplayMode",
        140.,
        choice!(
            tray_proxy_groups_display_mode,
            "default",
            &[
                keyed(
                    "default",
                    "settings.components.verge.layout.options.proxyGroupsDisplayMode.default"
                ),
                keyed(
                    "inline",
                    "settings.components.verge.layout.options.proxyGroupsDisplayMode.inline"
                ),
                keyed(
                    "disable",
                    "settings.components.verge.layout.options.proxyGroupsDisplayMode.disable"
                ),
            ]
        ),
    ),
    switch(
        "settings.components.verge.layout.fields.showOutboundModesInline",
        toggle!(tray_inline_outbound_modes, false),
    ),
];

/// An icon the user can replace with a file of their own.
#[derive(Clone, Copy)]
pub(super) struct TrayIcon {
    /// Prefix of the stored file name.
    pub(super) name: &'static str,
    pub(super) title: &'static str,
    pub(super) custom: Toggle,
}

pub(super) const TRAY_ICONS: [TrayIcon; 3] = [
    TrayIcon {
        name: "common",
        title: key("settings.components.verge.layout.fields.commonTrayIcon"),
        custom: toggle!(common_tray_icon, false),
    },
    TrayIcon {
        name: "sysproxy",
        title: key("settings.components.verge.layout.fields.systemProxyTrayIcon"),
        custom: toggle!(sysproxy_tray_icon, false),
    },
    TrayIcon {
        name: "tun",
        title: key("settings.components.verge.layout.fields.tunTrayIcon"),
        custom: toggle!(tun_tray_icon, false),
    },
];

const DIALOGS: [&[Setting]; 9] = [
    LIGHTWEIGHT,
    LOGGING,
    BEHAVIOR,
    LATENCY,
    SPEED,
    HOTKEY_OPTIONS,
    DISPLAY,
    NAVIGATION,
    TRAY,
];

/// Settings that need a dropdown.
pub(super) fn choices() -> impl Iterator<Item = Choice> {
    let shown = DIALOGS
        .into_iter()
        .flatten()
        .filter_map(|setting| match setting.control {
            Control::Select(choice, _) => Some(choice),
            _ => None,
        });
    OVERVIEW.iter().copied().chain(shown)
}

/// Settings that need a text input.
pub(super) fn fields() -> impl Iterator<Item = Field> {
    DIALOGS
        .into_iter()
        .flatten()
        .filter_map(|setting| match setting.control {
            Control::Input(field, ..) | Control::Wide(field) => Some(field),
            _ => None,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toggles() -> impl Iterator<Item = Toggle> {
        let shown = DIALOGS
            .into_iter()
            .flatten()
            .filter_map(|setting| match setting.control {
                Control::Switch(toggle) => Some(toggle),
                _ => None,
            });
        [AUTO_LAUNCH, SILENT_START, START_WITHOUT_PROXY, GLOBAL_HOTKEY]
            .into_iter()
            .chain(TRAY_ICONS.map(|icon| icon.custom))
            .chain(shown)
    }

    #[test]
    fn every_setting_reads_back_what_it_saves() {
        let mut keys = std::collections::HashSet::new();
        for toggle in toggles() {
            assert!(keys.insert(toggle.key), "{}", toggle.key);
            for on in [true, false] {
                assert_eq!(toggle.value(&(toggle.patch)(on)), on, "{}", toggle.key);
            }
        }
        for choice in choices() {
            assert!(keys.insert(choice.key), "{}", choice.key);
            assert_eq!(choice.option(choice.default), Some(choice.default), "{}", choice.key);
            for (value, _) in choice.options {
                assert_eq!(choice.value(&(choice.patch)(value)), *value, "{}", choice.key);
            }
        }
        for field in fields() {
            assert!(keys.insert(field.key), "{}", field.key);
            let mut verge = IVerge::default();
            for raw in ["400", "500"] {
                let raw = match field.kind {
                    Kind::Number { min, max, .. } => raw.parse::<u64>().unwrap_or_default().clamp(min, max).to_string(),
                    Kind::Url { .. } => format!("https://example.com/{raw}"),
                };
                if let Ok(Some(patch)) = field.parse(&raw, &verge) {
                    verge.patch_config(&patch);
                }
                assert_eq!(field.text(&verge), raw, "{}", field.key);
            }
        }
    }

    #[test]
    fn missing_and_unknown_values_read_as_defaults() {
        let verge = IVerge {
            logo_action: Some("dance".into()),
            start_page: Some("/home".into()),
            env_type: Some("tcsh".into()),
            proxy_layout_column: Some(9),
            auto_log_clean: Some(70),
            app_log_level: Some("DEBUG".into()),
            auto_light_weight_minutes: Some(0),
            default_latency_timeout: Some(-5),
            ..IVerge::default()
        };
        let choice = |key: &str| choices().find(|choice| choice.key == key).map(|c| c.value(&verge));
        assert_eq!(choice("logo_action"), Some("search"));
        assert_eq!(choice("start_page"), Some("/"));
        assert_eq!(choice("env_type"), Some(ENV_TYPE.default));
        assert_eq!(choice("proxy_layout_column"), Some("6"));
        assert_eq!(choice("auto_log_clean"), Some("4"));
        assert_eq!(choice("app_log_level"), Some("debug"));
        assert_eq!(choice("tray_proxy_groups_display_mode"), Some("default"));
        let field = |key: &str| fields().find(|field| field.key == key).map(|f| f.text(&verge));
        assert_eq!(field("auto_light_weight_minutes").as_deref(), Some("1"));
        assert_eq!(field("default_latency_timeout").as_deref(), Some("100"));
        assert_eq!(field("hover_jump_navigator_delay").as_deref(), Some("280"));
    }

    #[test]
    fn typed_values_are_clamped_or_refused() {
        crate::ui::locale::select(Some("en"));
        let verge = IVerge::default();
        let parse = |key: &str, raw: &str| {
            let field = fields().find(|field| field.key == key)?;
            Some(field.parse(raw, &verge))
        };
        let minutes = parse("auto_light_weight_minutes", " 99999 ").and_then(|parsed| parsed.ok().flatten());
        assert_eq!(minutes.and_then(|patch| patch.auto_light_weight_minutes), Some(1440));
        // The default typed out is not a change.
        assert!(matches!(parse("auto_light_weight_minutes", "010"), Some(Ok(None))));
        assert!(matches!(parse("speed_test_url", ""), Some(Ok(None))));
        for (key, raw) in [
            ("auto_light_weight_minutes", "soon"),
            ("default_latency_timeout", ""),
            ("speed_test_url", "ftp://example.com"),
        ] {
            assert!(matches!(parse(key, raw), Some(Err(_))), "{key}");
        }
    }

    #[test]
    fn changing_one_log_limit_keeps_the_other() {
        let mut verge = IVerge::default();
        for (field, raw, count) in [(LOG_MAX_SIZE, "512", 8), (LOG_MAX_COUNT, "20", 20)] {
            let patch = field.parse(raw, &verge).ok().flatten().unwrap_or_default();
            assert_eq!(patch.app_log_max_size, Some(512));
            assert_eq!(patch.app_log_max_count, Some(count));
            verge.patch_config(&patch);
        }
    }
}
