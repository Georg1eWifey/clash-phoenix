mod presets;

use crate::config::{ColorScheme, IVerge, IVergeTheme};
use gpui::{App, Hsla, Styled as _, Svg, WindowAppearance, px, rgb, rgba, svg};
use gpui_component::{ActiveTheme as _, Theme, ThemeMode, highlighter::SyntaxColors};
use phoenix_logging::{Type, logging};
use std::sync::Arc;

pub(super) fn presets() -> &'static [ColorScheme] {
    presets::all()
}

pub(super) const DEFAULT_FONT: &str = "Maple Mono NF";

pub(super) const TEXT_XS: f32 = 11.;
pub(super) const TEXT_SM: f32 = 12.;
pub(super) const TEXT_MD: f32 = 13.;
pub(super) const TEXT_LG: f32 = 15.;
pub(super) const TEXT_TITLE: f32 = 20.;
pub(super) const RADIUS_SM: f32 = 6.;
pub(super) const RADIUS_MD: f32 = 8.;
pub(super) const RADIUS_LG: f32 = 12.;
pub(super) const RADIUS_PILL: f32 = 999.;

/// Windows ships no country flags, so names show letters in their place.
#[cfg(windows)]
pub(super) const FLAG_FONT: &str = "Twemoji COLRv0";

pub(super) fn inflate(bytes: &[u8]) -> std::io::Result<Vec<u8>> {
    use std::io::Read as _;
    let mut decoder = flate2::read::DeflateDecoder::new(bytes);
    let mut out = Vec::new();
    decoder.read_to_end(&mut out)?;
    Ok(out)
}

fn inflate_font(bytes: &[u8], label: &str) -> Option<std::borrow::Cow<'static, [u8]>> {
    match inflate(bytes) {
        Ok(decompressed) => Some(std::borrow::Cow::Owned(decompressed)),
        Err(err) => {
            logging!(warn, Type::Window, "Failed to decompress {label}: {err}");
            None
        }
    }
}

pub(crate) fn install_fonts(cx: &App) {
    #[cfg(windows)]
    if let Some(flags) = inflate_font(
        include_bytes!(concat!(env!("OUT_DIR"), "/twemoji_flags.deflate")),
        "the bundled flags",
    ) && let Err(err) = cx.text_system().add_fonts(vec![flags])
    {
        logging!(warn, Type::Window, "Failed to load the bundled flags: {err}");
    }
    if !cx
        .text_system()
        .all_font_names()
        .iter()
        .any(|name| name == DEFAULT_FONT)
        && let (Some(regular), Some(bold)) = (
            inflate_font(
                include_bytes!(concat!(env!("OUT_DIR"), "/maple_regular.deflate")),
                "bundled Maple Mono NF Regular",
            ),
            inflate_font(
                include_bytes!(concat!(env!("OUT_DIR"), "/maple_bold.deflate")),
                "bundled Maple Mono NF Bold",
            ),
        )
        && let Err(err) = cx.text_system().add_fonts(vec![regular, bold])
    {
        logging!(warn, Type::Window, "Failed to load bundled Maple Mono NF: {err}");
    }
}

/// The default font has no Chinese, Japanese or Korean characters. Left alone, Windows picks a font
/// for each of them by the system language, so one word can mix a Japanese and a Chinese font.
/// Name the font of the interface language instead, then one that covers the rest.
#[cfg(windows)]
pub(crate) fn apply_fallback_fonts(root: &mut impl gpui::Styled) {
    const WIDEST: &str = "Microsoft YaHei UI";
    let own = match super::locale::language().as_str() {
        "zhtw" => Some("Microsoft JhengHei UI"),
        "jp" => Some("Yu Gothic UI"),
        "ko" => Some("Malgun Gothic"),
        _ => None,
    };
    // Every font listed here delays the first frame.
    let fonts = own.into_iter().chain([WIDEST]).map(str::to_owned).collect();
    root.text_style().font_fallbacks = Some(gpui::FontFallbacks::from_fonts(fonts));
}

#[cfg(not(windows))]
pub(crate) const fn apply_fallback_fonts(_: &mut impl gpui::Styled) {}

pub(super) fn icon(name: &'static str, size: f32, color: Hsla) -> Svg {
    svg()
        .path(format!("icons/{name}.svg"))
        .size(px(size))
        .flex_shrink_0()
        .text_color(color)
}

