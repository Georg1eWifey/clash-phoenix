<p align="center"><img src="../desktop/icons/phoenix.svg" width="96" height="96" alt=""></p>

<h1 align="center">Clash Phoenix</h1>

<p align="center">原生 Rust 与 GPUI 构建的 Mihomo 桌面客户端</p>

<p align="center">
  <a href="../README.md">English</a> · <a href="README_es.md">Español</a> ·
  <a href="README_fa.md">فارسی</a> · <a href="README_ja.md">日本語</a> ·
  <a href="README_ko.md">한국어</a> · <a href="README_pt.md">Português</a> ·
  <a href="README_ru.md">Русский</a>
</p>

<picture>
  <source media="(prefers-color-scheme: light)" srcset="preview_light.png">
  <img src="preview_dark.png" alt="Clash Phoenix 首页，包含订阅与网络控制、路由模式以及实时上传与下载图表">
</picture>

Phoenix 是 [Clash Verge Rev](https://github.com/clash-verge-rev/clash-verge-rev) 的独立分支。桌面界面采用 Rust 编写，八个页面共用一个原生窗口、键盘快速查找器以及运行中 Mihomo 核心的实时视图。

## 快速开始

1. 从[本仓库的发布页面](https://github.com/Georg1eWifey/clash-phoenix/releases)安装构建版本，或[从源码构建](#从源码构建)。若使用压缩包，请先完整解压整个目录后再启动。
2. 在**订阅**中粘贴订阅链接并选择**导入**，或通过**新建 → 本地**打开 YAML 文件，然后选中要使用的配置。
3. 打开**代理**选择节点并测试延迟。**规则**模式会按当前配置中的路由规则进行分流。
4. 在**首页**启用**系统代理**，供遵循操作系统代理设置的应用使用。**TUN** 需要更高权限，且可能需要系统服务支持。

Phoenix 使用独立的配置目录。如需迁移，请保留现有文件副本并导入正在使用的配置。在启用系统级路由前，请先退出其他代理管理工具。同时运行两个客户端可能会争用端口、系统代理、DNS、TUN 设备或特权服务。

## 界面与功能

- **首页**显示实时流量、核心内存、连接数和网络状态。将鼠标悬停在图表上可查看时间戳与精确速率，可切换 1 分钟、5 分钟和 10 分钟时间范围，或切换曲线平滑。
- **代理**按分组展示节点，按配置记住已选节点，并支持延迟测试、排序和链式代理。
- **订阅**管理订阅链接、YAML、JavaScript 增强脚本以及单配置专属规则。
- **连接**支持查看和关闭会话、调整列布局以及创建快速规则。
- **规则**支持搜索当前生效的规则集并列出规则提供者。**日志**可暂停和筛选实时消息。
- **测试**通过当前路由检测可用性。**设置**包含端口、DNS、外部控制器、备份、快捷键、启动项和外观。

| Windows 与 Linux | macOS | 操作 |
| --- | --- | --- |
| Ctrl+K | ⌘K | 查找页面或设置 |
| Ctrl+F | ⌘F | 聚焦当前页面搜索框（可用时） |
| Ctrl+1 至 Ctrl+8 | ⌘1 至 ⌘8 | 按侧边栏顺序打开对应页面 |
| Ctrl+, | ⌘, | 打开设置 |
| Ctrl+B | ⌘B | 切换侧边栏显示 |
| Ctrl+R | ⌘R | 刷新当前视图 |
| Ctrl+W | ⌘W | 关闭主面板 |

在**设置 → 主题模式**中可跟随系统，或选择 Rosé Pine、Moon 或 Dawn 配色。Phoenix 图标会随调色板和自定义强调色变化，并内置 Maple Mono NF 字体。在设置搜索中查找**图形**可查看当前渲染器与显卡设备。GPUI 在 Windows 上使用 Direct3D 11，在 Linux 上使用支持 Vulkan 与 OpenGL 的 wgpu，在 macOS 上使用 Metal。

## 从源码构建

请通过 rustup 安装 Rust 并准备好[各平台的原生构建前置依赖](../CONTRIBUTING.md#development-setup)。Cargo 会使用 [rust-toolchain.toml](../rust-toolchain.toml) 中固定的工具链版本。

```sh
cargo xtask prepare --release
cargo build --locked --release -p clash-phoenix
cargo xtask package
```

最后一条命令会将产物输出到 `target/release/dist`。如需生成各平台安装程序，请运行 `cargo xtask package --installer`。准备步骤会下载核心、服务辅助程序及地理数据库，请将这些文件与应用一同保留。桌面端构建全程使用 Cargo。

## 关于本分支

本分支基于上游提交 [65ebc190](https://github.com/clash-verge-rev/clash-verge-rev/commit/65ebc19020012b793ff3d48ad273aa648b57635c) 演进而来。Phoenix 保留了兼容的配置与订阅格式，以及单独分发的 [Mihomo](https://github.com/MetaCubeX/mihomo) 核心与[系统服务](https://github.com/clash-verge-rev/clash-verge-service-ipc)。项目使用了 [GPUI](https://github.com/zed-industries/gpui)、[GPUI Component](https://github.com/longbridge/gpui-component)、[Rosé Pine](https://rosepinetheme.com/en/palette/)、[Maple Mono](https://github.com/subframe7536/maple-font) 与 Material 图标。详见[许可与致谢](NOTICE.md)。

[隐私说明](../PRIVACY.md) · [性能测量](../scripts/perf/GUIDE.md) ·
[参与贡献](../CONTRIBUTING.md) · [变更记录](../Changelog.md) · [GPL-3.0](../LICENSE)
