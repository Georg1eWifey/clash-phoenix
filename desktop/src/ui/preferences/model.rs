//! Pure reads and edits of the Verge settings behind the preference dialogs.

use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
    str::FromStr as _,
    sync::LazyLock,
};

use gpui::{Keystroke, SharedString};
use gpui_component::select::SelectItem;
use tristr::alias::String as TriString;

use super::theme::scheme;
use crate::{
    config::{ClashInfo, ColorScheme, IVerge, IVergeTestItem, IVergeTheme},
    ui::{home_cards::HOME_CARDS, locale::validate_key as key},
};

const DEFAULT_WEB_UI_LIST: &[&str] = &[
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

/// Navigation routes with their label keys, in the default order.
pub(super) const NAV_ITEMS: [(&str, &str); 8] = [
    ("/", key("layout.components.navigation.tabs.home")),
    ("/proxies", key("layout.components.navigation.tabs.proxies")),
    ("/profile", key("layout.components.navigation.tabs.profiles")),
    ("/connections", key("layout.components.navigation.tabs.connections")),
    ("/rules", key("layout.components.navigation.tabs.rules")),
    ("/logs", key("layout.components.navigation.tabs.logs")),
    ("/unlock", key("layout.components.navigation.tabs.unlock")),
    ("/settings", key("layout.components.navigation.tabs.settings")),
];

/// Functions a hotkey can call with their label keys.
pub(super) const HOTKEYS: [(&str, &str); 8] = [
    (
        "open_or_close_dashboard",
        key("settings.modals.hotkey.functions.openOrCloseDashboard"),
    ),
    ("clash_mode_rule", key("settings.modals.hotkey.functions.rule")),
    ("clash_mode_global", key("settings.modals.hotkey.functions.global")),
    ("clash_mode_direct", key("settings.modals.hotkey.functions.direct")),
    (
        "toggle_system_proxy",
        key("settings.modals.hotkey.functions.toggleSystemProxy"),
    ),
    ("toggle_tun_mode", key("settings.modals.hotkey.functions.toggleTunMode")),
    (
        "entry_lightweight_mode",
        key("settings.modals.hotkey.functions.entryLightweightMode"),
    ),
    (
        "reactivate_profiles",
        key("settings.modals.hotkey.functions.reactivateProfiles"),
    ),
];

/// Text stored in `theme_setting`: the color overrides, then the font.
#[derive(Clone, Copy)]
pub(super) struct ThemeField {
    pub(super) label: &'static str,
    pub(super) get: fn(&IVergeTheme) -> Option<&str>,
    pub(super) set: fn(&mut IVergeTheme, Option<TriString>),
}

macro_rules! theme_fields {
    ($($field:ident: $label:literal),* $(,)?) => {
        [$(ThemeField {
            label: key($label),
            get: |theme| theme.$field.as_deref(),
            set: |theme, value| theme.$field = value,
        }),*]
    };
}

/// The font follows the colors, which keep the order `ColorScheme` stores them in.
pub(super) const FONT: usize = 8;
pub(super) const THEME_FIELDS: [ThemeField; FONT + 1] = theme_fields! {
    primary_color: "settings.components.verge.theme.fields.primaryColor",
    secondary_color: "settings.components.verge.theme.fields.secondaryColor",
    primary_text: "settings.components.verge.theme.fields.primaryText",
    secondary_text: "settings.components.verge.theme.fields.secondaryText",
    info_color: "settings.components.verge.theme.fields.infoColor",
    warning_color: "settings.components.verge.theme.fields.warningColor",
    error_color: "settings.components.verge.theme.fields.errorColor",
    success_color: "settings.components.verge.theme.fields.successColor",
    font_family: "settings.components.verge.theme.fields.fontFamily",
};

pub(super) fn theme_text(verge: &IVerge, index: usize) -> &str {
    verge
        .theme_setting
        .as_ref()
        .and_then(|theme| (THEME_FIELDS[index].get)(theme))
        .unwrap_or_default()
}

/// `theme_setting` is replaced as a whole, so every edit starts from everything stored in it.
/// Fails with the first field that is not a color.
pub(super) fn edited_theme(verge: &IVerge, texts: &[String]) -> Result<IVergeTheme, usize> {
    let mut theme = verge.theme_setting.clone().unwrap_or_default();
    for (index, (field, raw)) in THEME_FIELDS.iter().zip(texts).enumerate() {
        let value = if index == FONT {
            non_empty(raw)
        } else {
            normalize_hex_color(raw).map_err(|()| index)?.map(Into::into)
        };
        (field.set)(&mut theme, value);
    }
    Ok(theme)
}

pub(super) fn custom_schemes(verge: &IVerge) -> &[ColorScheme] {
    verge.theme_setting.as_ref().map_or(&[], |theme| &theme.custom_schemes)
}

/// The scheme in use; one that no longer exists reads as `system`.
pub(super) fn theme_mode(verge: &IVerge) -> &str {
    verge
        .theme_mode
        .as_deref()
        .filter(|id| scheme::find(id, custom_schemes(verge)).is_some())
        .unwrap_or(scheme::SYSTEM)
}

pub(super) fn tests(verge: &IVerge) -> &[IVergeTestItem] {
    static DEFAULTS: LazyLock<Vec<IVergeTestItem>> = LazyLock::new(default_tests);
    verge.test_list.as_deref().unwrap_or(&DEFAULTS)
}

pub(super) fn default_tests() -> Vec<IVergeTestItem> {
    macro_rules! site {
        ($name:literal, $file:literal) => {
            IVergeTestItem {
                uid: Some(nanoid::nanoid!().into()),
                name: Some($name.into()),
                url: Some(concat!("https://www.", $file, ".com").into()),
                icon: non_empty(include_str!(concat!(
                    "../../../assets/interface/test/",
                    $file,
                    ".svg"
                ))),
            }
        };
    }
    vec![
        site!("Apple", "apple"),
        site!("GitHub", "github"),
        site!("Google", "google"),
        site!("YouTube", "youtube"),
    ]
}

pub(super) fn web_uis(verge: &IVerge) -> Vec<TriString> {
    verge.web_ui_list.clone().unwrap_or_else(default_web_uis)
}

pub(super) fn default_web_uis() -> Vec<TriString> {
    DEFAULT_WEB_UI_LIST.iter().map(|&url| url.into()).collect()
}

/// Every route once: the stored order first, then those it does not name.
pub(super) fn menu_order(stored: Option<&[TriString]>) -> Vec<&'static str> {
    let mut order = Vec::with_capacity(NAV_ITEMS.len());
    let routes = NAV_ITEMS.map(|(path, _)| path);
    let known = stored
        .unwrap_or_default()
        .iter()
        .filter_map(|stored| routes.into_iter().find(|path| stored == path));
    for path in known.chain(routes) {
        if !order.contains(&path) {
            order.push(path);
        }
    }
    order
}

