<p align="center"><img src="desktop/icons/phoenix.svg" width="96" height="96" alt=""></p>

<h1 align="center">Clash Phoenix</h1>

<p align="center">A native Rust and GPUI desktop client for Mihomo</p>

<p align="center">
  <a href="docs/README_zh.md">简体中文</a> · <a href="docs/README_es.md">Español</a> ·
  <a href="docs/README_fa.md">فارسی</a> · <a href="docs/README_ja.md">日本語</a> ·
  <a href="docs/README_ko.md">한국어</a> · <a href="docs/README_pt.md">Português</a> ·
  <a href="docs/README_ru.md">Русский</a>
</p>

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/preview_light.png">
  <img src="docs/preview_dark.png" alt="Clash Phoenix Home with profile and network controls, routing mode and live upload and download charts">
</picture>

Phoenix is an independent fork of [Clash Verge Rev](https://github.com/clash-verge-rev/clash-verge-rev).
The desktop interface is written in Rust. Its eight pages share a native window,
a keyboard finder and a live view of the running Mihomo core.

## Get started

1. Install a build from [this repository's releases](https://github.com/Georg1eWifey/clash-phoenix/releases)
   or [build from source](#build-from-source). For an archive, extract the entire directory before launching.
2. In **Profiles**, paste a subscription URL and choose **Import**, or use **New → Local** to open a YAML file.
   Select the profile you want to use.
3. Open **Proxies** to choose a node and check its latency. **Rule** mode follows your profile's routing rules.
4. On **Home**, enable **System Proxy** for applications that honor the operating system's proxy settings.
   **TUN** requires additional privileges and may require the service.

Phoenix has its own configuration directory. To migrate, keep a copy of your existing files and
import the profiles you use. Exit any other proxy manager before enabling system-wide routing.
Two clients can compete for the same ports, system proxy, DNS, TUN device or privileged service.

## Find your way around

- **Home** shows live traffic, core memory, connections and network status. Hover over the graph for
  a timestamp and exact rates. Switch between one, five and ten minutes, or toggle smoothing.
- **Proxies** groups nodes, remembers per-profile choices, and supports delay tests, sorting and chains.
- **Profiles** manages subscriptions, YAML, JavaScript enhancements and profile-specific rules.
- **Connections** lets you inspect and close sessions, arrange columns and create quick rules.
- **Rules** searches the active rule set and lists providers. **Logs** can pause and filter live messages.
- **Test** checks availability through the current route. **Settings** includes ports, DNS, the
  controller, backups, hotkeys, startup and appearance.

| Windows and Linux | macOS | Action |
| --- | --- | --- |
| Ctrl+K | ⌘K | Find a page or setting |
| Ctrl+F | ⌘F | Focus search where available |
| Ctrl+1 through Ctrl+8 | ⌘1 through ⌘8 | Open a page in your sidebar order |
| Ctrl+, | ⌘, | Open Settings |
| Ctrl+B | ⌘B | Toggle the sidebar |
| Ctrl+R | ⌘R | Refresh the current view |
| Ctrl+W | ⌘W | Close the dashboard |

Use **Settings → Theme Mode** to follow the system or choose Rosé Pine, Moon or Dawn.
The Phoenix mark follows the palette and custom accents. Maple Mono NF is bundled.
Search for **Graphics** to see the renderer and device. GPUI uses Direct3D 11 on Windows,
wgpu with Vulkan and OpenGL support on Linux, and Metal on macOS.

## Build from source

Install Rust with rustup and the [native platform prerequisites](CONTRIBUTING.md#development-setup).
Cargo uses the version pinned in [rust-toolchain.toml](rust-toolchain.toml).

```sh
cargo xtask prepare --release
cargo build --locked --release -p clash-phoenix
cargo xtask package
```

The last command writes to `target/release/dist`. Use `cargo xtask package --installer` for
platform installers. Preparation downloads the core, service helpers and geographic databases.
Keep these files with the app. The desktop build uses Cargo throughout.

## About this fork

The upstream starting point was [65ebc190](https://github.com/clash-verge-rev/clash-verge-rev/commit/65ebc19020012b793ff3d48ad273aa648b57635c).
Phoenix retains the compatible configuration and profile formats, the separately distributed
[Mihomo](https://github.com/MetaCubeX/mihomo) core and [service](https://github.com/clash-verge-rev/clash-verge-service-ipc).
It uses [GPUI](https://github.com/zed-industries/gpui), [GPUI Component](https://github.com/longbridge/gpui-component),
[Rosé Pine](https://rosepinetheme.com/en/palette/), [Maple Mono](https://github.com/subframe7536/maple-font)
and Material icons. See [licensing and credits](docs/NOTICE.md).

[Privacy](PRIVACY.md) · [Performance measurements](scripts/perf/GUIDE.md) ·
[Contributing](CONTRIBUTING.md) · [Changes](Changelog.md) · [GPL-3.0](LICENSE)
