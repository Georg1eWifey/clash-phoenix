<p align="center"><img src="../desktop/icons/phoenix.svg" width="96" height="96" alt=""></p>

<h1 align="center">Clash Phoenix</h1>

<p align="center">
  <a href="../README.md">English</a> · <a href="README_es.md">Español</a> ·
  <a href="README_fa.md">فارسی</a> · <a href="README_ja.md">日本語</a> ·
  <a href="README_ko.md">한국어</a> · <a href="README_pt.md">Português</a> ·
  <a href="README_ru.md">Русский</a>
</p>

<picture>
  <source media="(prefers-color-scheme: light)" srcset="zh/preview_light.png">
  <img src="zh/preview_dark.png" alt="Clash Phoenix">
</picture>

Clash Phoenix 是用 Rust 和 GPUI 写的 Mihomo 原生桌面客户端。这是个独立项目，配置和订阅格式依然兼容 Clash Verge，可以直接把原来的订阅迁过来。

在 v2.6.1 上用一台 Windows 11 机器（RTX 4070 SUPER）和 Clash Verge Rev 的 Tauri 版对比测过：首页到可操作是 220 ms 对 577 ms，内存占用大概 81 MiB 对 263 MiB；10 万条规则列表显示出来是 345 ms 对 1,015 ms。这只是单机数据，测法写在 [scripts/perf/GUIDE.md](../scripts/perf/GUIDE.md)。

## 主题和节点链接

![六个不同主题的 Clash Phoenix 首页并排展示](zh/themes.webp)

主题选择器内置 22 个预设，支持搜索和键盘操作，也可以用十种颜色自定义主题。Logo、托盘图标、图表和代码编辑器都会跟着主题变。

![「添加节点」对话框正在用粘贴的链接新建订阅，并从另一个订阅复制规则](zh/add_nodes.png)

可以把分享链接（`ss`、`ssr`、`vmess`、`vless`、`trojan`、`anytls`、`hysteria`、`hysteria2`、`tuic`、`wireguard`、`http`、`socks`）或 Base64 列表粘贴到已有订阅或新建订阅里。网页订阅链接还是照常按订阅导入。新建订阅时可以复制另一个订阅的规则、规则集和代理组，复制过来的代理组会自动用上新订阅里的节点。添加的节点在更新订阅后不会丢，会出现在「编辑节点」里，也不会改动本地 YAML 文件（注释也会原样保留）。

## 广告拦截

![「广告拦截」对话框，订阅已添加 AdGuard DNS filter 和 EasyList](zh/ad_blocking.png)

在订阅卡片的 ⋮ 菜单里打开「广告拦截」，就能给每个订阅单独选拦截列表。内置 12 个可选，包括 EasyList、EasyPrivacy、OISD、HaGeZi 和 AdGuard，也可以粘贴其他 Adblock 过滤规则、hosts 文件或域名列表的网址。Phoenix 会把它们转成 Mihomo 规则集，每天更新，并在订阅自己的规则之前拒绝匹配的域名。「允许的网站」里的网站始终可以访问，还有一个开关可以随时暂停拦截。

拦截只在规则模式下生效，而且只看域名。和内容来自同一地址的广告（比如 YouTube）拦不掉，跟踪服务公司自己的官网也可能一起被拦。「不走代理的应用」不受影响。

## 安装

去 [Releases](https://github.com/luminebitten/clash-phoenix/releases) 下载对应版本：

- Windows：`setup.exe`（x64、arm64）。没做代码签名，SmartScreen 可能会弹窗提醒。
- macOS：`.dmg`（Intel、Apple Silicon）。没做公证，首次打开 Gatekeeper 会拦一下。
- Linux：`.deb` 和 `.rpm`（x64、arm64、armv7）。armv7 版本只支持 Wayland。

应用每天检查一次更新，后台下好之后，有新版本可装时会在侧边栏显示一个按钮，不想自动检查可以在「设置」里关掉。Linux 只在虚拟机里的原生 Wayland + Sway 下测过；Hyprland 和 macOS 还没手动测过。

开系统代理或 TUN 之前，先把别的代理工具退掉，不然会抢端口、DNS、TUN 和系统服务。Phoenix 用自己的配置目录（`io.github.georg1ewifey.clash-phoenix`），不会动你原来的 Verge 配置。首次启动时会提示你把 Clash Verge 的订阅和设置复制过来。之后也可以在「设置」>「Phoenix 高级设置」里操作。

## 快捷键

| Windows / Linux | macOS | 操作 |
| --- | --- | --- |
| `Ctrl+K` | `⌘K` | 跳转到页面或设置 |
| `Ctrl+F` | `⌘F` | 聚焦当前页搜索框 |
| `Ctrl+1` 到 `Ctrl+8` | `⌘1` 到 `⌘8` | 按侧边栏顺序切换页面 |
| `Ctrl+,` | `⌘,` | 打开设置 |
| `Ctrl+B` | `⌘B` | 折叠/展开侧边栏 |
| `Ctrl+W` | `⌘W` | 隐藏窗口到托盘 |

鼠标侧键可以后退和前进切换页面。按住中键移动可以滚动，或者点一下中键进入自动滚动，再点一下退出。Linux 上中键用于粘贴，所以中键滚动是关闭的。

点 Logo 默认打开搜索。在「设置」>「点击 Logo」里可以改成打开主题选择器、首页、设置、移动窗口（Windows），或者在其他系统上设为无操作。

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

起步于 [Clash Verge Rev](https://github.com/clash-verge-rev/clash-verge-rev) 的 [65ebc190](https://github.com/clash-verge-rev/clash-verge-rev/commit/65ebc19020012b793ff3d48ad273aa648b57635c)。用到了 [Mihomo](https://github.com/MetaCubeX/mihomo)、[clash-verge-service-ipc](https://github.com/clash-verge-rev/clash-verge-service-ipc)、[GPUI](https://github.com/zed-industries/gpui)、[GPUI Component](https://github.com/longbridge/gpui-component) 和 [Maple Mono](https://github.com/subframe7536/maple-font)。内置主题使用了 [Rosé Pine](https://rosepinetheme.com/en/palette/) 等配色。所有来源以及完整的许可和署名说明见 [docs/NOTICE.md](NOTICE.md)。

[隐私说明](../PRIVACY.md) · [参与贡献](../CONTRIBUTING.md) · [更新日志](../Changelog.md) · [GPL-3.0](../LICENSE)
