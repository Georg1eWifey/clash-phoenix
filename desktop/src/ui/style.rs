use crate::config::IVerge;
use gpui::{App, Hsla, Styled as _, Svg, WindowAppearance, px, rgb, rgba, svg};
use gpui_component::{ActiveTheme as _, Theme, ThemeMode};

pub(super) const DEFAULT_FONT: &str = "Maple Mono NF";

/// Windows ships no country flags, so names show letters in their place.
#[cfg(windows)]
pub(super) const FLAG_FONT: &str = "Twemoji COLRv0";

pub(crate) fn install_fonts(cx: &App) {
    use std::borrow::Cow;
    #[cfg(windows)]
    if let Err(err) = cx.text_system().add_fonts(vec![Cow::Borrowed(include_bytes!(
        "../../assets/fonts/TwemojiFlags.ttf"
    ))]) {
        log::warn!("Failed to load the bundled flags: {err}");
    }
    if !cx
        .text_system()
        .all_font_names()
        .iter()
        .any(|name| name == DEFAULT_FONT)
        && let Err(err) = cx.text_system().add_fonts(vec![
            Cow::Borrowed(include_bytes!("../../assets/fonts/MapleMono-NF-Regular.ttf")),
            Cow::Borrowed(include_bytes!("../../assets/fonts/MapleMono-NF-Bold.ttf")),
        ])
    {
        log::warn!("Failed to load bundled Maple Mono NF: {err}");
    }
}

pub(super) fn icon(name: &'static str, size: f32, color: Hsla) -> Svg {
    svg()
        .path(format!("icons/{name}.svg"))
        .size(px(size))
        .flex_shrink_0()
        .text_color(color)
}

/// Official Rosé Pine values from https://rosepinetheme.com/en/palette/.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Palette {
    base: u32,
    pub(super) surface: u32,
    overlay: u32,
    muted: u32,
    subtle: u32,
    pub(super) text: u32,
    love: u32,
    gold: u32,
    rose: u32,
    pine: u32,
    foam: u32,
    iris: u32,
    highlight_low: u32,
    pub(super) highlight_med: u32,
    highlight_high: u32,
}
impl gpui::Global for Palette {}

impl Palette {
    pub(super) const MAIN: Self = Self {
        base: 0x191724,
        surface: 0x1f1d2e,
        overlay: 0x26233a,
        muted: 0x6e6a86,
        subtle: 0x908caa,
        text: 0xe0def4,
        love: 0xeb6f92,
        gold: 0xf6c177,
        rose: 0xebbcba,
        pine: 0x31748f,
        foam: 0x9ccfd8,
        iris: 0xc4a7e7,
        highlight_low: 0x21202e,
        highlight_med: 0x403d52,
        highlight_high: 0x524f67,
    };

    pub(super) const MOON: Self = Self {
        base: 0x232136,
        surface: 0x2a273f,
        overlay: 0x393552,
        muted: 0x6e6a86,
        subtle: 0x908caa,
        text: 0xe0def4,
        love: 0xeb6f92,
        gold: 0xf6c177,
        rose: 0xea9a97,
        pine: 0x3e8fb0,
        foam: 0x9ccfd8,
        iris: 0xc4a7e7,
        highlight_low: 0x2a283e,
        highlight_med: 0x44415a,
        highlight_high: 0x56526e,
    };

    pub(super) const DAWN: Self = Self {
        base: 0xfaf4ed,
        surface: 0xfffaf3,
        overlay: 0xf2e9e1,
        muted: 0x9893a5,
        subtle: 0x797593,
        text: 0x464261,
        love: 0xb4637a,
        gold: 0xea9d34,
        rose: 0xd7827e,
        pine: 0x286983,
        foam: 0x56949f,
        iris: 0x907aa9,
        highlight_low: 0xf4ede8,
        highlight_med: 0xdfdad9,
        highlight_high: 0xcecacd,
    };

    pub(super) fn current(cx: &App) -> Self {
        *cx.global::<Self>()
    }

    pub(super) const fn name(self) -> &'static str {
        match self.base {
            0xfaf4ed => "Rosé Pine Dawn",
            0x232136 => "Rosé Pine Moon",
            _ => "Rosé Pine",
        }
    }

    pub(super) const fn swatches(self) -> [u32; 6] {
        [self.love, self.gold, self.rose, self.pine, self.foam, self.iris]
    }
}

pub(super) fn canvas_color(cx: &App) -> Hsla {
    rgb(Palette::current(cx).base).into()
}