/// Resolved colour palette used across application chrome, surfaces and icons.
///
/// Built-in Rosé Pine constants hold official values from
/// https://rosepinetheme.com/en/palette/; other presets and custom schemes
/// derive intermediate surface and border steps from their ten base colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Palette {
    dark: bool,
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
    primary: u32,
    info: u32,
    success: u32,
    highlight_low: u32,
    pub(super) highlight_med: u32,
    highlight_high: u32,
}
impl gpui::Global for Palette {}

impl Palette {
    pub(super) const MAIN: Self = Self {
        dark: true,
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
        primary: 0xc4a7e7,
        info: 0x9ccfd8,
        success: 0x9ccfd8,
        highlight_low: 0x21202e,
        highlight_med: 0x403d52,
        highlight_high: 0x524f67,
    };

    pub(super) const MOON: Self = Self {
        dark: true,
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
        primary: 0xc4a7e7,
        info: 0x9ccfd8,
        success: 0x9ccfd8,
        highlight_low: 0x2a283e,
        highlight_med: 0x44415a,
        highlight_high: 0x56526e,
    };

    pub(super) const DAWN: Self = Self {
        dark: false,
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
        primary: 0xb4637a,
        info: 0x286983,
        success: 0x286983,
        highlight_low: 0xf4ede8,
        highlight_med: 0xdfdad9,
        highlight_high: 0xcecacd,
    };

    fn from_colors(dark: bool, raw: [u32; 10]) -> Self {
        let [
            base,
            surface,
            primary,
            secondary,
            text,
            muted_text,
            info,
            warning,
            error,
            success,
        ] = raw.map(|color| color & 0x00ff_ffff);
        let ink = if contrast_ratio(rgb(text), rgb(surface)) >= 3.0 {
            text
        } else if dark {
            0xffffff
        } else {
            0x000000
        };
        let step = |amount: f32| blend_rgb(surface, ink, amount);
        Self {
            dark,
            base,
            surface,
            overlay: step(if dark { 0.075 } else { 0.07 }),
            muted: step(0.42),
            subtle: muted_text,
            text,
            love: error,
            gold: warning,
            rose: secondary,
            pine: success,
            foam: info,
            iris: primary,
            primary,
            info,
            success,
            highlight_low: step(if dark { 0.035 } else { 0.04 }),
            highlight_med: step(if dark { 0.17 } else { 0.16 }),
            highlight_high: step(if dark { 0.27 } else { 0.24 }),
        }
    }

    pub(super) fn current(cx: &App) -> Self {
        *cx.global::<Self>()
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
        match self {
            Self::PrimaryColor => p.primary,
            Self::SecondaryColor => p.rose,
            Self::PrimaryText => p.text,
            Self::SecondaryText => p.subtle,
            Self::InfoColor => p.info,
            Self::WarningColor => p.gold,
            Self::ErrorColor => p.love,
            Self::SuccessColor => p.success,
        }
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

/// Choose a legible foreground for a filled chip in the active palette.
pub(super) fn on_color(color: Hsla, cx: &App) -> Hsla {
    on_accent(color, Palette::current(cx))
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

fn contrast_ratio(a: gpui::Rgba, b: gpui::Rgba) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn blend_rgb(from: u32, to: u32, amount: f32) -> u32 {
    let t = amount.clamp(0.0, 1.0);
    let mix = |shift: u32| {
        let a = ((from >> shift) & 0xff) as f32;
        let b = ((to >> shift) & 0xff) as f32;
        (a + (b - a) * t).round().clamp(0.0, 255.0) as u32
    };
    (mix(16) << 16) | (mix(8) << 8) | mix(0)
}

/// Below this, a palette's own ink on a filled accent gives way to black or white. Rosé Pine Dawn
/// puts cream on rose at 4.04:1, and black there would break its look for little gain.
const MIN_ACCENT_CONTRAST: f32 = 4.0;

/// Use the active palette's own dark or light ink on a filled accent while it stays readable.
fn on_accent(color: Hsla, p: Palette) -> Hsla {
    let bg = color.to_rgb();
    let better = |a: u32, b: u32| {
        if contrast_ratio(rgb(a), bg) >= contrast_ratio(rgb(b), bg) {
            a
        } else {
            b
        }
    };
    let ink = if p.dark {
        better(p.base, p.text)
    } else {
        better(p.text, p.surface)
    };
    rgb(if contrast_ratio(rgb(ink), bg) >= MIN_ACCENT_CONTRAST {
        ink
    } else {
        better(0x000000, 0xffffff)
    })
    .into()
}

fn find_custom_scheme<'a>(mode_id: &str, theme_setting: Option<&'a IVergeTheme>) -> Option<&'a ColorScheme> {
    theme_setting?.custom_schemes.iter().find(|scheme| scheme.id == mode_id)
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
    fn from_palette(palette: Palette) -> Self {
        let mode = if palette.dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        };
        Self {
            palette,
            mode,
            primary: rgb(palette.primary).into(),
            secondary: rgb(palette.rose).into(),
            foreground: rgb(palette.text).into(),
            muted: rgb(palette.subtle).into(),
            info: rgb(palette.info).into(),
            danger: rgb(palette.love).into(),
            warning: rgb(palette.gold).into(),
            success: rgb(palette.success).into(),
        }
    }

