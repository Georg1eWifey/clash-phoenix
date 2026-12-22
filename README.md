<p align="center"><img src="desktop/icons/phoenix.svg" width="96" height="96" alt=""></p>

<h1 align="center">Clash Phoenix</h1>

<p align="center">
  <a href="docs/README_zh.md">简体中文</a> · <a href="docs/README_es.md">Español</a> ·
  <a href="docs/README_fa.md">فارسی</a> · <a href="docs/README_ja.md">日本語</a> ·
  <a href="docs/README_ko.md">한국어</a> · <a href="docs/README_pt.md">Português</a> ·
  <a href="docs/README_ru.md">Русский</a>
</p>

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/preview_light.png">
  <img src="docs/preview_dark.png" alt="Clash Phoenix">
</picture>

I forked [Clash Verge Rev](https://github.com/clash-verge-rev/clash-verge-rev) and replaced the Tauri/React UI with native Rust and GPUI. It still runs Mihomo underneath and keeps the same config and profile formats.

Measured on one Windows 11 machine (RTX 4070 SUPER) against the original Tauri build: Home is usable in 220 ms vs 577 ms and uses around 81 MiB vs 263 MiB of memory. A 100k-rule list is visible in 345 ms vs 1,015 ms. That's just one machine; the method is in [scripts/perf/GUIDE.md](scripts/perf/GUIDE.md).

## Install

Download a build from [Releases](https://github.com/Georg1eWifey/clash-phoenix/releases):

- Windows: `setup.exe` (x64, arm64). Not code signed, so SmartScreen may warn.
- macOS: `.dmg` (Intel, Apple Silicon). Not notarized, so Gatekeeper will complain on first launch.
- Linux: `.deb` and `.rpm` (x64, arm64, armv7). The armv7 build only runs on Wayland.

The app checks for updates once a day, downloads them in the background and shows a button in the sidebar when one is ready to install. You can turn that off in Settings. Linux was tested in a VM under Sway on native Wayland. Hyprland itself and macOS haven't been tested by hand.

Close any other proxy manager before turning on system proxy or TUN, or they'll fight over ports, DNS, TUN, and the service. Phoenix uses its own config directory (`io.github.georg1ewifey.clash-phoenix`) and leaves your Verge config alone, so import your profiles if you're moving over.

## Shortcuts

| Windows / Linux | macOS | Action |
| --- | --- | --- |
| `Ctrl+K` | `⌘K` | Jump to a page or setting |
| `Ctrl+F` | `⌘F` | Focus search on the current page |
| `Ctrl+1` to `Ctrl+8` | `⌘1` to `⌘8` | Switch page by sidebar order |
| `Ctrl+,` | `⌘,` | Open Settings |
| `Ctrl+B` | `⌘B` | Toggle sidebar |
| `Ctrl+W` | `⌘W` | Hide window to tray |

## Build

Install Rust through rustup (pinned in [rust-toolchain.toml](rust-toolchain.toml)) and the native prerequisites listed in [CONTRIBUTING.md](CONTRIBUTING.md#development-setup).

```sh
cargo xtask prepare --release
cargo build --locked --release -p clash-phoenix
cargo xtask package
```

`prepare` downloads Mihomo and the bundled runtime files (service helpers, geo databases); keep them next to the binary. `package` writes a portable archive (or `.app` bundle on macOS) to `target/release/dist`. Pass `--installer` if you want platform installers instead.

Pushing a version tag has GitHub Actions build and publish every target; see [Releasing](CONTRIBUTING.md#releasing).

## Credits

Forked from [Clash Verge Rev](https://github.com/clash-verge-rev/clash-verge-rev) at [65ebc190](https://github.com/clash-verge-rev/clash-verge-rev/commit/65ebc19020012b793ff3d48ad273aa648b57635c). Uses [Mihomo](https://github.com/MetaCubeX/mihomo), [clash-verge-service-ipc](https://github.com/clash-verge-rev/clash-verge-service-ipc), [GPUI](https://github.com/zed-industries/gpui), [GPUI Component](https://github.com/longbridge/gpui-component), [Rosé Pine](https://rosepinetheme.com/en/palette/), and [Maple Mono](https://github.com/subframe7536/maple-font). Full licensing and attribution are in [docs/NOTICE.md](docs/NOTICE.md).

[Privacy](PRIVACY.md) · [Contributing](CONTRIBUTING.md) · [Changelog](Changelog.md) · [GPL-3.0](LICENSE)
