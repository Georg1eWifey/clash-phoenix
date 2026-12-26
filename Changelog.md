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
## v2.8.0

- **Mihomo 内核升级至 v1.19.35**

<details>
<summary><strong> 🐞 修复问题 </strong></summary>

- 修复「日志」页中换行的错误信息与下一行重叠
- 修复深色主题下菜单和首页节点选择框的悬停项没有高亮
- 修复「设置」页搜索框的边框穿过标签文字

</details>

<details>
<summary><strong> ✨ 新增功能 </strong></summary>

- 新增「广告拦截」：在订阅菜单中为每个订阅选择 EasyList、OISD 等拦截列表，或粘贴其他列表的网址，每天自动更新
- 新增「允许的网站」，不受拦截列表影响，并可随时暂停广告拦截

</details>

<details>
<summary><strong> 🚀 优化改进 </strong></summary>

- 优化新安装的默认设置：使用 Dracula 主题，切换到其他窗口时流量统计继续刷新

</details>

### English

- **Mihomo core v1.19.35**

<details>
<summary><strong> 🐞 Bug Fixes </strong></summary>

- Fixed error messages with a line break overlapping the next row on the Logs page
- Fixed hovered items not being highlighted in menus and the Home node picker in dark themes
- Fixed the border of the search field on the Settings page crossing its label

</details>

<details>
<summary><strong> ✨ New Features </strong></summary>

- Added Ad Blocking: choose blocklists such as EasyList and OISD for each subscription from its menu, or paste the URL of another list; lists renew daily
- Added Allowed Sites, which blocklists never block, and a switch that pauses ad blocking

</details>

<details>
<summary><strong> 🚀 Improvements </strong></summary>

- Improved the defaults of new installs: the Dracula theme, and traffic statistics that keep updating while another window is in use

</details>