    fn legacy(palette: Palette, mode: ThemeMode, custom: Option<&IVergeTheme>) -> Self {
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

    pub(super) fn resolve(config: &IVerge, system: ThemeMode) -> Self {
        let custom = config.theme_setting.as_ref();
        let system_default = || {
            Self::legacy(
                if system.is_dark() { Palette::MAIN } else { Palette::DAWN },
                system,
                custom,
            )
        };
        match config.theme_mode.as_deref() {
            None | Some("" | "system") => system_default(),
            Some("dark") => Self::legacy(Palette::MAIN, ThemeMode::Dark, custom),
            Some("light") => Self::legacy(Palette::DAWN, ThemeMode::Light, custom),
            Some("moon") => Self::legacy(Palette::MOON, ThemeMode::Dark, custom),
            Some(id) => {
                if let Some(scheme) = find_custom_scheme(id, custom) {
                    Self::from_palette(Palette::from_colors(scheme.dark, scheme.colors))
                } else if let Some(preset) = presets::find(id) {
                    Self::from_palette(Palette::from_colors(preset.dark, preset.colors))
                } else {
                    system_default()
                }
            }
        }
    }
}

/// Colours for the YAML and JavaScript editors. The component library ships one set per mode.
fn syntax_colors(scheme: &Scheme) -> SyntaxColors {
    let groups: [(Hsla, &[&str]); 7] = [
        (
            scheme.muted,
            &["comment", "comment.doc", "hint", "predictive", "punctuation"],
        ),
        (
            scheme.primary,
            &["keyword", "tag", "title", "preproc", "label", "property", "link_text"],
        ),
        (
            scheme.success,
            &["string", "text.literal", "text.code.span", "link_uri"],
        ),
        (scheme.warning, &["number", "boolean", "constant", "enum", "variant"]),
        (scheme.info, &["function", "type", "attribute", "constructor"]),
        (
            scheme.secondary,
            &["string.escape", "string.regex", "string.special", "variable.special"],
        ),
        (scheme.foreground, &["variable", "operator", "embedded", "primary"]),
    ];
    let styles: serde_json::Map<_, _> = groups
        .into_iter()
        .flat_map(|(color, names)| {
            let style = serde_json::json!({ "color": color.to_rgb() });
            names.iter().map(move |name| ((*name).to_owned(), style.clone()))
        })
        .collect();
    serde_json::from_value(styles.into()).unwrap_or_default()
}

fn populate_theme(scheme: Scheme, font_family: Option<&str>, theme: &mut Theme) {
    let Scheme {
        palette: p,
        mode,
        primary,
        secondary,
        foreground,
        muted,
        info,
        danger,
        warning,
        success,
    } = scheme;
    let dark = mode.is_dark();
    let color = |value| Hsla::from(rgb(value));
    let paper = color(p.surface);
    let overlay = color(p.overlay);
    let border = color(p.highlight_med).opacity(0.73);
    let on_primary = on_accent(primary, p);
    let on_danger = on_accent(danger, p);
    let on_success = on_accent(success, p);
    let on_info = on_accent(info, p);
    let on_warning = on_accent(warning, p);

    theme.colors.background = paper;
    theme.colors.sidebar = paper;
    theme.colors.sidebar_foreground = foreground;
    theme.colors.sidebar_border = border;
    theme.colors.sidebar_accent = overlay;
    theme.colors.sidebar_accent_foreground = foreground;
    theme.colors.sidebar_primary = primary;
    theme.colors.sidebar_primary_foreground = on_primary;
    theme.colors.foreground = foreground;
    theme.colors.muted_foreground = muted;
    theme.colors.muted = overlay;
    theme.colors.border = border;
    theme.colors.input = color(p.highlight_high);
    theme.colors.caret = primary;
    theme.colors.primary = primary;
    theme.colors.primary_hover = primary.opacity(0.86);
    theme.colors.primary_active = primary.opacity(0.74);
    theme.colors.primary_foreground = on_primary;
    theme.colors.secondary = secondary;
    theme.colors.secondary_hover = color(p.highlight_med);
    // Ghost buttons and unfilled controls draw directly over the page.
    theme.colors.secondary_foreground = foreground;
    // A ghost button that is switched on.
    theme.colors.secondary_active = primary.opacity(0.2);
    theme.colors.info = info;
    theme.colors.info_hover = info.opacity(0.88);
    theme.colors.info_active = info.opacity(0.75);
    theme.colors.info_foreground = on_info;
    theme.colors.danger = danger;
    theme.colors.danger_hover = danger.opacity(0.88);
    theme.colors.danger_active = danger.opacity(0.75);
    theme.colors.danger_foreground = on_danger;
    theme.colors.warning = warning;
    theme.colors.warning_hover = warning.opacity(0.88);
    theme.colors.warning_active = warning.opacity(0.75);
    theme.colors.warning_foreground = on_warning;
    theme.colors.success = success;
    theme.colors.success_hover = success.opacity(0.88);
    theme.colors.success_active = success.opacity(0.75);
    theme.colors.success_foreground = on_success;

    theme.colors.chart_1 = info;
    theme.colors.chart_2 = secondary;
    theme.colors.chart_3 = color(p.iris);
    theme.colors.chart_4 = color(p.pine);
    theme.colors.chart_5 = warning;
    theme.colors.chart_bullish = success;
    theme.colors.chart_bearish = danger;
    theme.colors.chart_grid = color(p.highlight_med);

    theme.colors.button_primary = primary;
    theme.colors.button_primary_hover = primary.opacity(0.86);
    theme.colors.button_primary_active = primary.opacity(0.74);
    theme.colors.button_primary_foreground = on_primary;
    theme.colors.button_secondary = overlay;
    theme.colors.button_secondary_hover = color(p.highlight_med);
    theme.colors.button_secondary_active = color(p.highlight_high);
    theme.colors.button_secondary_foreground = foreground;
    theme.colors.button_foreground = foreground;
    theme.colors.button = paper;
    theme.colors.button_hover = overlay;
    theme.colors.button_active = color(p.highlight_med);
    theme.colors.button_danger = danger;
    theme.colors.button_danger_foreground = on_danger;
    theme.colors.button_danger_active = danger.opacity(0.75);
    theme.colors.button_danger_hover = danger.opacity(0.88);
    theme.colors.button_success = success;
    theme.colors.button_success_foreground = on_success;
    theme.colors.button_success_hover = success.opacity(0.88);
    theme.colors.button_success_active = success.opacity(0.75);
    theme.colors.button_info = info;
    theme.colors.button_info_foreground = on_info;
    theme.colors.button_info_hover = info.opacity(0.88);
    theme.colors.button_info_active = info.opacity(0.75);
    theme.colors.button_warning = warning;
    theme.colors.button_warning_foreground = on_warning;
    theme.colors.button_warning_hover = warning.opacity(0.88);
    theme.colors.button_warning_active = warning.opacity(0.75);

    theme.colors.progress_bar = primary;
    theme.colors.popover = color(if dark { p.overlay } else { p.surface });
    theme.colors.popover_foreground = foreground;
    theme.colors.accordion = paper;
    theme.colors.group_box = overlay;
    theme.colors.group_box_foreground = foreground;
    theme.colors.description_list_label = overlay;
    theme.colors.description_list_label_foreground = muted;
    theme.colors.overlay = if dark {
        color(blend_rgb(0x000000, p.base, 0.35)).opacity(0.42)
    } else {
        color(blend_rgb(0x000000, p.text, 0.35)).opacity(0.14)
    };
    theme.colors.title_bar = paper;
    theme.colors.title_bar_border = border;
    theme.colors.status_bar = paper;
    theme.colors.status_bar_border = border;
    theme.colors.window_border = border;

    theme.colors.list = paper;
    theme.colors.list_even = color(p.highlight_low);
    theme.colors.list_head = paper;
    theme.colors.list_active = primary.opacity(0.14);
    theme.colors.list_hover = primary.opacity(0.13);
    theme.colors.list_active_border = primary.opacity(0.25);
    theme.colors.list_highlight_foreground = primary;
    theme.colors.table = paper;
    theme.colors.table_head = overlay;
    theme.colors.table_head_foreground = muted;
    theme.colors.table_foot = overlay;
    theme.colors.table_foot_foreground = muted;
    theme.colors.table_row_border = foreground.opacity(0.085);
    theme.colors.table_hover = theme.colors.list_hover;
    theme.colors.table_active = theme.colors.list_active;
    theme.colors.table_active_border = theme.colors.list_active_border;
    theme.colors.table_even = color(p.highlight_low);

    theme.colors.selection = primary.opacity(0.23);
    // The highlighted item of a menu. Dark menus are drawn on `overlay` themselves.
    theme.colors.accent = if dark { primary.opacity(0.2) } else { overlay };
    theme.colors.accent_foreground = foreground;
    theme.colors.link = primary;
    theme.colors.link_hover = primary.opacity(0.82);
    theme.colors.link_active = primary.opacity(0.70);
    theme.colors.ring = primary;
    theme.colors.drag_border = primary;
    theme.colors.drop_target = primary.opacity(0.18);
    theme.colors.skeleton = overlay;
    theme.colors.slider_bar = primary;
    theme.colors.slider_thumb = paper;
    theme.colors.switch = color(p.highlight_high);
    theme.colors.switch_thumb = if dark && luminance(primary.to_rgb()) > 0.65 {
        color(p.base)
    } else {
        color(if dark { p.text } else { p.surface })
    };
    theme.colors.tab = gpui::transparent_black();
    theme.colors.tab_foreground = muted;
    theme.colors.tab_active = paper;
    theme.colors.tab_active_foreground = foreground;
    theme.colors.tab_bar = overlay;
    theme.colors.tab_bar_segmented = overlay;
    theme.colors.scrollbar = color(p.base);
    theme.colors.scrollbar_thumb = color(p.highlight_high);
    theme.colors.scrollbar_thumb_hover = color(p.muted);

    theme.colors.red = danger;
    theme.colors.red_light = danger.opacity(0.75);
    theme.colors.green = success;
    theme.colors.green_light = success.opacity(0.75);
    theme.colors.blue = info;
    theme.colors.blue_light = info.opacity(0.75);
    theme.colors.yellow = warning;
    theme.colors.yellow_light = warning.opacity(0.75);
    theme.colors.magenta = primary;
    theme.colors.magenta_light = primary.opacity(0.75);
    theme.colors.cyan = secondary;
    theme.colors.cyan_light = secondary.opacity(0.75);

    let highlight = Arc::make_mut(&mut theme.highlight_theme);
    highlight.appearance = mode;
    highlight.style.editor_background = Some(color(p.base));
    highlight.style.editor_foreground = Some(foreground);
    highlight.style.editor_active_line = Some(overlay);
    highlight.style.editor_line_number = Some(muted);
    highlight.style.editor_active_line_number = Some(foreground);
    highlight.style.editor_invisible = Some(muted.opacity(0.45));
    highlight.style.editor_gutter_background = Some(color(p.base));
    highlight.style.syntax = syntax_colors(&scheme);

    theme.font_size = px(16.);
    theme.radius = px(7.);
    theme.shadow = false;
    if let Some(family) = font_family
        .and_then(|list| list.split(',').next())
        .map(|s| s.trim().trim_matches('"'))
        .filter(|s| !s.is_empty())
    {
        theme.font_family = family.to_owned().into();
    } else {
        theme.font_family = DEFAULT_FONT.into();
    }
    theme.mono_font_family = DEFAULT_FONT.into();
}

pub(super) fn apply(config: &IVerge, appearance: WindowAppearance, cx: &mut App) {
    super::locale::select(config.language.as_deref());
    let scheme = Scheme::resolve(config, appearance.into());
    cx.set_global(scheme.palette);
    Theme::change(scheme.mode, None, cx);
    let font_family = config.theme_setting.as_ref().and_then(|c| c.font_family.as_deref());
    Theme::update(cx, |theme| {
        populate_theme(scheme, font_family, theme);
    });
    super::brand::install(scheme, cx);
}

#[cfg(test)]
mod tests {
    use super::{
        ColorScheme, DEFAULT_FONT, IVerge, IVergeTheme, MIN_ACCENT_CONTRAST, Palette, Scheme, Theme, ThemeColorField,
        ThemeMode, blend_rgb, contrast_ratio, populate_theme, presets, rgb, syntax_colors,
    };
    use std::collections::HashSet;

