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

Clash Phoenix is a native desktop client for Mihomo written in Rust and GPUI. It is its own project, and it still reads the same config and profile formats as Clash Verge, so you can move your profiles over.

Measured on v2.6.1 on one Windows 11 machine (RTX 4070 SUPER) against the Tauri build of Clash Verge Rev: Home is usable in 220 ms vs 577 ms and uses around 81 MiB vs 263 MiB of memory. A 100k-rule list is visible in 345 ms vs 1,015 ms. That's just one machine; the method is in [scripts/perf/GUIDE.md](scripts/perf/GUIDE.md).

## Themes and node links

![Six Clash Phoenix Home pages side by side in different themes](docs/themes.png)

The theme picker has 22 presets with search and keyboard control, plus custom themes built from ten colors. The logo, tray icon, charts, and code editors follow the theme.

![The Add nodes dialog creating a new profile from pasted links with rules copied from another profile](docs/add_nodes.png)

You can paste share links (`ss`, `ssr`, `vmess`, `vless`, `trojan`, `anytls`, `hysteria`, `hysteria2`, `tuic`, `wireguard`, `http`, `socks`) or a Base64 list into an existing profile or a new one. Web subscription URLs still import as subscriptions. A new profile can copy the rules, rule providers, and proxy groups of another profile, and the copied groups use the new profile's nodes. Added nodes survive subscription refreshes, show up under Edit Proxies, and leave local YAML files unchanged, comments included.

## Ad blocking

![The Ad Blocking dialog with AdGuard DNS filter and EasyList added to a subscription](docs/ad_blocking.png)

Pick blocklists for each subscription under Ad Blocking in the ⋮ menu of its card. There are 12 to choose from, including EasyList, EasyPrivacy, OISD, HaGeZi, and AdGuard, and you can paste the URL of any other Adblock filter, hosts file, or domain list. Phoenix turns them into Mihomo rule sets, renews them daily, and rejects matching domains ahead of the subscription's own rules. Sites under Allowed Sites always get through, and one switch pauses the blocking.

It works in Rule mode and only sees domains. Ads served from the same address as the content, such as on YouTube, stay, and a tracking company's own website can be blocked along with its trackers. Apps under Apps Without Proxy aren't filtered.

## Install

Download a build from [Releases](https://github.com/luminebitten/clash-phoenix/releases):

- Windows: `setup.exe` (x64, arm64). Not code signed, so SmartScreen may warn.
- macOS: `.dmg` (Intel, Apple Silicon). Not notarized, so Gatekeeper will complain on first launch.
- Linux: `.deb` and `.rpm` (x64, arm64, armv7). The armv7 build only runs on Wayland.

The app checks for updates once a day, downloads them in the background and shows a button in the sidebar when one is ready to install. You can turn that off in Settings. Linux was tested in a VM under Sway on native Wayland. Hyprland and macOS haven't been tested by hand.

Close any other proxy manager before turning on system proxy or TUN, or they'll fight over ports, DNS, TUN, and the service. Phoenix uses its own config directory (`io.github.georg1ewifey.clash-phoenix`) and leaves your Verge config alone. On first run it offers to copy your Clash Verge subscriptions and settings over. You can also do that later from Settings > Advanced Settings.

## Shortcuts

| Windows / Linux | macOS | Action |
| --- | --- | --- |
| `Ctrl+K` | `⌘K` | Jump to a page or setting |
| `Ctrl+F` | `⌘F` | Focus search on the current page |
| `Ctrl+1` to `Ctrl+8` | `⌘1` to `⌘8` | Switch page by sidebar order |
| `Ctrl+,` | `⌘,` | Open Settings |
| `Ctrl+B` | `⌘B` | Toggle sidebar |
| `Ctrl+W` | `⌘W` | Hide window to tray |

Mouse side buttons go back and forward through pages. Hold the middle button and move to scroll, or click it once to keep scrolling until the next click. Middle-button scrolling is off on Linux, where it pastes.

Clicking the logo opens search by default. Settings > Logo Click changes it to the theme picker, Home, Settings, moving the window on Windows, or nothing on other systems.

## Build

Install Rust through rustup (pinned in [rust-toolchain.toml](rust-toolchain.toml)) and the native prerequisites listed in [CONTRIBUTING.md](CONTRIBUTING.md#development-setup).

```sh
cargo xtask prepare --release
cargo build --locked --release -p clash-phoenix
cargo xtask package
```

`prepare` downloads Mihomo and the bundled runtime files (service helpers, geo databases); keep them next to the binary. `package` writes a portable archive (or `.app` bundle on macOS) to `target/release/dist`. Pass `--installer` to build the platform installers too.

Pushing a version tag has GitHub Actions build and publish every target; see [Releasing](CONTRIBUTING.md#releasing).

## Credits

Started from [Clash Verge Rev](https://github.com/clash-verge-rev/clash-verge-rev) at [65ebc190](https://github.com/clash-verge-rev/clash-verge-rev/commit/65ebc19020012b793ff3d48ad273aa648b57635c). Uses [Mihomo](https://github.com/MetaCubeX/mihomo), [clash-verge-service-ipc](https://github.com/clash-verge-rev/clash-verge-service-ipc), [GPUI](https://github.com/zed-industries/gpui), [GPUI Component](https://github.com/longbridge/gpui-component), and [Maple Mono](https://github.com/subframe7536/maple-font). The built-in themes use the [Rosé Pine](https://rosepinetheme.com/en/palette/) palette and others. Every source, with full licensing and attribution, is in [docs/NOTICE.md](docs/NOTICE.md).

[Privacy](PRIVACY.md) · [Contributing](CONTRIBUTING.md) · [Changelog](Changelog.md) · [GPL-3.0](LICENSE)
