use crate::config::ColorScheme;
use std::sync::LazyLock;

pub(super) struct PresetDef {
    pub(super) id: &'static str,
    pub(super) name: &'static str,
    pub(super) dark: bool,
    /// Packed `0xRRGGBB` palette in order:
    /// `[base, surface, primary, secondary, text, muted_text, info, warning, error, success]`.
    pub(super) colors: [u32; 10],
}

/// Curated built-in colour schemes.
///
/// The three legacy Rosé Pine variants keep their historic ids (`dark`, `moon`,
/// `light`) and exact official palette values. Additional dark and light themes
/// provide diverse, contrast-checked palettes across desktop surfaces.
pub(super) const PRESET_DEFS: &[PresetDef] = &[
    PresetDef {
        id: "dark",
        name: "Rosé Pine",
        dark: true,
        colors: [
            0x191724, 0x1f1d2e, 0xc4a7e7, 0xebbcba, 0xe0def4, 0x908caa, 0x9ccfd8, 0xf6c177, 0xeb6f92, 0x9ccfd8,
        ],
    },
    PresetDef {
        id: "moon",
        name: "Rosé Pine Moon",
        dark: true,
        colors: [
            0x232136, 0x2a273f, 0xc4a7e7, 0xea9a97, 0xe0def4, 0x908caa, 0x9ccfd8, 0xf6c177, 0xeb6f92, 0x9ccfd8,
        ],
    },
    PresetDef {
        id: "light",
        name: "Rosé Pine Dawn",
        dark: false,
        colors: [
            0xfaf4ed, 0xfffaf3, 0xb4637a, 0xd7827e, 0x464261, 0x797593, 0x286983, 0xea9d34, 0xb4637a, 0x286983,
        ],
    },
    PresetDef {
        id: "tokyo-night",
        name: "Tokyo Night",
        dark: true,
        colors: [
            0x16161e, 0x1a1b26, 0x7aa2f7, 0xbb9af7, 0xc0caf5, 0x7f8ab8, 0x7dcfff, 0xe0af68, 0xf7768e, 0x9ece6a,
        ],
    },
    PresetDef {
        id: "tokyo-night-day",
        name: "Tokyo Night Day",
        dark: false,
        colors: [
            0xe1e2e7, 0xeeeff4, 0x2e7de9, 0x7847bd, 0x273254, 0x52608a, 0x007197, 0x8c6c3e, 0xc64343, 0x485e30,
        ],
    },
    PresetDef {
        id: "catppuccin-mocha",
        name: "Catppuccin Mocha",
        dark: true,
        colors: [
            0x181825, 0x1e1e2e, 0xcba6f7, 0xf5c2e7, 0xcdd6f4, 0xa6adc8, 0x89dceb, 0xf9e2af, 0xf38ba8, 0xa6e3a1,
        ],
    },
    PresetDef {
        id: "catppuccin-latte",
        name: "Catppuccin Latte",
        dark: false,
        colors: [
            0xeff1f5, 0xf9fafd, 0x8839ef, 0xc6458a, 0x4c4f69, 0x5c5f77, 0x1e66f5, 0xa86400, 0xd20f39, 0x358224,
        ],
    },
    PresetDef {
        id: "gruvbox-dark",
        name: "Gruvbox Dark",
        dark: true,
        colors: [
            0x1d2021, 0x282828, 0xfe8019, 0xd3869b, 0xebdbb2, 0xa89984, 0x83a598, 0xfabd2f, 0xfb4934, 0xb8bb26,
        ],
    },
    PresetDef {
        id: "gruvbox-light",
        name: "Gruvbox Light",
        dark: false,
        colors: [
            0xf2e5bc, 0xfbf1c7, 0xaf3a03, 0x8f3f71, 0x3c3836, 0x665c54, 0x076678, 0xa56908, 0x9d0006, 0x68640b,
        ],
    },
    PresetDef {
        id: "nord",
        name: "Nord",
        dark: true,
        colors: [
            0x2e3440, 0x3b4252, 0x88c0d0, 0x81a1c1, 0xeceff4, 0xa9b4c4, 0x8fbcbb, 0xebcb8b, 0xd4717a, 0xa3be8c,
        ],
    },
    PresetDef {
        id: "nord-light",
        name: "Nord Light",
        dark: false,
        colors: [
            0xe5e9f0, 0xf2f4f8, 0x4c71a0, 0x7b6594, 0x2e3440, 0x4c566a, 0x2b7588, 0x9c6e18, 0xb54450, 0x46763f,
        ],
    },
    PresetDef {
        id: "dracula",
        name: "Dracula",
        dark: true,
        colors: [
            0x21222c, 0x282a36, 0xbd93f9, 0xff79c6, 0xf8f8f2, 0x95a4d1, 0x8be9fd, 0xf1fa8c, 0xff5555, 0x50fa7b,
        ],
    },
    PresetDef {
        id: "solarized-dark",
        name: "Solarized Dark",
        dark: true,
        colors: [
            0x002b36, 0x073642, 0x2aa198, 0x8388da, 0xeee8d5, 0x93a1a1, 0x268bd2, 0xc99a00, 0xe85552, 0x859900,
        ],
    },
    PresetDef {
        id: "solarized-light",
        name: "Solarized Light",
        dark: false,
        colors: [
            0xeee8d5, 0xfdf6e3, 0x1d75b8, 0x6166b8, 0x073642, 0x526870, 0x1b7f78, 0x997300, 0xcb2e2b, 0x5f7500,
        ],
    },
    PresetDef {
        id: "kanagawa",
        name: "Kanagawa",
        dark: true,
        colors: [
            0x16161d, 0x1f1f28, 0x7e9cd8, 0x957fb8, 0xdcd7ba, 0x938aa9, 0x7fb4ca, 0xe6c384, 0xe46876, 0x98bb6c,
        ],
    },
    PresetDef {
        id: "kanagawa-lotus",
        name: "Kanagawa Lotus",
        dark: false,
        colors: [
            0xe8e0ba, 0xf5efd0, 0x456294, 0xa84c6c, 0x3b3b4a, 0x5c5b6e, 0x3b736c, 0x94620e, 0xbf374a, 0x4e6e2e,
        ],
    },
    PresetDef {
        id: "everforest-dark",
        name: "Everforest Dark",
        dark: true,
        colors: [
            0x232a2e, 0x2d353b, 0xa7c080, 0xd699b6, 0xd3c6aa, 0x9da9a0, 0x7fbbb3, 0xdbbc7f, 0xe67e80, 0x83c092,
        ],
    },
    PresetDef {
        id: "everforest-light",
        name: "Everforest Light",
        dark: false,
        colors: [
            0xefebd4, 0xfdf6e3, 0x627300, 0xb0488c, 0x3f4c53, 0x5b6963, 0x2878a3, 0x9c6d00, 0xcc3937, 0x257d5a,
        ],
    },
    PresetDef {
        id: "one-dark",
        name: "One Dark",
        dark: true,
        colors: [
            0x21252b, 0x282c34, 0x61afef, 0xc678dd, 0xdcdfe4, 0x8c93a0, 0x56b6c2, 0xe5c07b, 0xe06c75, 0x98c379,
        ],
    },
    PresetDef {
        id: "ristretto",
        name: "Ristretto",
        dark: true,
        colors: [
            0x211c1c, 0x2c2525, 0xf38d70, 0xa8a9eb, 0xfff1f3, 0xa59a9c, 0x85dacc, 0xf9cc6c, 0xfd6883, 0xadda78,
        ],
    },
    PresetDef {
        id: "matte-black",
        name: "Matte Black",
        dark: true,
        colors: [
            0x0d0d0d, 0x151515, 0xe68e0d, 0xb8bec7, 0xeeeeee, 0x949494, 0x6ea8fe, 0xf4c152, 0xe86464, 0x72c87d,
        ],
    },
    PresetDef {
        id: "osaka-jade",
        name: "Osaka Jade",
        dark: true,
        colors: [
            0x111c18, 0x172620, 0x509475, 0xd2689c, 0xc1c497, 0x8da69a, 0x2dd5b7, 0xe5c736, 0xff5345, 0x549e6a,
        ],
    },
];

static PRESETS: LazyLock<Vec<ColorScheme>> = LazyLock::new(|| {
    PRESET_DEFS
        .iter()
        .map(|preset| ColorScheme {
            id: preset.id.to_owned(),
            name: preset.name.to_owned(),
            dark: preset.dark,
            colors: preset.colors,
        })
        .collect()
});

pub(super) fn all() -> &'static [ColorScheme] {
    PRESETS.as_slice()
}

pub(super) fn find(id: &str) -> Option<&'static PresetDef> {
    PRESET_DEFS.iter().find(|preset| preset.id == id)
}
