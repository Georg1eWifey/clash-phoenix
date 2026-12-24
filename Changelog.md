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
## v2.7.0

- **Mihomo 内核升级至 v1.19.35**

<details>
<summary><strong> 🐞 修复问题 </strong></summary>

- 修复订阅或扩展配置的校验无响应时一直等待，超过 90 秒会停止并提示
- 修复修改 PAC 内容后系统仍使用旧脚本
- 修复扩展配置中已停用的 `prepend-rules` 等写法被忽略却没有提示
- 修复未固定节点的自动选择分组也显示空白的固定标签
- 修复同名节点互相混淆：显示为配置中的节点、延迟结果互相覆盖
- 修复较长的文字把「全局扩展脚本」卡片的按钮挤出边框

</details>

<details>
<summary><strong> ✨ 新增功能 </strong></summary>

- 新增「用量」：在「连接」页按网站和应用统计流量，可只看走代理的部分，记录保留 30 天，默认关闭
- 新增节点下载测速：在「杂项设置」中开启后，可在「代理」页测试单个节点的下载速度
- 新增规则测试：在「规则」页输入网址，查看实际命中的规则和使用的节点
- 新增规则备注，以及单条规则的开关
- 新增「不走代理的应用」：选择始终直接连接的应用
- 新增托盘菜单「更新订阅」和「测试延迟」，无需打开窗口
- 新增将显示的日志保存为文件或全部复制
- 新增首页卡片排序，以及自选备份文件夹
- 新增全局扩展配置、热键通知的开关，以及「启动时关闭系统代理」
- 新增「连接」页显示和搜索嗅探到的主机名

**🖥️/🐧 Windows/Linux**

- 新增 Windows/Linux「网络规则」：连接指定网络时自动切换订阅或暂停代理

</details>

<details>
<summary><strong> 🚀 优化改进 </strong></summary>

- 优化延迟测试：整组测试时可单独测试某个节点，筛选后只测试显示的节点，并可调整同时测试的数量

</details>