pub(super) fn is_default_menu_order(order: &[&str]) -> bool {
    order.iter().copied().eq(NAV_ITEMS.map(|(path, _)| path))
}

/// The entry an arrow button swaps `index` with.
pub(super) fn neighbour(index: usize, up: bool, len: usize) -> Option<usize> {
    if up { index.checked_sub(1) } else { Some(index + 1) }.filter(|target| *target < len)
}

pub(super) fn home_card_visible(verge: &IVerge, card: &str, default: bool) -> bool {
    verge
        .home_cards
        .as_ref()
        .and_then(|cards| cards.get(card)?.as_bool())
        .unwrap_or(default)
}

/// Writes every card, keeping entries this version does not know.
pub(super) fn with_home_card(verge: &IVerge, card: &str, visible: bool) -> serde_json::Value {
    let mut cards: serde_json::Map<_, _> = HOME_CARDS
        .iter()
        .map(|(card, _, default)| ((*card).to_owned(), (*default).into()))
        .collect();
    if let Some(stored) = verge.home_cards.as_ref().and_then(serde_json::Value::as_object) {
        cards.extend(stored.clone());
    }
    cards.insert(card.to_owned(), visible.into());
    cards.into()
}

pub(super) fn non_empty(text: &str) -> Option<TriString> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.into())
}

pub(super) fn is_valid_http_url(raw: &str) -> bool {
    let Ok(parsed) = url::Url::parse(raw) else {
        return false;
    };
    matches!(parsed.scheme(), "http" | "https")
        && parsed.has_host()
        && parsed.host_str().is_some_and(|host| !host.is_empty())
}