    #[test]
    fn text_and_radius_scales_are_ordered() {
        use super::{RADIUS_LG, RADIUS_MD, RADIUS_PILL, RADIUS_SM, TEXT_LG, TEXT_MD, TEXT_SM, TEXT_TITLE, TEXT_XS};
        assert!(
            [TEXT_XS, TEXT_SM, TEXT_MD, TEXT_LG, TEXT_TITLE]
                .windows(2)
                .all(|w| w[0] < w[1])
        );
        assert!(
            [RADIUS_SM, RADIUS_MD, RADIUS_LG, RADIUS_PILL]
                .windows(2)
                .all(|w| w[0] < w[1])
        );
    }

    fn sample_custom(id: &str, dark: bool) -> ColorScheme {
        ColorScheme {
            id: id.to_owned(),
            name: "Custom Test".to_owned(),
            dark,
            colors: if dark {
                [
                    0x10141c, 0x171d28, 0x62a0ea, 0xc061cb, 0xecf0f5, 0x9aa4b5, 0x5bc0de, 0xf5c211, 0xf66151, 0x57e389,
                ]
            } else {
                [
                    0xeaecef, 0xf7f8fa, 0x1c71d8, 0x813d9c, 0x1e2430, 0x4e586b, 0x1a7f8c, 0x9a6700, 0xc01c28, 0x26734d,
                ]
            },
        }
    }

