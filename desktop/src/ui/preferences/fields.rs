//! Field descriptors binding snapshot values to Verge patches.

use crate::{
    config::IVerge,
    feat::{latency, speed_test},
    ui::kit,
};

use super::theme::scheme;

use super::model::{
    self, MAX_DELAY_INTERVAL_MINUTES, MAX_HOVER_DELAY_MS, MAX_LIGHTWEIGHT_MINUTES, MAX_LOG_MAX_COUNT,
    MAX_LOG_MAX_SIZE_KB, MIN_DELAY_INTERVAL_MINUTES, MIN_LIGHTWEIGHT_MINUTES, MIN_LOG_MAX_COUNT, MIN_LOG_MAX_SIZE_KB,
    PreferencesSnapshot, SelectOption, THEME_COLOR_DEFS,
};

macro_rules! toggles {
    ($($(#[$meta:meta])* $variant:ident => $field:ident),* $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub(super) enum Toggle {
            $($(#[$meta])* $variant),*
        }

        impl Toggle {
            pub(super) const fn key(self) -> &'static str {
                match self { $($(#[$meta])* Self::$variant => stringify!($field)),* }
            }

            pub(super) const fn get(self, snapshot: &PreferencesSnapshot) -> bool {
                match self { $($(#[$meta])* Self::$variant => snapshot.$field),* }
            }

            pub(super) const fn set(self, snapshot: &mut PreferencesSnapshot, value: bool) {
                match self { $($(#[$meta])* Self::$variant => snapshot.$field = value),* }
            }

            pub(super) fn payload(self, value: bool) -> IVerge {
                match self {
                    $($(#[$meta])* Self::$variant => IVerge { $field: Some(value), ..IVerge::default() }),*
                }
            }
        }
    };
}

toggles! {
    AutoLaunch => enable_auto_launch,
    SilentStart => enable_silent_start,
    StartWithoutProxy => start_without_system_proxy,
    AutoCheckUpdate => auto_check_update,
    AutoLightweight => enable_auto_light_weight_mode,
    TrafficHistory => enable_traffic_history,
    AutoCloseConnection => auto_close_connection,
    AutoSwitchSelector => auto_switch_selector_group,
    BuiltinEnhanced => enable_builtin_enhanced,
    HoverJump => enable_hover_jump_navigator,
    AutoDelay => enable_auto_delay_detection,
    GlobalHotkey => enable_global_hotkey,
    HotkeyNotification => enable_hotkey_notification,
    SpeedTest => enable_speed_test,
    TrafficGraph => traffic_graph,
    MemoryUsage => enable_memory_usage,
    GroupIcon => enable_group_icon,
    PauseOnBlur => pause_render_traffic_stats_on_blur,
    CollapseNavbar => collapse_navbar,
    TrayInlineModes => tray_inline_outbound_modes,
    #[cfg(target_os = "macos")]
    TraySpeed => enable_tray_speed,
}

/// Fields chosen from a fixed option list, rendered as a select or segmented control.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Choice {
    Language,
    EnvType,
    StartPage,
    LogoAction,
    AppLogLevel,
    AutoLogClean,
    #[cfg(not(target_os = "linux"))]
    TrayEvent,
    MenuIcon,
    NoticePosition,
    ProxyColumns,
    TrayProxyGroups,
    #[cfg(target_os = "macos")]
    TrayIcon,
}

impl Choice {
    /// Choices rendered through a dropdown (the rest use segmented buttons).
    pub(super) fn selects() -> Vec<Self> {
        #[allow(unused_mut, reason = "tray event is unavailable on Linux")]
        let mut list = vec![
            Self::Language,
            Self::EnvType,
            Self::StartPage,
            Self::LogoAction,
            Self::AppLogLevel,
            Self::AutoLogClean,
            Self::MenuIcon,
            Self::NoticePosition,
            Self::ProxyColumns,
            Self::TrayProxyGroups,
        ];
        #[cfg(not(target_os = "linux"))]
        list.push(Self::TrayEvent);
        list
    }

    pub(super) const fn key(self) -> &'static str {
        match self {
            Self::Language => "language",
            Self::EnvType => "env_type",
            Self::StartPage => "start_page",
            Self::LogoAction => "logo_action",
            Self::AppLogLevel => "app_log_level",
            Self::AutoLogClean => "auto_log_clean",
            #[cfg(not(target_os = "linux"))]
            Self::TrayEvent => "tray_event",
            Self::MenuIcon => "menu_icon",
            Self::NoticePosition => "notice_position",
            Self::ProxyColumns => "proxy_layout_column",
            Self::TrayProxyGroups => "tray_proxy_groups_display_mode",
            #[cfg(target_os = "macos")]
            Self::TrayIcon => "tray_icon",
        }
    }

    pub(super) fn options(self) -> Vec<SelectOption> {
        match self {
            Self::Language => model::language_options(),
            Self::EnvType => model::env_type_options(),
            Self::StartPage => model::start_page_options(),
            Self::LogoAction => model::logo_action_options(),
            Self::AppLogLevel => model::app_log_level_options(),
            Self::AutoLogClean => model::auto_log_clean_options(),
            #[cfg(not(target_os = "linux"))]
            Self::TrayEvent => model::tray_event_options(),
            Self::MenuIcon => model::menu_icon_options(),
            Self::NoticePosition => model::notice_position_options(),
            Self::ProxyColumns => model::proxy_layout_column_options(),
            Self::TrayProxyGroups => model::tray_proxy_groups_options(),
            #[cfg(target_os = "macos")]
            Self::TrayIcon => vec![
                SelectOption::new(
                    "monochrome",
                    kit::tr("settings.components.verge.layout.options.icon.monochrome", "Monochrome"),
                ),
                SelectOption::new(
                    "colorful",
                    kit::tr("settings.components.verge.layout.options.icon.colorful", "Colorful"),
                ),
            ],
        }
    }

    pub(super) fn get(self, s: &PreferencesSnapshot) -> String {
        match self {
            Self::Language => s.language.clone(),
            Self::EnvType => s.env_type.clone(),
            Self::StartPage => s.start_page.clone(),
            Self::LogoAction => s.logo_action.clone(),
            Self::AppLogLevel => s.app_log_level.clone(),
            Self::AutoLogClean => s.auto_log_clean.to_string(),
            #[cfg(not(target_os = "linux"))]
            Self::TrayEvent => s.tray_event.clone(),
            Self::MenuIcon => s.menu_icon.clone(),
            Self::NoticePosition => s.notice_position.clone(),
            Self::ProxyColumns => s.proxy_layout_column.to_string(),
            Self::TrayProxyGroups => s.tray_proxy_groups_display_mode.clone(),
            #[cfg(target_os = "macos")]
            Self::TrayIcon => s.tray_icon.clone(),
        }
    }

    pub(super) fn set(self, s: &mut PreferencesSnapshot, value: &str) {
        let owned = value.to_owned();
        match self {
            Self::Language => s.language = owned,
            Self::EnvType => s.env_type = owned,
            Self::StartPage => s.start_page = owned,
            Self::LogoAction => s.logo_action = owned,
            Self::AppLogLevel => s.app_log_level = owned,
            Self::AutoLogClean => {
                if let Ok(days) = value.parse() {
                    s.auto_log_clean = days;
                }
            }
            #[cfg(not(target_os = "linux"))]
            Self::TrayEvent => s.tray_event = owned,
            Self::MenuIcon => s.menu_icon = owned,
            Self::NoticePosition => s.notice_position = owned,
            Self::ProxyColumns => {
                if let Ok(columns) = value.parse() {
                    s.proxy_layout_column = columns;
                }
            }
            Self::TrayProxyGroups => s.tray_proxy_groups_display_mode = owned,
            #[cfg(target_os = "macos")]
            Self::TrayIcon => s.tray_icon = owned,
        }
    }

    pub(super) fn payload(self, value: &str) -> Option<IVerge> {
        let text = Some(value.into());
        Some(match self {
            Self::Language => IVerge {
                language: text,
                ..IVerge::default()
            },
            Self::EnvType => IVerge {
                env_type: text,
                ..IVerge::default()
            },
            Self::StartPage => IVerge {
                start_page: text,
                ..IVerge::default()
            },
            Self::LogoAction => IVerge {
                logo_action: text,
                ..IVerge::default()
            },
            Self::AppLogLevel => IVerge {
                app_log_level: text,
                ..IVerge::default()
            },
            Self::AutoLogClean => IVerge {
                auto_log_clean: Some(value.parse().ok()?),
                ..IVerge::default()
            },
            #[cfg(not(target_os = "linux"))]
            Self::TrayEvent => IVerge {
                tray_event: text,
                ..IVerge::default()
            },
            Self::MenuIcon => IVerge {
                menu_icon: text,
                ..IVerge::default()
            },
            Self::NoticePosition => IVerge {
                notice_position: text,
                ..IVerge::default()
            },
            Self::ProxyColumns => IVerge {
                proxy_layout_column: Some(value.parse().ok()?),
                ..IVerge::default()
            },
            Self::TrayProxyGroups => IVerge {
                tray_proxy_groups_display_mode: text,
                ..IVerge::default()
            },
            #[cfg(target_os = "macos")]
            Self::TrayIcon => IVerge {
                tray_icon: text,
                ..IVerge::default()
            },
        })
    }
}

/// Text inputs owned by the panes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum InputKey {
    LightweightMinutes,
    HoverDelay,
    DelayInterval,
    LatencyUrl,
    LatencyTimeout,
    LatencyConcurrency,
    SpeedTestUrl,
    LogMaxSize,
    LogMaxCount,
    ThemeColor(u8),
    FontFamily,
    SchemeFilter,
    SchemeName,
    SchemeHex,
    WebUi,
    TestName,
    TestUrl,
    TestIcon,
}

impl InputKey {
    pub(super) fn all() -> Vec<Self> {
        let mut keys = vec![
            Self::LightweightMinutes,
            Self::HoverDelay,
            Self::DelayInterval,
            Self::LatencyUrl,
            Self::LatencyTimeout,
            Self::LatencyConcurrency,
            Self::SpeedTestUrl,
            Self::LogMaxSize,
            Self::LogMaxCount,
            Self::FontFamily,
            Self::SchemeFilter,
            Self::SchemeName,
            Self::SchemeHex,
            Self::WebUi,
            Self::TestName,
            Self::TestUrl,
            Self::TestIcon,
        ];
        keys.extend((0..THEME_COLOR_DEFS.len()).map(|ix| Self::ThemeColor(ix as u8)));
        keys
    }

    pub(super) const fn is_theme(self) -> bool {
        matches!(self, Self::ThemeColor(_) | Self::FontFamily)
    }

    /// Single-value inputs persist on Enter and on blur.
    pub(super) const fn commits_on_blur(self) -> bool {
        matches!(
            self,
            Self::LightweightMinutes
                | Self::HoverDelay
                | Self::DelayInterval
                | Self::LatencyUrl
                | Self::LatencyTimeout
                | Self::LatencyConcurrency
                | Self::SpeedTestUrl
                | Self::LogMaxSize
                | Self::LogMaxCount
        )
    }

    /// `mode` and `dark` describe the scheme in use, whose colours an empty override keeps.
    pub(super) fn placeholder(self, mode: &str, dark: bool) -> String {
        match self {
            Self::LatencyUrl => model::DEFAULT_LATENCY_URL_PLACEHOLDER.to_owned(),
            Self::SpeedTestUrl => speed_test::DEFAULT_URL.to_owned(),
            Self::ThemeColor(ix) => scheme::override_default(mode, dark, usize::from(ix)),
            Self::SchemeFilter => kit::tr("settings.components.verge.theme.messages.search", "Search themes"),
            Self::FontFamily => crate::ui::style::DEFAULT_FONT.to_owned(),
            Self::WebUi => "https://example.com/?hostname=%host&port=%port&secret=%secret".to_owned(),
            Self::TestName => kit::tr("shared.labels.name", "Name"),
            Self::TestUrl => "https://www.example.com".to_owned(),
            Self::TestIcon => kit::tr("tests.modals.test.fields.icon", "Icon (URL or SVG, optional)"),
            _ => String::new(),
        }
    }

    /// Value the input mirrors from the snapshot; `None` for transient form inputs.
    pub(super) fn synced_value(self, s: &PreferencesSnapshot) -> Option<String> {
        Some(match self {
            Self::LightweightMinutes => s.auto_light_weight_minutes.to_string(),
            Self::HoverDelay => s.hover_jump_navigator_delay.to_string(),
            Self::DelayInterval => s.auto_delay_detection_interval_minutes.to_string(),
            Self::LatencyUrl => s.default_latency_test.clone(),
            Self::LatencyTimeout => s.default_latency_timeout.to_string(),
            Self::LatencyConcurrency => s.latency_concurrency.to_string(),
            Self::SpeedTestUrl => s.speed_test_url.clone(),
            Self::LogMaxSize => s.app_log_max_size.to_string(),
            Self::LogMaxCount => s.app_log_max_count.to_string(),
            Self::ThemeColor(ix) => {
                let def = THEME_COLOR_DEFS.get(usize::from(ix))?;
                s.theme_palette.color_str(def.field).to_owned()
            }
            Self::FontFamily => s.theme_palette.font_family.clone(),
            Self::SchemeFilter
            | Self::SchemeName
            | Self::SchemeHex
            | Self::WebUi
            | Self::TestName
            | Self::TestUrl
            | Self::TestIcon => return None,
        })
    }

    pub(super) const fn patch_key(self) -> &'static str {
        match self {
            Self::LightweightMinutes => "auto_light_weight_minutes",
            Self::HoverDelay => "hover_jump_navigator_delay",
            Self::DelayInterval => "auto_delay_detection_interval_minutes",
            Self::LatencyUrl => "default_latency_test",
            Self::LatencyTimeout => "default_latency_timeout",
            Self::LatencyConcurrency => "latency_concurrency",
            Self::SpeedTestUrl => "speed_test_url",
            Self::LogMaxSize => "app_log_max_size",
            Self::LogMaxCount => "app_log_max_count",
            Self::ThemeColor(_) | Self::FontFamily | Self::SchemeFilter | Self::SchemeName | Self::SchemeHex => {
                "theme_setting"
            }
            Self::WebUi => "web_ui_list",
            Self::TestName | Self::TestUrl | Self::TestIcon => "test_list",
        }
    }

    pub(super) fn copy(self, dst: &mut PreferencesSnapshot, src: &PreferencesSnapshot) {
        match self {
            Self::LightweightMinutes => dst.auto_light_weight_minutes = src.auto_light_weight_minutes,
            Self::HoverDelay => dst.hover_jump_navigator_delay = src.hover_jump_navigator_delay,
            Self::DelayInterval => {
                dst.auto_delay_detection_interval_minutes = src.auto_delay_detection_interval_minutes;
            }
            Self::LatencyUrl => dst.default_latency_test.clone_from(&src.default_latency_test),
            Self::LatencyTimeout => dst.default_latency_timeout = src.default_latency_timeout,
            Self::LatencyConcurrency => dst.latency_concurrency = src.latency_concurrency,
            Self::SpeedTestUrl => dst.speed_test_url.clone_from(&src.speed_test_url),
            Self::LogMaxSize => dst.app_log_max_size = src.app_log_max_size,
            Self::LogMaxCount => dst.app_log_max_count = src.app_log_max_count,
            Self::ThemeColor(_) | Self::FontFamily => dst.theme_palette.clone_from(&src.theme_palette),
            Self::SchemeFilter | Self::SchemeName | Self::SchemeHex => {}
            Self::WebUi => dst.web_ui_list.clone_from(&src.web_ui_list),
            Self::TestName | Self::TestUrl | Self::TestIcon => dst.test_list.clone_from(&src.test_list),
        }
    }

    /// Parse `raw` into the snapshot. `Ok(None)` means the normalized value did not change.
    pub(super) fn apply(self, s: &mut PreferencesSnapshot, raw: &str) -> Result<Option<IVerge>, String> {
        let invalid = |min: &dyn std::fmt::Display, max: &dyn std::fmt::Display| {
            format!(
                "{} {min}–{max}",
                kit::tr("shared.validation.range", "Enter a number between")
            )
        };
        let payload = match self {
            Self::LightweightMinutes => {
                let value = model::parse_u64_clamped(raw, MIN_LIGHTWEIGHT_MINUTES, MAX_LIGHTWEIGHT_MINUTES)
                    .ok_or_else(|| invalid(&MIN_LIGHTWEIGHT_MINUTES, &MAX_LIGHTWEIGHT_MINUTES))?;
                if value == s.auto_light_weight_minutes {
                    return Ok(None);
                }
                s.auto_light_weight_minutes = value;
                IVerge {
                    auto_light_weight_minutes: Some(value),
                    ..IVerge::default()
                }
            }
            Self::HoverDelay => {
                let value = model::parse_u64_clamped(raw, 0, MAX_HOVER_DELAY_MS)
                    .ok_or_else(|| invalid(&0, &MAX_HOVER_DELAY_MS))?;
                if value == s.hover_jump_navigator_delay {
                    return Ok(None);
                }
                s.hover_jump_navigator_delay = value;
                IVerge {
                    hover_jump_navigator_delay: Some(value),
                    ..IVerge::default()
                }
            }
            Self::DelayInterval => {
                let value = model::parse_u64_clamped(raw, MIN_DELAY_INTERVAL_MINUTES, MAX_DELAY_INTERVAL_MINUTES)
                    .ok_or_else(|| invalid(&MIN_DELAY_INTERVAL_MINUTES, &MAX_DELAY_INTERVAL_MINUTES))?;
                if value == s.auto_delay_detection_interval_minutes {
                    return Ok(None);
                }
                s.auto_delay_detection_interval_minutes = value;
                IVerge {
                    auto_delay_detection_interval_minutes: Some(value),
                    ..IVerge::default()
                }
            }
            Self::LatencyUrl => {
                let value = raw.trim();
                if !value.is_empty() && !model::is_valid_http_url(value) {
                    return Err(kit::tr("shared.validation.invalidUrl", "Enter a valid http(s) URL"));
                }
                if value == s.default_latency_test {
                    return Ok(None);
                }
                s.default_latency_test = value.to_owned();
                IVerge {
                    default_latency_test: Some(value.into()),
                    ..IVerge::default()
                }
            }
            Self::LatencyTimeout => {
                let value = model::parse_latency_timeout(raw)
                    .ok_or_else(|| invalid(&model::MIN_LATENCY_TIMEOUT_MS, &model::MAX_LATENCY_TIMEOUT_MS))?;
                if value == s.default_latency_timeout {
                    return Ok(None);
                }
                s.default_latency_timeout = value;
                IVerge {
                    default_latency_timeout: Some(value),
                    ..IVerge::default()
                }
            }
            Self::LatencyConcurrency => {
                let (min, max) = (latency::MIN_CONCURRENCY, latency::MAX_CONCURRENCY);
                let value = model::parse_u64_clamped(raw, min.into(), max.into())
                    .and_then(|value| u16::try_from(value).ok())
                    .ok_or_else(|| invalid(&min, &max))?;
                if value == s.latency_concurrency {
                    return Ok(None);
                }
                s.latency_concurrency = value;
                IVerge {
                    latency_concurrency: Some(value),
                    ..IVerge::default()
                }
            }
            Self::SpeedTestUrl => {
                let value = raw.trim();
                if !value.is_empty() && !model::is_valid_http_url(value) {
                    return Err(kit::tr("shared.validation.invalidUrl", "Enter a valid http(s) URL"));
                }
                if value == s.speed_test_url {
                    return Ok(None);
                }
                s.speed_test_url = value.to_owned();
                IVerge {
                    speed_test_url: Some(value.into()),
                    ..IVerge::default()
                }
            }
            Self::LogMaxSize => {
                let value = model::parse_u64_clamped(raw, MIN_LOG_MAX_SIZE_KB, MAX_LOG_MAX_SIZE_KB)
                    .ok_or_else(|| invalid(&MIN_LOG_MAX_SIZE_KB, &MAX_LOG_MAX_SIZE_KB))?;
                if value == s.app_log_max_size {
                    return Ok(None);
                }
                s.app_log_max_size = value;
                IVerge {
                    app_log_max_size: Some(value),
                    // The logger takes both limits at once and resets one missing from the patch.
                    app_log_max_count: Some(s.app_log_max_count),
                    ..IVerge::default()
                }
            }
            Self::LogMaxCount => {
                let value = model::parse_usize_clamped(raw, MIN_LOG_MAX_COUNT, MAX_LOG_MAX_COUNT)
                    .ok_or_else(|| invalid(&MIN_LOG_MAX_COUNT, &MAX_LOG_MAX_COUNT))?;
                if value == s.app_log_max_count {
                    return Ok(None);
                }
                s.app_log_max_count = value;
                IVerge {
                    app_log_max_size: Some(s.app_log_max_size),
                    app_log_max_count: Some(value),
                    ..IVerge::default()
                }
            }
            Self::ThemeColor(_)
            | Self::FontFamily
            | Self::SchemeFilter
            | Self::SchemeName
            | Self::SchemeHex
            | Self::WebUi
            | Self::TestName
            | Self::TestUrl
            | Self::TestIcon => return Ok(None),
        };
        Ok(Some(payload))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changing_one_log_limit_keeps_the_other() {
        let mut snapshot = PreferencesSnapshot::default();
        for (key, raw) in [(InputKey::LogMaxSize, "512"), (InputKey::LogMaxCount, "20")] {
            let patch = key.apply(&mut snapshot, raw).ok().flatten().unwrap_or_default();
            assert_eq!(patch.app_log_max_size, Some(512));
            assert_eq!(patch.app_log_max_count, Some(snapshot.app_log_max_count));
        }
        assert_eq!(snapshot.app_log_max_count, 20);
    }
}
