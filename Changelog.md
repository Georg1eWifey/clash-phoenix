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
## v2.6.2

- **Mihomo 内核升级至 v1.19.35**

<details>
<summary><strong> ✨ 新增功能 </strong></summary>

- 新增「添加节点」：粘贴 12 种协议分享链接或 Base64 列表至已有或新建订阅，Web 订阅地址仍按原方式导入
- 新增节点独立保存：更新订阅后仍会保留，本地 YAML 及注释保持不变，可在「编辑节点」中查看
- 新增新建节点订阅时从其他订阅复制规则、规则集和代理组，代理组自动使用新订阅的节点
- 新增「主题设置」选择器：内置 22 套预设配色，支持搜索、键盘操作及按 10 种颜色自定义主题
- 新增主题联动：Logo、托盘图标、图表和代码编辑器均随当前主题变色
- 新增鼠标侧键前后翻页，以及按住或单击中键滚动页面
- 新增「点击 Logo」设置：默认打开搜索，可改为主题选择器、首页、设置或移动窗口
- 新增「从 Clash Verge 导入」：首次启动无配置时可复制订阅和设置，也可在「设置」>「Phoenix 高级设置」中打开，不修改原文件

**🖥️ Windows**

- 新增 Windows 节点名称显示国旗图标

</details>

<details>
<summary><strong> 🚀 优化改进 </strong></summary>

- 优化「连接」页表格排序：点击表头任意位置即可排序，流量列默认按从大到小排列
- 优化流量图表：窗口位于后台时持续记录采样，返回后不再出现空白断层
- 优化界面动效：为悬停、开关切换和页面导航增加动画，弹窗原地淡入
- 优化滚动体验：内容滚动时滚动条保持原位，设置弹窗支持平滑滚轮滚动
- 优化「代理」页工具栏图标及顺序，与 Clash Verge 保持一致
- 优化 WebDAV 备份：默认验证服务器证书，自签名服务器需在「WebDAV 设置」中开启「允许无效证书」

**🖥️ Windows**

- 优化 Windows 窗口按钮移入页眉，不再显示独立标题栏

</details>