    #[test]
    fn preset_library_is_diverse_unique_and_includes_legacy_builtins() -> anyhow::Result<()> {
        use anyhow::Context as _;

        let all = presets();
        assert!(all.len() >= 16);

        let mut ids = HashSet::new();
        let mut names = HashSet::new();
        let mut dark_count = 0usize;
        let mut light_count = 0usize;
        for scheme in all {
            assert!(!scheme.id.is_empty());
            assert_ne!(scheme.id, "system");
            assert!(!scheme.id.starts_with("custom:"));
            assert!(ids.insert(scheme.id.as_str()), "duplicate preset id: {}", scheme.id);
            assert!(
                names.insert(scheme.name.as_str()),
                "duplicate preset name: {}",
                scheme.name
            );
            assert!(scheme.colors.iter().all(|&c| c <= 0x00ff_ffff));
            assert_ne!(
                scheme.colors[0], scheme.colors[1],
                "base and surface match for {}",
                scheme.id
            );
            if scheme.dark {
                dark_count += 1;
            } else {
                light_count += 1;
            }
        }
        assert!(dark_count >= 10);
        assert!(light_count >= 5);

        let find = |id: &str| all.iter().find(|s| s.id == id);
        let dark = find("dark").context("legacy dark preset missing")?;
        let moon = find("moon").context("legacy moon preset missing")?;
        let light = find("light").context("legacy light preset missing")?;
        assert!(dark.dark && dark.name == "Rosé Pine");
        assert!(moon.dark && moon.name == "Rosé Pine Moon");
        assert!(!light.dark && light.name == "Rosé Pine Dawn");
        assert_eq!(dark.colors[0], Palette::MAIN.base);
        assert_eq!(dark.colors[1], Palette::MAIN.surface);
        assert_eq!(moon.colors[0], Palette::MOON.base);
        assert_eq!(light.colors[0], Palette::DAWN.base);
        // An unknown id would silently follow the system instead.
        let default = IVerge::template().theme_mode.context("no default theme")?;
        assert_eq!(find(&default).map(|scheme| scheme.name.as_str()), Some("Dracula"));
        Ok(())
    }