pub(super) fn paper(cx: &App) -> Hsla {
    cx.theme().sidebar
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ThemeColorField {
    PrimaryColor,
    SecondaryColor,
    PrimaryText,
    SecondaryText,
    InfoColor,
    WarningColor,
    ErrorColor,
    SuccessColor,
}

impl ThemeColorField {
    pub(super) const fn default_rgb(self, p: Palette) -> u32 {
        let dawn = p.base == Palette::DAWN.base;
        match self {
            Self::PrimaryColor => {
                if dawn {
                    p.love
                } else {
                    p.iris
                }
            }
            Self::SecondaryColor => p.rose,
            Self::PrimaryText => p.text,
            Self::SecondaryText => p.subtle,
            Self::InfoColor => {
                if dawn {
                    p.pine
                } else {
                    p.foam
                }
            }
            Self::WarningColor => p.gold,
            Self::ErrorColor => p.love,
            Self::SuccessColor => {
                if dawn {
                    p.pine
                } else {
                    p.foam
                }
            }
        }
    }

    pub(super) fn default_hex(self, p: Palette) -> String {
        format!("#{:06X}", self.default_rgb(p))
    }
}

/// Parse `#RGB`, `#RRGGBB`, or `#RRGGBBAA` (with optional leading `#`) into a GPUI `Hsla` preview.
pub(super) fn parse_hex_color(raw: &str) -> Option<Hsla> {
    let hex = raw.trim().trim_start_matches('#');
    match hex.len() {
        3 => {
            let bytes = hex.as_bytes();
            let expand = |b: u8| -> Option<u32> {
                let digit = (b as char).to_digit(16)?;
                Some((digit << 4) | digit)
            };
            let r = expand(bytes[0])?;
            let g = expand(bytes[1])?;
            let b = expand(bytes[2])?;
            Some(rgb((r << 16) | (g << 8) | b).into())
        }
        6 => u32::from_str_radix(hex, 16).ok().map(|v| rgb(v).into()),
        8 => u32::from_str_radix(hex, 16).ok().map(|v| rgba(v).into()),
        _ => None,
    }
}

/// Choose the more legible foreground for built-in and user-defined accent fills.
pub(super) fn on_color(color: Hsla) -> Hsla {
    let luminance = luminance(color.to_rgb());
    rgb(if luminance > 0.21 {
        Palette::MAIN.base
    } else {
        Palette::DAWN.surface
    })
    .into()
}

pub(super) fn luminance(rgb_color: gpui::Rgba) -> f32 {
    let linear = |v: f32| {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(rgb_color.r) + 0.7152 * linear(rgb_color.g) + 0.0722 * linear(rgb_color.b)
}

#[derive(Clone, Copy)]
pub(super) struct Scheme {
    pub palette: Palette,
    pub mode: ThemeMode,
    pub primary: Hsla,
    pub secondary: Hsla,
    pub foreground: Hsla,
    pub muted: Hsla,
    pub info: Hsla,
    pub danger: Hsla,
    pub warning: Hsla,
    pub success: Hsla,
}

impl Scheme {
    pub(super) fn resolve(config: &IVerge, system: ThemeMode) -> Self {
        let mode = match config.theme_mode.as_deref() {
            Some("dark" | "moon") => ThemeMode::Dark,
            Some("light") => ThemeMode::Light,
            _ => system,
        };
        let palette = if config.theme_mode.as_deref() == Some("moon") {
            Palette::MOON
        } else if mode.is_dark() {
            Palette::MAIN
        } else {
            Palette::DAWN
        };
        let custom = config.theme_setting.as_ref();
        let pick = |field: ThemeColorField, value: Option<&str>| {
            value
                .and_then(parse_hex_color)
                .unwrap_or_else(|| rgb(field.default_rgb(palette)).into())
        };
        Self {
            palette,
            mode,
            primary: pick(
                ThemeColorField::PrimaryColor,
                custom.and_then(|c| c.primary_color.as_deref()),
            ),
            secondary: pick(
                ThemeColorField::SecondaryColor,
                custom.and_then(|c| c.secondary_color.as_deref()),
            ),
            foreground: pick(
                ThemeColorField::PrimaryText,
                custom.and_then(|c| c.primary_text.as_deref()),
            ),
            muted: pick(
                ThemeColorField::SecondaryText,
                custom.and_then(|c| c.secondary_text.as_deref()),
            ),
            info: pick(ThemeColorField::InfoColor, custom.and_then(|c| c.info_color.as_deref())),
            danger: pick(
                ThemeColorField::ErrorColor,
                custom.and_then(|c| c.error_color.as_deref()),
            ),
            warning: pick(
                ThemeColorField::WarningColor,
                custom.and_then(|c| c.warning_color.as_deref()),
            ),
            success: pick(
                ThemeColorField::SuccessColor,
                custom.and_then(|c| c.success_color.as_deref()),
            ),
        }
    }
}

pub(super) fn apply(config: &IVerge, appearance: WindowAppearance, cx: &mut App) {
    super::locale::select(config.language.as_deref());
    let scheme = Scheme::resolve(config, appearance.into());
    let Scheme {
        palette: p,
        mode,
        primary,
        foreground,
        muted,
        ..
    } = scheme;
    cx.set_global(p);
    Theme::change(mode, None, cx);
    let custom = config.theme_setting.as_ref();
    Theme::update(cx, |theme| {
        let dark = theme.is_dark();
        let color = |value| Hsla::from(rgb(value));
        let paper = color(p.surface);
        theme.colors.background = color(p.surface);
        theme.colors.sidebar = paper;
        theme.colors.foreground = foreground;
        theme.colors.muted_foreground = muted;
        theme.colors.muted = color(p.overlay);
        theme.colors.border = color(p.highlight_med).opacity(0.73);
        theme.colors.input = color(p.highlight_high);
        theme.colors.caret = primary;
        theme.colors.primary = primary;
        theme.colors.primary_foreground = on_color(primary);
        theme.colors.secondary = scheme.secondary;
        theme.colors.info = scheme.info;
        theme.colors.danger = scheme.danger;
        theme.colors.warning = scheme.warning;
        theme.colors.success = scheme.success;
        theme.colors.chart_1 = theme.colors.info;
        theme.colors.chart_2 = theme.colors.secondary;
        theme.colors.chart_3 = color(p.iris);
        theme.colors.chart_4 = color(p.pine);
        theme.colors.chart_5 = theme.colors.warning;
        theme.colors.chart_grid = color(p.highlight_med);
        theme.colors.button_primary = primary;
        // Ghost buttons and unfilled controls draw directly over the page.
        theme.colors.secondary_foreground = foreground;
        // A ghost button that is switched on.
        theme.colors.secondary_active = primary.opacity(0.2);
        theme.colors.button_secondary = color(p.overlay);
        theme.colors.button_secondary_hover = color(p.highlight_med);
        theme.colors.button_secondary_active = color(p.highlight_high);
        theme.colors.button_secondary_foreground = foreground;
        theme.colors.button_primary_hover = primary.opacity(0.86);
        theme.colors.button_primary_active = primary.opacity(0.74);
        theme.colors.button_primary_foreground = on_color(primary);
        theme.colors.button_foreground = foreground;
        theme.colors.button = paper;
        theme.colors.button_hover = color(p.overlay);
        theme.colors.button_active = color(p.highlight_med);
        theme.colors.button_danger = theme.colors.danger;
        theme.colors.button_danger_foreground = on_color(theme.colors.danger);
        theme.colors.button_danger_active = theme.colors.danger.opacity(0.75);
        theme.colors.button_danger_hover = theme.colors.danger.opacity(0.88);
        theme.colors.button_success = theme.colors.success;
        theme.colors.button_success_foreground = on_color(theme.colors.success);
        theme.colors.button_info = theme.colors.info;
        theme.colors.button_info_foreground = on_color(theme.colors.info);
        theme.colors.button_warning = theme.colors.warning;
        theme.colors.button_warning_foreground = on_color(theme.colors.warning);
        theme.colors.progress_bar = primary;
        theme.colors.popover = color(if dark { p.overlay } else { p.surface });
        theme.colors.popover_foreground = foreground;
        theme.colors.list = theme.colors.background;
        theme.colors.list_even = color(p.highlight_low);
        theme.colors.list_head = paper;
        theme.colors.list_active = primary.opacity(0.14);
        theme.colors.list_hover = primary.opacity(0.13);
        theme.colors.list_active_border = primary.opacity(0.25);
        theme.colors.table = theme.colors.background;
        theme.colors.table_head = color(p.overlay);
        theme.colors.table_head_foreground = muted;
        theme.colors.table_row_border = foreground.opacity(0.085);
        theme.colors.table_hover = theme.colors.list_hover;
        theme.colors.table_active = theme.colors.list_active;
        theme.colors.table_active_border = theme.colors.list_active_border;
        theme.colors.table_even = color(p.highlight_low);
        theme.colors.selection = primary.opacity(0.23);
        theme.colors.accent = theme.colors.button_hover;
        theme.colors.accent_foreground = foreground;
        theme.colors.link = primary;
        theme.colors.ring = primary;
        theme.colors.switch = color(p.highlight_high);
        theme.colors.switch_thumb = color(if dark { p.text } else { p.surface });
        theme.colors.scrollbar = color(p.base);
        theme.colors.scrollbar_thumb = color(p.highlight_high);
        theme.colors.scrollbar_thumb_hover = color(p.muted);
        theme.font_size = px(16.);
        theme.radius = px(7.);
        theme.shadow = false;
        if let Some(family) = custom
            .and_then(|c| c.font_family.as_deref())
            .and_then(|list| list.split(',').next())
            .map(|s| s.trim().trim_matches('"'))
            .filter(|s| !s.is_empty())
        {
            theme.font_family = family.to_owned().into();
        } else {
            theme.font_family = DEFAULT_FONT.into();
        }
        theme.mono_font_family = DEFAULT_FONT.into();
    });
    super::brand::install(scheme, cx);
}
