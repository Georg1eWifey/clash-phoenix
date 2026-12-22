<p align="center"><img src="../desktop/icons/phoenix.svg" width="96" height="96" alt=""></p>

<h1 align="center">Clash Phoenix</h1>

<p align="center">
  <a href="../README.md">English</a> · <a href="README_es.md">Español</a> ·
  <a href="README_fa.md">فارسی</a> · <a href="README_ja.md">日本語</a> ·
  <a href="README_ko.md">한국어</a> · <a href="README_pt.md">Português</a> ·
  <a href="README_ru.md">Русский</a>
</p>

<picture>
  <source media="(prefers-color-scheme: light)" srcset="preview_light.png">
  <img src="preview_dark.png" alt="Clash Phoenix">
</picture>

我从 [Clash Verge Rev](https://github.com/clash-verge-rev/clash-verge-rev) fork 了过来，把原来的 Tauri/React 界面换成了原生 Rust 和 GPUI。底层跑的还是 Mihomo 内核，配置和订阅格式也和原来一样。

在一台 Windows 11 机器（RTX 4070 SUPER）上和原版 Tauri 对比测过：首页到可操作是 220 ms 对 577 ms，内存占用大概 81 MiB 对 263 MiB；10 万条规则列表显示出来是 345 ms 对 1,015 ms。这只是单机数据，测法写在 [scripts/perf/GUIDE.md](../scripts/perf/GUIDE.md)。

## 安装

去 [Releases](https://github.com/Georg1eWifey/clash-phoenix/releases) 下载对应版本：

- Windows：`setup.exe`（x64、arm64）。没做代码签名，SmartScreen 可能会弹窗提醒。
- macOS：`.dmg`（Intel、Apple Silicon）。没做公证，首次打开 Gatekeeper 会拦一下。
- Linux：`.deb` 和 `.rpm`（x64、arm64、armv7）。armv7 版本只支持 Wayland。

应用每天检查一次更新，后台下好之后，有新版本可装时会在侧边栏显示一个按钮，不想自动检查可以在「设置」里关掉。Linux 只在虚拟机里的原生 Wayland + Sway 下测过；Hyprland 和 macOS 还没手动测过。

开系统代理或 TUN 之前，先把别的代理工具退掉，不然会抢端口、DNS、TUN 和系统服务。Phoenix 用自己的配置目录（`io.github.georg1ewifey.clash-phoenix`），不会动你原来的 Verge 配置，迁过来直接把订阅导入进来就行。

## 快捷键

| Windows / Linux | macOS | 操作 |
| --- | --- | --- |
| `Ctrl+K` | `⌘K` | 跳转到页面或设置 |
| `Ctrl+F` | `⌘F` | 聚焦当前页搜索框 |
| `Ctrl+1` 到 `Ctrl+8` | `⌘1` 到 `⌘8` | 按侧边栏顺序切换页面 |
| `Ctrl+,` | `⌘,` | 打开设置 |
| `Ctrl+B` | `⌘B` | 折叠/展开侧边栏 |
| `Ctrl+W` | `⌘W` | 隐藏窗口到托盘 |

## 编译

先用 rustup 装好 Rust（版本锁在 [rust-toolchain.toml](../rust-toolchain.toml)），再把 [CONTRIBUTING.md](../CONTRIBUTING.md#development-setup) 里列的原生编译依赖装上。

```sh
cargo xtask prepare --release
cargo build --locked --release -p clash-phoenix
cargo xtask package
```

`prepare` 会把 Mihomo 内核和打包要用的运行时文件（服务辅助程序、geo 数据库）下下来，留着跟可执行文件放一起就行。`package` 会在 `target/release/dist` 生成便携压缩包（macOS 上是 `.app` 包）；如果还想要各平台安装包，加上 `--installer`。

推送版本 tag 会触发 GitHub Actions 自动编译并发布全平台构建，具体看[发布流程](../CONTRIBUTING.md#releasing)。

## 致谢

基于 [Clash Verge Rev](https://github.com/clash-verge-rev/clash-verge-rev) 的 [65ebc190](https://github.com/clash-verge-rev/clash-verge-rev/commit/65ebc19020012b793ff3d48ad273aa648b57635c) 修改。用到了 [Mihomo](https://github.com/MetaCubeX/mihomo)、[clash-verge-service-ipc](https://github.com/clash-verge-rev/clash-verge-service-ipc)、[GPUI](https://github.com/zed-industries/gpui)、[GPUI Component](https://github.com/longbridge/gpui-component)、[Rosé Pine](https://rosepinetheme.com/en/palette/) 和 [Maple Mono](https://github.com/subframe7536/maple-font)。完整的许可和署名说明见 [docs/NOTICE.md](NOTICE.md)。

[隐私说明](../PRIVACY.md) · [参与贡献](../CONTRIBUTING.md) · [更新日志](../Changelog.md) · [GPL-3.0](../LICENSE)
