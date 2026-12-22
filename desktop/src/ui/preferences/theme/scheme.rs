//! Colour scheme values and list operations, independent of the views that show them.

use crate::{
    config::ColorScheme,
    ui::{
        kit,
        preferences::model::{PreferencesSnapshot, THEME_COLOR_DEFS, normalize_hex_color},
        style,
    },
};

pub(in crate::ui::preferences) const SYSTEM: &str = "system";

/// Schemes the colour overrides of `theme_setting` still apply to, besides `system`.
const OVERRIDABLE: [&str; 3] = ["dark", "light", "moon"];

/// Colours in the order `ColorScheme` stores them.
pub(super) type Colors = [u32; 10];

pub(super) const BACKGROUND: usize = 0;
pub(super) const SURFACE: usize = 1;
pub(super) const PRIMARY: usize = 2;
pub(super) const TEXT: usize = 4;
/// The overrides cover every colour after the two backgrounds, in the same order.
pub(super) const FIRST_OVERRIDE: usize = 2;

pub(super) fn slot_label(slot: usize) -> String {
    match slot {
        BACKGROUND => kit::tr("settings.components.verge.theme.fields.background", "Background"),
        SURFACE => kit::tr("settings.components.verge.theme.fields.surface", "Surface"),
        _ => THEME_COLOR_DEFS
            .get(slot - FIRST_OVERRIDE)
            .map_or_default(|def| kit::tr(def.label_key, def.fallback)),
    }
}

pub(super) fn is_overridable(id: &str) -> bool {
    id == SYSTEM || OVERRIDABLE.contains(&id)
}

/// The scheme `system` stands for.
pub(super) const fn system_id(dark: bool) -> &'static str {
    if dark { "dark" } else { "light" }
}

fn preset(id: &str) -> Option<&'static ColorScheme> {
    style::presets().iter().find(|scheme| scheme.id == id)
}

/// The colour the override at `index` shows while it is empty.
pub(in crate::ui::preferences) fn override_default(mode: &str, dark: bool, index: usize) -> String {
    override_defaults(mode, dark)
        .get(FIRST_OVERRIDE + index)
        .map_or_default(|color| format_hex(*color))
}

pub(super) fn override_defaults(mode: &str, dark: bool) -> Colors {
    let id = if OVERRIDABLE.contains(&mode) {
        mode
    } else {
        system_id(dark)
    };
    preset(id).map_or([0; 10], |scheme| scheme.colors)
}

/// The scheme `theme_mode` names. There is none for `system` or a scheme that no longer exists.
pub(in crate::ui::preferences) fn find<'a>(id: &str, custom: &'a [ColorScheme]) -> Option<&'a ColorScheme> {
    custom.iter().find(|scheme| scheme.id == id).or_else(|| preset(id))
}

/// A dark scheme is one whose text is lighter than its background.
pub(super) fn is_dark(colors: &Colors) -> bool {
    luminance(colors[TEXT]) > luminance(colors[BACKGROUND])
}

fn luminance(color: u32) -> f32 {
    style::luminance(gpui::rgb(color))
}

/// Text below this ratio is hard to read at any size used in the app.
const MIN_CONTRAST: f32 = 3.;

pub(super) fn is_legible(colors: &Colors) -> bool {
    [BACKGROUND, SURFACE].into_iter().all(|slot| {
        let (text, behind) = (luminance(colors[TEXT]), luminance(colors[slot]));
        (text.max(behind) + 0.05) / (text.min(behind) + 0.05) >= MIN_CONTRAST
    })
}

pub(super) fn format_hex(color: u32) -> String {
    format!("#{color:06X}")
}

/// Parse `#RGB` or `#RRGGBB`. A scheme stores opaque colours, so alpha is refused, not dropped.
pub(super) fn parse_hex(raw: &str) -> Option<u32> {
    let text = normalize_hex_color(raw).ok().flatten()?;
    let digits = text.trim_start_matches('#');
    (digits.len() == 6)
        .then(|| u32::from_str_radix(digits, 16).ok())
        .flatten()
}

