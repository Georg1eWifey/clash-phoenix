# Licensing and credits

Clash Phoenix is an independent project whose code began as a modified version
of Clash Verge Rev under the [GNU General Public License version 3](../LICENSE).
Copyright in the upstream work remains with its respective authors, including
the Clash Verge and Clash Verge Rev contributors. Phoenix replaces the desktop
interface, integration, branding and build system and adapts the Rust backend.
See the
[upstream starting point](https://github.com/clash-verge-rev/clash-verge-rev/commit/65ebc19020012b793ff3d48ad273aa648b57635c)
and [upstream history](Changelog.history.md).

The controller client in [crates/phoenix-mihomo](../crates/phoenix-mihomo)
includes adapted code from the [original Mihomo integration](https://github.com/clash-verge-rev/tauri-plugin-mihomo/tree/43648f00f599762d7db96179d6737046cbf293b4).
Its source notices identify the original authors and revision.

## Bundled artwork and type

- [Phoenix artwork](../desktop/icons/phoenix.svg) is the source for the application
  and status icons. It is distributed with this project under the project license.
- [Maple Mono NF](https://github.com/subframe7536/maple-font) uses the
  [SIL Open Font License](../desktop/assets/fonts/MapleMono-LICENSE.txt).
- Country flags on Windows come from [Twemoji](https://github.com/jdecked/twemoji) artwork,
  licensed under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/), in the
  [Twemoji COLR](https://github.com/mozilla/twemoji-colr) font build. The bundled
  [font](../desktop/assets/fonts/TwemojiFlags.ttf) keeps only the flags and adds a space.
- [Google Material icons](https://github.com/google/material-design-icons) use the
  [Apache License 2.0](../desktop/assets/material/LICENSE).
- The theme presets are based on the published palettes of their namesakes,
  some with colors adjusted for contrast:
  [Rosé Pine](https://rosepinetheme.com/en/palette/) (Rosé Pine, Rosé Pine
  Moon, Rosé Pine Dawn), Tokyo Night (Tokyo Night, Tokyo Night Day), Catppuccin
  (Mocha, Latte), Gruvbox (Dark, Light), Nord (Nord, Nord Light), Dracula,
  Solarized (Dark, Light), Kanagawa (Kanagawa, Lotus), Everforest (Dark,
  Light), One Dark, Ristretto, Matte Black, and Osaka Jade.

## Runtime components

Rust dependency versions and source locations are recorded in [Cargo.lock](../Cargo.lock).
The core, privileged service helpers and geographic data have separate release cycles.
[Preparation metadata](../xtask/src/config.rs) identifies their sources and versions.
Redistributors should retain license and attribution files and provide corresponding
source for the specific binaries they distribute.