/// A color as it is stored. Empty text means the default color.
pub(super) fn normalize_hex_color(raw: &str) -> Result<Option<String>, ()> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    let hex = raw.trim_start_matches('#').to_ascii_uppercase();
    if !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(());
    }
    match hex.len() {
        3 => Ok(Some(
            std::iter::once('#')
                .chain(hex.chars().flat_map(|digit| [digit; 2]))
                .collect(),
        )),
        6 | 8 => Ok(Some(format!("#{hex}"))),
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
        if let Some((id, _)) = HOTKEYS.iter().find(|(id, _)| *id == func) {
            map.insert(*id, key.to_owned());
        } else {
            extras.push(format!("{func},{key}"));
        }
    }
    (map, extras)
}

pub(super) fn serialize_hotkeys_list(map: &BTreeMap<&'static str, String>, extras: &[String]) -> Vec<TriString> {
    let mut result = Vec::with_capacity(map.len() + extras.len());
    for (id, _) in HOTKEYS {
        if let Some(combo) = map.get(id) {
            let trimmed = combo.trim();
            if !trimmed.is_empty() {
                result.push(TriString::from(format!("{id},{trimmed}")));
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

#[derive(Debug, PartialEq, Eq)]
pub(super) enum HotkeyError {
    Invalid(String),
    Duplicate(String),
}

pub(super) fn validate_hotkeys(map: &BTreeMap<&'static str, String>) -> Result<(), HotkeyError> {
    let mut seen = HashSet::new();
    for combo in map.values().map(|combo| combo.trim()).filter(|combo| !combo.is_empty()) {
        let parsed =
            global_hotkey::hotkey::HotKey::from_str(combo).map_err(|_| HotkeyError::Invalid(combo.to_owned()))?;
        if !seen.insert(parsed.id()) {
            return Err(HotkeyError::Duplicate(combo.to_owned()));
        }
    }
    Ok(())
}

/// Convert a GPUI `Keystroke` into a canonical `global-hotkey` combination string.
/// Returns `None` for bare modifier presses or unsupported keys.
pub(super) fn keystroke_to_hotkey(keystroke: &Keystroke) -> Option<String> {
    let modifiers = &keystroke.modifiers;
    let token = hotkey_token(&keystroke.key)?;
    let combo = [
        (modifiers.control, "CTRL"),
        (modifiers.alt, if cfg!(target_os = "macos") { "OPTION" } else { "ALT" }),
        (modifiers.shift, "SHIFT"),
        (modifiers.platform, "CMD"),
        (true, token.as_str()),
    ]
    .into_iter()
    .filter_map(|(held, name)| held.then_some(name))
    .collect::<Vec<_>>()
    .join("+");
    global_hotkey::hotkey::HotKey::from_str(&combo).ok()?;
    Some(combo)
}

fn hotkey_token(key: &str) -> Option<String> {
    let key = key.to_ascii_uppercase();
    let token = match key.as_str() {
        " " => "SPACE",
        "RETURN" => "ENTER",
        "`" => "BACKQUOTE",
        "-" => "MINUS",
        "=" => "EQUAL",
        "[" => "BRACKETLEFT",
        "]" => "BRACKETRIGHT",
        "\\" => "BACKSLASH",
        ";" => "SEMICOLON",
        "'" => "QUOTE",
        "," => "COMMA",
        "." => "PERIOD",
        "/" => "SLASH",
        "SPACE" | "ENTER" | "TAB" | "BACKSPACE" | "DELETE" | "INSERT" | "HOME" | "END" | "PAGEUP" | "PAGEDOWN"
        | "UP" | "DOWN" | "LEFT" | "RIGHT" | "BACKQUOTE" | "MINUS" | "EQUAL" | "BRACKETLEFT" | "BRACKETRIGHT"
        | "BACKSLASH" | "SEMICOLON" | "QUOTE" | "COMMA" | "PERIOD" | "SLASH" => &key,
        name if name.len() == 1 && name.as_bytes()[0].is_ascii_alphanumeric() => name,
        name if name.strip_prefix('F')?.parse().is_ok_and(|n: u8| (1..=24).contains(&n)) => name,
        _ => return None,
    };
    Some(token.to_owned())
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

fn percent_encode(input: &str) -> String {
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

/// The parts of a dashboard address, each with whether it is a placeholder.
pub(super) fn split_web_ui_segments(mut rest: &str) -> Vec<(&str, bool)> {
    let mut parts = Vec::new();
    while !rest.is_empty() {
        let next = ["%host", "%port", "%secret"]
            .into_iter()
            .filter_map(|name| rest.find(name).map(|start| (start, name.len())))
            .min();
        let (start, len) = next.unwrap_or((rest.len(), 0));
        let (text, tail) = rest.split_at(start);
        let (placeholder, tail) = tail.split_at(len);
        parts.extend(
            [(text, false), (placeholder, true)]
                .into_iter()
                .filter(|(part, _)| !part.is_empty()),
        );
        rest = tail;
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

        use crate::ui::style::parse_hex_color;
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
        let current = verge("custom:a");
        assert_eq!(theme_mode(&current), "custom:a");
        assert_eq!(theme_text(&current, 0), "rebeccapurple");
        let mut texts = vec![String::new(); THEME_FIELDS.len()];
        texts[1] = " #abc ".to_owned();
        texts[FONT] = " Fira ".to_owned();
        let edited = edited_theme(&current, &texts);
        assert_eq!(
            edited,
            Ok(IVergeTheme {
                primary_color: None,
                secondary_color: Some("#AABBCC".into()),
                font_family: Some("Fira".into()),
                ..stored.clone()
            })
        );
        texts[3] = "blue".to_owned();
        assert_eq!(edited_theme(&current, &texts), Err(3));
        for (mode, shown) in [("moon", "moon"), ("custom:gone", "system"), ("system", "system")] {
            assert_eq!(theme_mode(&verge(mode)), shown);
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
        let resolved = super::menu_order(Some(&stored));
        assert_eq!(resolved.len(), NAV_ITEMS.len());
        assert_eq!(resolved[0], "/settings");
        assert_eq!(resolved[1], "/proxies");
        assert!(resolved.contains(&"/"));
        assert!(!is_default_menu_order(&resolved));
        assert!(is_default_menu_order(&super::menu_order(None)));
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
        assert_eq!(validate_hotkeys(&map), Ok(()));

        let mut dup = map.clone();
        dup.insert("clash_mode_rule", "ctrl+alt+d".to_owned());
        assert!(matches!(validate_hotkeys(&dup), Err(HotkeyError::Duplicate(_))));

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

    #[test]
    fn recorded_keys_use_registered_names() {
        for (pressed, stored) in [
            ("ctrl-alt-d", Some("CTRL+ALT+D")),
            ("ctrl-f12", Some("CTRL+F12")),
            ("shift-/", Some("SHIFT+SLASH")),
            ("ctrl-pageup", Some("CTRL+PAGEUP")),
            ("ctrl-f25", None),
            ("ctrl-escape", None),
        ] {
            let combo = Keystroke::parse(pressed).ok().and_then(|key| keystroke_to_hotkey(&key));
            let stored = stored.map(|text| {
                if cfg!(target_os = "macos") {
                    text.replace("ALT", "OPTION")
                } else {
                    text.to_owned()
                }
            });
            assert_eq!(combo, stored, "{pressed}");
        }
    }

    #[test]
    fn dashboard_placeholders_are_told_apart() {
        assert_eq!(
            split_web_ui_segments("a?h=%host&p=%port%secret"),
            [
                ("a?h=", false),
                ("%host", true),
                ("&p=", false),
                ("%port", true),
                ("%secret", true)
            ]
        );
        assert_eq!(split_web_ui_segments("plain"), [("plain", false)]);
    }

    #[test]
    fn home_cards_keep_unknown_entries() {
        let verge = IVerge {
            home_cards: Some(serde_json::json!({ "proxy": false, "future": 1 })),
            ..IVerge::default()
        };
        let cards = with_home_card(&verge, "ip", false);
        assert_eq!(cards["future"], 1);
        assert_eq!(
            (&cards["proxy"], &cards["ip"], &cards["mode"]),
            (&false.into(), &false.into(), &true.into())
        );
        assert!(!home_card_visible(&verge, "proxy", true));
        assert!(home_card_visible(&verge, "mode", true));
    }
}