    #[test]
    fn all_presets_meet_surface_text_and_control_contrast() {
        for preset in presets() {
            let legacy = matches!(preset.id.as_str(), "dark" | "moon" | "light");
            let config = IVerge {
                theme_mode: Some(preset.id.as_str().into()),
                ..IVerge::default()
            };
            let scheme = Scheme::resolve(&config, ThemeMode::Dark);
            assert_eq!(scheme.mode.is_dark(), preset.dark, "mode mismatch for {}", preset.id);
            assert_eq!(scheme.palette.base, preset.colors[0], "base mismatch for {}", preset.id);
            assert_eq!(
                scheme.palette.surface, preset.colors[1],
                "surface mismatch for {}",
                preset.id
            );

            let mut theme = Theme::default();
            populate_theme(scheme, None, &mut theme);

            let base_rgb = rgb(scheme.palette.base);
            let surface_rgb = theme.colors.background.to_rgb();
            let popover_rgb = theme.colors.popover.to_rgb();
            let table_head_rgb = theme.colors.table_head.to_rgb();
            let fg_rgb = theme.colors.foreground.to_rgb();
            let muted_rgb = theme.colors.muted_foreground.to_rgb();

            assert!(
                contrast_ratio(fg_rgb, base_rgb) >= 7.0,
                "{}: text/base contrast too low ({:.2})",
                preset.id,
                contrast_ratio(fg_rgb, base_rgb)
            );
            assert!(
                contrast_ratio(fg_rgb, surface_rgb) >= 7.0,
                "{}: text/surface contrast too low ({:.2})",
                preset.id,
                contrast_ratio(fg_rgb, surface_rgb)
            );
            assert!(
                contrast_ratio(fg_rgb, popover_rgb) >= 6.0,
                "{}: text/popover contrast too low ({:.2})",
                preset.id,
                contrast_ratio(fg_rgb, popover_rgb)
            );
            let muted_min = if legacy { 4.2 } else { 4.5 };
            assert!(
                contrast_ratio(muted_rgb, surface_rgb) >= muted_min,
                "{}: muted/surface contrast too low ({:.2})",
                preset.id,
                contrast_ratio(muted_rgb, surface_rgb)
            );
            assert!(
                contrast_ratio(muted_rgb, table_head_rgb) >= 3.5,
                "{}: muted/table_head contrast too low ({:.2})",
                preset.id,
                contrast_ratio(muted_rgb, table_head_rgb)
            );

            for (label, fill, on) in [
                (
                    "primary",
                    theme.colors.button_primary,
                    theme.colors.button_primary_foreground,
                ),
                (
                    "danger",
                    theme.colors.button_danger,
                    theme.colors.button_danger_foreground,
                ),
                (
                    "success",
                    theme.colors.button_success,
                    theme.colors.button_success_foreground,
                ),
                ("info", theme.colors.button_info, theme.colors.button_info_foreground),
                (
                    "warning",
                    theme.colors.button_warning,
                    theme.colors.button_warning_foreground,
                ),
            ] {
                let ratio = contrast_ratio(on.to_rgb(), fill.to_rgb());
                assert!(
                    ratio >= MIN_ACCENT_CONTRAST,
                    "{}: {label} button foreground contrast too low ({ratio:.2})",
                    preset.id
                );
            }

            if !legacy {
                for (label, accent) in [
                    ("primary", theme.colors.primary),
                    ("secondary", theme.colors.secondary),
                    ("info", theme.colors.info),
                    ("warning", theme.colors.warning),
                    ("danger", theme.colors.danger),
                    ("success", theme.colors.success),
                ] {
                    let ratio = contrast_ratio(accent.to_rgb(), surface_rgb);
                    assert!(
                        ratio >= 3.0,
                        "{}: {label} accent/surface contrast too low ({ratio:.2})",
                        preset.id
                    );
                }
            }

            assert_eq!(theme.colors.sidebar, theme.colors.background);
            assert_eq!(theme.colors.popover_foreground, theme.colors.foreground);
            assert_eq!(theme.colors.selection, theme.colors.primary.opacity(0.23));
            assert_eq!(theme.colors.chart_1, theme.colors.info);
            assert_eq!(theme.colors.chart_2, theme.colors.secondary);
            assert_eq!(theme.colors.chart_5, theme.colors.warning);
            assert_eq!(
                theme.highlight_theme.style.editor_background,
                Some(rgb(scheme.palette.base).into())
            );
            assert_eq!(
                theme.highlight_theme.style.editor_foreground,
                Some(theme.colors.foreground)
            );
        }
    }