/// Flatten an override such as `#3C3C4399` onto the background it is drawn over.
fn flatten(raw: &str, background: u32) -> Option<u32> {
    let color = style::parse_hex_color(raw)?.to_rgb();
    let behind = gpui::rgb(background);
    let channel = |over: f32, under: f32| ((over * color.a + under * (1. - color.a)) * 255.).round() as u32;
    Some(channel(color.r, behind.r) << 16 | channel(color.g, behind.g) << 8 | channel(color.b, behind.b))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Hsv {
    /// 0 to 360.
    pub hue: f32,
    pub saturation: f32,
    pub value: f32,
}

impl Hsv {
    pub(super) fn from_rgb(color: u32) -> Self {
        let [r, g, b] = [color >> 16, color >> 8, color].map(|channel| (channel & 0xff) as f32 / 255.);
        let max = r.max(g).max(b);
        let delta = max - r.min(g).min(b);
        let hue = if delta == 0. {
            0.
        } else if max == r {
            ((g - b) / delta).rem_euclid(6.)
        } else if max == g {
            (b - r) / delta + 2.
        } else {
            (r - g) / delta + 4.
        };
        Self {
            hue: hue * 60.,
            saturation: if max == 0. { 0. } else { delta / max },
            value: max,
        }
    }

    pub(super) fn to_rgb(self) -> u32 {
        let channel = |offset: f32| {
            let k = (offset + self.hue / 60.).rem_euclid(6.);
            let level = self.value - self.value * self.saturation * k.min(4. - k).clamp(0., 1.);
            (level * 255.).round() as u32
        };
        channel(5.) << 16 | channel(3.) << 8 | channel(1.)
    }

    /// Take `color`, keeping the handles in place where grey or black leaves them undefined.
    pub(super) fn follow(self, color: u32) -> Self {
        let mut next = Self::from_rgb(color);
        if next.value == 0. {
            next.saturation = self.saturation;
        }
        if next.saturation == 0. || next.value == 0. {
            next.hue = self.hue;
        }
        next
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Item {
    pub id: String,
    pub name: String,
    pub dark: bool,
    pub custom: bool,
    pub colors: Colors,
}

/// Every scheme as the app would show it: the user's own first, then the presets.
pub(super) fn items(snapshot: &PreferencesSnapshot) -> Vec<Item> {
    let item = |scheme: &ColorScheme, custom: bool| Item {
        id: scheme.id.clone(),
        name: scheme.name.clone(),
        dark: scheme.dark,
        custom,
        colors: applied_colors(scheme, snapshot),
    };
    snapshot
        .custom_schemes
        .iter()
        .map(|scheme| item(scheme, true))
        .chain(style::presets().iter().map(|scheme| item(scheme, false)))
        .collect()
}

fn applied_colors(scheme: &ColorScheme, snapshot: &PreferencesSnapshot) -> Colors {
    let mut colors = scheme.colors;
    if is_overridable(&scheme.id) {
        for (def, color) in THEME_COLOR_DEFS.iter().zip(&mut colors[FIRST_OVERRIDE..]) {
            if let Some(value) = flatten(snapshot.theme_palette.color_str(def.field), scheme.colors[BACKGROUND]) {
                *color = value;
            }
        }
    }
    colors
}

/// How a built-in scheme looks with the current overrides.
pub(super) fn preset_colors(id: &str, snapshot: &PreferencesSnapshot) -> Colors {
    preset(id).map_or([0; 10], |scheme| applied_colors(scheme, snapshot))
}

pub(super) struct Group {
    pub title: Option<String>,
    pub items: Vec<Item>,
}

/// Schemes matching `query`, grouped as the gallery lists them.
pub(super) fn groups(snapshot: &PreferencesSnapshot, query: &str) -> Vec<Group> {
    let query = query.to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    let system = kit::tr("settings.sections.appearance.system", "System");
    let dark = kit::tr("settings.sections.appearance.dark", "Dark");
    let light = kit::tr("settings.sections.appearance.light", "Light");
    let matches = |name: &str, kind: &str| {
        let text = format!("{name} {kind}").to_lowercase();
        words.iter().all(|word| text.contains(word))
    };
    let mut groups = vec![
        Group {
            title: None,
            items: Vec::new(),
        },
        Group {
            title: Some(kit::tr("settings.components.verge.theme.groups.custom", "My Themes")),
            items: Vec::new(),
        },
        Group {
            title: Some(dark.clone()),
            items: Vec::new(),
        },
        Group {
            title: Some(light.clone()),
            items: Vec::new(),
        },
    ];
    if matches(&system, "system") {
        groups[0].items.push(Item {
            id: SYSTEM.to_owned(),
            name: system,
            dark: false,
            custom: false,
            colors: [0; 10],
        });
    }
    for item in items(snapshot) {
        let kind = if item.dark {
            format!("{dark} dark")
        } else {
            format!("{light} light")
        };
        if matches(&item.name, &kind) {
            let group = match (item.custom, item.dark) {
                (true, _) => 1,
                (false, true) => 2,
                (false, false) => 3,
            };
            groups[group].items.push(item);
        }
    }
    groups.retain(|group| !group.items.is_empty());
    groups
}

/// The index an arrow key leads to when each group starts a new row of `columns` cards.
pub(super) fn step(groups: &[Group], columns: usize, index: usize, key: &str) -> Option<usize> {
    let mut rows = Vec::new();
    let mut start = 0;
    for group in groups {
        for row in group.items.chunks(columns.max(1)) {
            rows.push((start, row.len()));
            start += row.len();
        }
    }
    let last = start.checked_sub(1)?;
    let index = index.min(last);
    let row = rows.iter().rposition(|(first, _)| *first <= index)?;
    let column = index - rows[row].0;
    let in_row = |(first, len): (usize, usize)| first + column.min(len - 1);
    Some(match key {
        "left" => index.saturating_sub(1),
        "right" => (index + 1).min(last),
        "up" => row.checked_sub(1).map_or(index, |row| in_row(rows[row])),
        "down" => rows.get(row + 1).map_or(index, |row| in_row(*row)),
        "home" => 0,
        "end" => last,
        _ => return None,
    })
}

/// Replace the scheme with the same id, or add it.
pub(super) fn upsert(schemes: &mut Vec<ColorScheme>, scheme: ColorScheme) {
    match schemes.iter_mut().find(|existing| existing.id == scheme.id) {
        Some(existing) => *existing = scheme,
        None => schemes.push(scheme),
    }
}

/// `Nord 2` for the first copy of `Nord`, then `Nord 3`.
pub(super) fn copy_name(base: &str, items: &[Item]) -> String {
    let stem = base
        .rsplit_once(' ')
        .filter(|(stem, number)| {
            number.bytes().all(|byte| byte.is_ascii_digit()) && items.iter().any(|item| item.name == *stem)
        })
        .map_or(base, |(stem, _)| stem);
    (2..)
        .map(|number| format!("{stem} {number}"))
        .find(|name| items.iter().all(|item| item.name != *name))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{IVerge, IVergeTheme};

    const MUTED: usize = 5;

    fn scheme(id: &str, name: &str) -> ColorScheme {
        ColorScheme {
            id: id.to_owned(),
            name: name.to_owned(),
            dark: true,
            colors: [0x101010, 0x202020, 0xff0000, 0x00ff00, 0xffffff, 0xaaaaaa, 1, 2, 3, 4],
        }
    }

    fn snapshot(theme: IVergeTheme) -> PreferencesSnapshot {
        crate::ui::locale::select(Some("en"));
        PreferencesSnapshot::from_verge(&IVerge {
            theme_setting: Some(theme),
            ..IVerge::template()
        })
    }

    #[test]
    fn hex_input_is_opaque_and_round_trips() {
        assert_eq!(parse_hex(" #1a2B3c "), Some(0x1a2b3c));
        assert_eq!(parse_hex("abc"), Some(0xaabbcc));
        assert_eq!(parse_hex(&format_hex(0x00_00_0f)), Some(0x0f));
        for invalid in ["", "#12", "#11223344", "#GGGGGG"] {
            assert_eq!(parse_hex(invalid), None, "{invalid}");
        }
    }

    #[test]
    fn colour_control_reproduces_every_preset_colour() {
        for preset in style::presets() {
            for color in preset.colors {
                assert_eq!(Hsv::from_rgb(color).to_rgb(), color, "{} {color:06x}", preset.name);
            }
        }
        // Dragging to grey or black must not throw the hue handle back to red.
        let blue = Hsv::from_rgb(0x3366ff);
        assert_eq!(blue.follow(0x808080).hue, blue.hue);
        assert_eq!(
            (blue.follow(0).hue, blue.follow(0).saturation),
            (blue.hue, blue.saturation)
        );
    }

    #[test]
    fn presets_are_unique_legible_and_marked_with_their_brightness() {
        let presets = style::presets();
        for (index, preset) in presets.iter().enumerate() {
            assert!(presets[index + 1..].iter().all(|other| other.id != preset.id));
            assert_eq!(is_dark(&preset.colors), preset.dark, "{}", preset.name);
            assert!(is_legible(&preset.colors), "{}", preset.name);
        }
        for id in OVERRIDABLE {
            assert!(preset(id).is_some(), "{id}");
        }
        assert!(!is_legible(&[0x202020; 10]));
    }

    #[test]
    fn overrides_show_on_the_schemes_they_apply_to_only() {
        let snapshot = snapshot(IVergeTheme {
            primary_color: Some("#123456".into()),
            secondary_text: Some("#FFFFFF80".into()),
            custom_schemes: vec![scheme("custom:a", "Mine")],
            ..IVergeTheme::default()
        });
        let items = items(&snapshot);
        let colors = |id: &str| items.iter().find(|item| item.id == id).map(|item| item.colors);
        let dark = colors("dark").unwrap_or_default();
        assert_eq!(dark[PRIMARY], 0x123456);
        assert!(dark[MUTED] > dark[BACKGROUND] && dark[MUTED] < 0xffffff);
        assert_eq!(colors("custom:a").map(|colors| colors[PRIMARY]), Some(0xff0000));
        for preset in style::presets() {
            if !is_overridable(&preset.id) {
                assert_eq!(colors(&preset.id), Some(preset.colors), "{}", preset.name);
            }
        }
    }

    #[test]
    fn search_finds_names_and_brightness() {
        let snapshot = snapshot(IVergeTheme {
            custom_schemes: vec![scheme("custom:a", "Harbour Night")],
            ..IVergeTheme::default()
        });
        let ids = |query: &str| -> Vec<String> {
            groups(&snapshot, query)
                .into_iter()
                .flat_map(|group| group.items)
                .map(|item| item.id)
                .collect()
        };
        assert_eq!(ids("night HARB"), ["custom:a"]);
        assert_eq!(ids("system"), [SYSTEM]);
        assert_eq!(ids("").len(), style::presets().len() + 2);
        assert!(ids("light").iter().any(|id| id == "light"));
        assert!(!ids("light").iter().any(|id| id == "dark"));
        assert!(ids("no such theme").is_empty());
    }

    #[test]
    fn arrows_follow_the_rows_of_each_group() {
        let item = |id: usize| Item {
            id: id.to_string(),
            name: String::new(),
            dark: true,
            custom: false,
            colors: [0; 10],
        };
        // 0 | 1 2 3 / 4 | 5 6
        let groups: Vec<Group> = [0..1, 1..5, 5..7]
            .into_iter()
            .map(|ids| Group {
                title: None,
                items: ids.map(item).collect(),
            })
            .collect();
        for (from, key, to) in [
            (0, "down", 1),
            (0, "up", 0),
            (3, "down", 4),
            (4, "down", 5),
            (6, "up", 4),
            (6, "down", 6),
            (2, "left", 1),
            (4, "right", 5),
            (3, "home", 0),
            (3, "end", 6),
        ] {
            assert_eq!(step(&groups, 3, from, key), Some(to), "{from} {key}");
        }
        assert_eq!(step(&groups, 3, 0, "a"), None);
        assert_eq!(step(&[], 3, 0, "down"), None);
    }

    #[test]
    fn copies_get_a_free_name() {
        let names = |names: &[&str]| -> Vec<Item> {
            names
                .iter()
                .map(|name| Item {
                    id: String::new(),
                    name: (*name).to_owned(),
                    dark: true,
                    custom: false,
                    colors: [0; 10],
                })
                .collect()
        };
        assert_eq!(copy_name("Nord", &names(&["Nord"])), "Nord 2");
        assert_eq!(copy_name("Nord 2", &names(&["Nord", "Nord 2"])), "Nord 3");
        assert_eq!(copy_name("Area 51", &names(&["Area 51"])), "Area 51 2");
    }

    #[test]
    fn saving_updates_one_scheme_and_keeps_the_others() {
        let mut schemes = vec![scheme("custom:a", "A"), scheme("custom:b", "B")];
        upsert(&mut schemes, scheme("custom:a", "Renamed"));
        upsert(&mut schemes, scheme("custom:c", "C"));
        let names: Vec<_> = schemes.iter().map(|scheme| scheme.name.as_str()).collect();
        assert_eq!(names, ["Renamed", "B", "C"]);
    }
}
