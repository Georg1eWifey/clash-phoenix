<!-- Release-notes skeleton. Entries accumulate in ./Changelog.md as PRs land;
     before publishing a release, distill them:
     - user-visible changes only — no dev tooling, CI fixes, or refactors whose
       effect is already covered by another entry
     - describe outcomes, not internals: no internal module names, IPC or
       protocol details, or implementation mechanics — write what the user
       observes, not how the code achieves it
     - one line per theme: merge entries that share a root cause
     - each entry fits a single readable line (about 60 CJK characters); if it
       overflows, it is packing multiple themes or detail that belongs in the
       linked issue/PR — split it or drop the detail
     - line grammar: open with a verb (修复/新增/优化), with the platform
       first (Windows/macOS/Linux) when the change is platform-specific;
       merge sub-symptoms as 主题：症状、症状; full-width punctuation,
       「」 for UI labels, backticks for config keys and commands
     - omit the redundant suffix 「的问题」; end with the concrete symptom
       or outcome instead
     - platform entries sit under their platform heading (bold, emoji
       prefixed, ordered Windows/macOS/Linux, combined for pairs like
       macOS/Linux) at the end of their section;
       scripts/release/group-platforms.sh regroups, --check verifies
     HTML comments are stripped by the update dialog's sanitizer and hidden on
     GitHub, so they never reach users. -->
## v2.6.1

- **Mihomo 内核升级至 v1.19.35**

<details>
<summary><strong> 🐞 修复问题 </strong></summary>

- 修复扩展脚本计算的监听端口可能导致配置校验失败

</details>

<details>
<summary><strong> ✨ 新增功能 </strong></summary>

- 新增 Clash Phoenix 原生桌面界面，支持 Rosé Pine 三套配色和随主题变色的图标
- 新增全局搜索，可用 Ctrl+K 或 ⌘K 快速进入页面和设置项
- 新增自动更新，后台下载并校验新版本，完成后在侧边栏提示安装
- 新增实时流量图表，支持切换时间范围和查看采样时刻的上传与下载速度
- 新增「图形与显示」，可查看渲染器、显卡、驱动和显示缩放
- 新增按订阅和代理组保存的代理链，可像普通节点一样切换并直接替换链中节点
- 新增「代理链概览」，可查看已启用的分组、全部断开或清理未使用的代理链
- 新增「连接」页按链路中的代理组名或节点名搜索连接

</details>

<details>
<summary><strong> 🚀 优化改进 </strong></summary>

- 优化大规模规则列表的加载、搜索和内存占用
- 优化代理组切换和节点列表滚动，减少密集操作时的卡顿
- 优化订阅下载：响应大小上限由 4 MiB 提高至 8 MiB
- 优化「链式代理」风险提示，已有代理链连接时再次进入不再弹窗
- 优化代理链，断开后自动移除运行配置中的对应节点，保留已保存的链路
- 优化「连接」页表格排序：切换页面或重启后保留排序列和方向
- 优化安装包体积：不再内置 Mihomo Alpha 内核，首次切换时提示下载并显示进度

</details>