    #[test]
    fn highlighted_menu_items_stand_out_in_every_preset() {
        for preset in presets() {
            let config = IVerge {
                theme_mode: Some(preset.id.as_str().into()),
                ..IVerge::default()
            };
            let mut theme = Theme::default();
            populate_theme(Scheme::resolve(&config, ThemeMode::Dark), None, &mut theme);
            let menu = theme.colors.popover.to_rgb();
            let accent = theme.colors.accent.to_rgb();
            let highlight = rgb(blend_rgb(u32::from(menu) >> 8, u32::from(accent) >> 8, accent.a));
            let shown = contrast_ratio(highlight, menu);
            assert!(
                shown >= 1.1,
                "{}: highlight looks like the menu ({shown:.2})",
                preset.id
            );
            let text = contrast_ratio(theme.colors.accent_foreground.to_rgb(), highlight);
            assert!(
                text >= 4.2,
                "{}: highlighted text contrast too low ({text:.2})",
                preset.id
            );
        }
    }

    #[test]
    fn editors_follow_every_preset() {
        let bytes = |color: gpui::Rgba| [color.r, color.g, color.b].map(|v| (v * 255.).round() as i32);
        for preset in presets() {
            let config = IVerge {
                theme_mode: Some(preset.id.as_str().into()),
                ..IVerge::default()
            };
            let scheme = Scheme::resolve(&config, ThemeMode::Dark);
            for (name, expected) in [("string", scheme.palette.success), ("property", scheme.palette.primary)] {
                let style = syntax_colors(&scheme).style(name);
                let shown = style.and_then(|style| style.color).unwrap_or_default();
                let mut channels = bytes(shown.to_rgb()).into_iter().zip(bytes(rgb(expected)));
                assert!(channels.all(|(a, b)| (a - b).abs() <= 1), "{}: {name}", preset.id);
            }
        }
    }

    #[test]
    fn legacy_modes_preserve_defaults_and_overrides() {
        let overrides = IVergeTheme {
            primary_color: Some("#123456".into()),
            error_color: Some("#AA1122".into()),
            font_family: Some("\"JetBrains Mono\", monospace".into()),
            ..IVergeTheme::default()
        };
        let config = IVerge {
            theme_mode: Some("system".into()),
            theme_setting: Some(overrides),
            ..IVerge::default()
        };

        let dark_sys = Scheme::resolve(&config, ThemeMode::Dark);
        assert_eq!(dark_sys.palette, Palette::MAIN);
        assert_eq!(dark_sys.primary, rgb(0x123456).into());
        assert_eq!(dark_sys.danger, rgb(0xAA1122).into());
        assert_eq!(
            dark_sys.info,
            rgb(ThemeColorField::InfoColor.default_rgb(Palette::MAIN)).into()
        );

        let light_sys = Scheme::resolve(&config, ThemeMode::Light);
        assert_eq!(light_sys.palette, Palette::DAWN);
        assert_eq!(light_sys.primary, rgb(0x123456).into());
        assert_eq!(
            light_sys.info,
            rgb(ThemeColorField::InfoColor.default_rgb(Palette::DAWN)).into()
        );

        let moon_cfg = IVerge {
            theme_mode: Some("moon".into()),
            ..config
        };
        let moon = Scheme::resolve(&moon_cfg, ThemeMode::Light);
        assert_eq!(moon.palette, Palette::MOON);
        assert_eq!(moon.mode, ThemeMode::Dark);
        assert_eq!(moon.primary, rgb(0x123456).into());
    }

    #[test]
    fn non_legacy_presets_and_custom_schemes_ignore_stale_overrides_but_keep_fonts() {
        let custom_exact = sample_custom("custom:midnight-blue", true);
        let custom_light = sample_custom("custom:daylight-paper", false);
        let theme_setting = IVergeTheme {
            primary_color: Some("#FF00FF".into()),
            secondary_color: Some("#00FFFF".into()),
            primary_text: Some("#111111".into()),
            font_family: Some("Fira Code, sans-serif".into()),
            custom_schemes: vec![custom_exact.clone(), custom_light],
            ..IVergeTheme::default()
        };

        let preset_cfg = IVerge {
            theme_mode: Some("tokyo-night".into()),
            theme_setting: Some(theme_setting.clone()),
            ..IVerge::default()
        };
        let tokyo = Scheme::resolve(&preset_cfg, ThemeMode::Light);
        assert_eq!(tokyo.mode, ThemeMode::Dark);
        assert_eq!(tokyo.palette.base, 0x16161e);
        assert_eq!(tokyo.primary, rgb(0x7aa2f7).into());
        assert_ne!(tokyo.primary, rgb(0xFF00FF).into());

        let mut theme = Theme::default();
        populate_theme(
            tokyo,
            preset_cfg.theme_setting.as_ref().and_then(|t| t.font_family.as_deref()),
            &mut theme,
        );
        assert_eq!(theme.font_family.as_ref(), "Fira Code");
        assert_eq!(theme.mono_font_family.as_ref(), DEFAULT_FONT);

        let exact_cfg = IVerge {
            theme_mode: Some("custom:midnight-blue".into()),
            theme_setting: Some(theme_setting.clone()),
            ..IVerge::default()
        };
        let resolved_exact = Scheme::resolve(&exact_cfg, ThemeMode::Light);
        assert_eq!(resolved_exact.mode, ThemeMode::Dark);
        assert_eq!(resolved_exact.palette.base, custom_exact.colors[0]);
        assert_eq!(resolved_exact.palette.surface, custom_exact.colors[1]);
        assert_eq!(resolved_exact.primary, rgb(custom_exact.colors[2]).into());
        assert_eq!(resolved_exact.success, rgb(custom_exact.colors[9]).into());

        // Missing or deleted custom scheme falls back cleanly to system default.
        let missing_cfg = IVerge {
            theme_mode: Some("custom:deleted".into()),
            theme_setting: Some(theme_setting),
            ..IVerge::default()
        };
        let fallback = Scheme::resolve(&missing_cfg, ThemeMode::Light);
        assert_eq!(fallback.palette, Palette::DAWN);
        assert_eq!(fallback.mode, ThemeMode::Light);
    }
}
