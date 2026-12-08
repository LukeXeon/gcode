# GCode 方案

> 版本：v1（2026-12-08）
> 依据：本机 Gemini.app 1.153.4.1690（macOS 27.2，arm64）的实测与逆向结果，以及 [LukeXeon/gemini-jailbreak](https://github.com/LukeXeon/gemini-jailbreak) 的实现。

---

## 0. 结论

- GCode 是一个 Tauri 2 应用，内部包含三部分：MCP 服务器、Gemini 驱动器和类 IDE 的界面。Gemini.app 作为隐藏的引擎在后台运行，你只看 GCode 的窗口。
- 额度：走 Gemini app 的「任务」模式（与「对话」共用 Gemini App 额度池），不进入 Gemini 里的「Antigravity / 代码模式」（由 `Helpers/agy` 驱动，属于 Antigravity 额度池）。
- 与你原设想有三处不同（理由见第 3 节）：
  1. **不再需要独立的网关进程**。Gemini 支持直接连接本机 loopback 上的 HTTP MCP 端点，GCode 自己就是这个 MCP 服务器，工具在 GCode 进程内执行（不受沙盒限制），不再需要 gemini-jailbreak 的 daemon、bridge 和 Desktop Commander。
  2. **审批放在 GCode 里做，不去点 Gemini 的「允许」**。Gemini 对 MCP 工具的确认是模型层的「需要输入内容」，每批准一次就多耗一轮任务额度，多一次往返。在你现有对话的 AX 树里，能看到你手打的「允许」就是一条单独的用户轮次。GCode 让 Gemini 不再询问，由 GCode 按权限模式自动放行或弹出审批卡。不经过 GCode MCP 的 Gemini 原生确认（联网、下载 Python 包等）仍按模式自动点击，或镜像到 GCode 里由你决定。
  3. **用 `sid` 把每次工具调用对应到 GCode 会话**。Gemini 每轮都会新建、再销毁 MCP 连接，无法靠长连接识别会话。所有工具都把 `sid` 作为必填参数，GCode 据此分流，因此支持多个会话并行。

---

## 0.5 M0 实测结论（2026-12-08，Gemini 1.153.4.1690）

这些结论推翻或细化了下文第 1–3 节里的部分假设，实现以这里为准。

| 验证项 | 结果 | 对实现的影响 |
|--------|------|-------------|
| HTTP 直连 MCP | `~/.gemini/config/mcp_config.json` 写 `{"mcpServers":{"gcode":{"serverUrl":"http://127.0.0.1:<port>/mcp","headers":{"Authorization":"Bearer <token>"},"description":"…"}}}` 即可，Gemini 重启后生效。`headers` 会原样带上，`description` 会作为服务器说明交给模型 | 不需要 stdio 桥，不需要插件，也不需要在 Gemini 界面里注册。这类条目不会出现在 Gemini 的「自定义应用」列表里 |
| 插件目录 | `~/.gemini/plugins/` 和 `~/.gemini/config/plugins/` 下的 `plugin.json` 都没有被加载 | 放弃插件方案，规则全部写进 `description` |
| 协议细节 | Gemini 的协议版本是 `2025-11-25`；每轮先 initialize，再 GET（SSE，返回 405 即可），然后才 tools/call | 用 rmcp 的无状态 JSON 模式 |
| 工具清单缓存 | `tools/list` 在 Gemini 启动后只调用一次，之后改了 URL 也不会重新拉取 | GCode 每次启动都重启 Gemini，保证工具清单是最新的 |
| **单次调用时限** | Gemini 在约 **20 秒**后放弃这次 tools/call（日志 `Timed out calling`），这个时限由云端下发，本地无法调大 | 每次工具调用必须在约 14 秒内返回。长命令改为后台运行，再由 `bash_output` 续读输出 |
| destructiveHint=false | 不弹任何确认，直接调用 | 只读工具这样标注 |
| destructiveHint=true | 在同一轮里弹出内联确认卡（「要运行“Xxx”吗？」，带 `#tab_stop_允许` / `#tab_stop_取消` 两个按钮），卡片会列出**全部参数原文**。点「允许」后同一轮继续执行，**不会产生新的用户轮次，也不受 20 秒时限影响** | 审批就用 Gemini 自己的确认卡：GCode 读出卡片里的参数，在自己的界面里展示，再按权限模式代你点允许或取消。这和你最初的设想一致 |
| 隐藏状态下的写操作 | 填文本（设置 AXValue）、点发送、切换任务模式、点确认卡、点侧栏打开对话，全部可以在隐藏状态下完成 | 不需要虚拟显示器 |
| 模型选择 | 模型弹窗在隐藏状态下不会出现；但菜单「编辑 › 下一个模型」在隐藏时可用，`#tab_stop_model_selector` 的描述就是当前模型名。任务模式下有 Neon、Carbon、Hydrogen 三个模型 | 用菜单循环切换来枚举和选择模型 |
| 打开对话 | `open -g googlegemini://conversation/<c_id>` 不会激活窗口；`googlegemini://newchat` **会**激活窗口 | 新建对话用 AX 点「发起新对话」按钮 |
| 读取答复 | 答复所在的 AXStaticText 或 AXGroup，其 `AXDescription` 就是 **Markdown 原文**（含代码块和表格） | 不需要借助剪贴板 |
| 轮次状态 | 运行中会出现 `#stop_button`；侧栏行的描述是「“标题”，进行中 / 需要注意 / 准备就绪」 | 前台对话看停止按钮，后台对话看侧栏状态 |
| 多会话 | 切到别的对话后，原任务和它的 MCP 调用都照常进行 | 支持多会话并行 |
| 旧方案清理 | jailbreak 的 LaunchAgent 已卸载、文件已移到废纸篓，`shell` 连接器已从 Gemini 中移除 | — |

---

## 1. 已核实的事实

| # | 事实 | 证据 | 对方案的影响 |
|---|------|------|-------------|
| 1 | Gemini 主进程没有启用 App Sandbox，但它启动的本地 stdio MCP 子进程会被单独沙盒化（沙盒档位为「默认」或「完整访问权限」） | entitlements 中 `app-sandbox=false`；诊断日志有 `Spawned sandboxed MCP server`；有 `CUSTOM_MCP_SANDBOX_MODE_*` 文案 | 工具放在 GCode 进程里执行，就不受这层沙盒影响 |
| 2 | 本地 MCP 工具只在任务模式下，或在新对话里被 @ 提及时才会运行 | `CUSTOM_MCP_LOCAL_TASK_MODE_HINT` | 发送前必须切到「任务」，首条消息要 @GCode |
| 3 | Gemini 支持本机 HTTP MCP 端点（只允许 loopback），传输方式只能是 Streamable HTTP，不支持旧版 SSE | 二进制字符串 `local HTTP MCP endpoint fails to connect`、`Skipping mcp_config.json entry with non-loopback HTTP command`、`CUSTOM_MCP_REGISTRATION_LEGACY_SSE_TRANSPORT_ERROR` | GCode 直接提供 HTTP MCP 服务 |
| 4 | Gemini 会读取 `~/.gemini/config/mcp_config.json`（与 Antigravity CLI 共用），也会读取 `~/.gemini/plugins/<id>/plugin.json` 插件。插件可以带 skill、slash 命令和 MCP 配置 | `McpServerRegistry loadMcpConfigFile`、`LocalPluginLoader loadLocalPlugins`；插件 manifest 的字段有 `skill_entries / slash_command / mcp_servers / mcp_config_path`；内置示例 `BundledPlugins.bundle/video-studio` | 可以自动配置，不需要你手动填表 |
| 5 | 已注册的本地 MCP 存放在 `~/Library/Application Support/com.google.GeminiMacOS/Data/custom-local-mcp-servers.store`（Core Data）。服务器说明 `serverDescription` 会作为指令交给模型，内置 server 都用 `<critical_rule>` 的写法。工具清单及其注解在注册时就被缓存（`supportedOperationsData`） | 读取了该 store 的副本 | 说明文字就是我们的「系统提示」通道；工具清单变化后需要重新注册 |
| 6 | 模型通过 `client:list_mcp` / `client:execute_mcp` 调用本地 MCP，调用时会带上 `destructiveHint`，Gemini 据此决定是否要求确认 | 日志 `Calling '…' on server '…' (destructiveHint: true/false)` | 工具声明为非破坏性，Gemini 就不再询问 |
| 7 | MCP 客户端按「对话 × 轮次」创建，每轮结束时销毁 | 日志 `Started and cached MCP client … in chat …` / `Stopping 1 MCP client(s) for chat` | 需要用 `sid` 关联会话 |
| 8 | AX 树结构清楚，控件带有稳定的 ID：会话行 `sidebar.conversation.c_<id>`、模型选择器 `tab_stop_model_selector`、`copy-button`、`chat.turnNavigationScrubber`；输入框是 AXTextArea；URL scheme 有 `googlegemini://newchat`、`googlegemini://conversation/…` | 用 Swift 脚本 dump 了实时 AX 树；检索二进制字符串 | 驱动器可以用 ID 和本地化 key 定位控件，不依赖坐标 |
| 9 | Gemini 隐藏后 AX 树仍然完整可读（可见时 493 个节点，隐藏后也是 493 个） | 实测 | 可以「隐藏 Gemini、读它的界面」。**隐藏状态下的写操作（填文本、点发送）还没测**，测它会用你的账号真发消息，放到 M0 验证 |
| 10 | Gemini App 的对话和任务模式共用 Gemini App 额度池；Antigravity（桌面版、IDE、CLI）是独立的额度池 | [coding1024 文章](https://blog.coding1024.com/en/posts/double-gemini-quota-antigravity/)，该文引用了 Google One「each product has its own AI usage limits」 | 走任务模式 + MCP，不碰代码模式 |
| 11 | Gemini 里的「Antigravity」开关就是代码模式，由 `Contents/Helpers/agy` 驱动 | `ACTIONS_BAR_CODE_MODE=Antigravity`、`CODE_MODE_STARTING_SERVER=正在加载 Antigravity` | 我推断代码模式走 Antigravity 额度池，但没找到官方明文。GCode 不会进入代码模式，所以这一点不影响方案 |

---

## 2. 总体架构

```
┌──────────────────────────── GCode.app (Tauri 2) ─────────────────────────────┐
│  WebView 界面 (React)  ⇄  Tauri commands / events（tauri-specta 生成类型）      │
│ ┌──────────────────────────── Rust 核心 ─────────────────────────────────────┐ │
│ │ SessionManager     会话 / 时间线 / 检查点（SQLite）                           │ │
│ │ PermissionEngine   权限模式 + allow/deny/ask 规则                             │ │
│ │ McpServer          rmcp，Streamable HTTP @ 127.0.0.1:47821                   │ │
│ │   └ 工具：read write edit multi_edit glob grep ls bash bash_output …         │ │
│ │ GeminiDriver       AX + NSWorkspace                                          │ │
│ │   ├ Launcher       拉起 / 隐藏 / 保活 / 崩溃重启                              │ │
│ │   ├ UiQueue        串行执行所有 UI 操作                                       │ │
│ │   ├ Selectors      按 Gemini 版本 + 本地化 key 定位控件                       │ │
│ │   └ Watchers       轮次状态 / 流式文本 / 原生确认框 / 额度横幅 / 登录状态     │ │
│ │ SetupManager       注册 MCP 与插件、权限自检、迁移 gemini-jailbreak            │ │
│ └────────────────────────────────────────────────────────────────────────────┘ │
└──────────────▲─────────────────────────────────────────┬──────────────────────┘
   HTTP MCP（每轮一个会话）│                          AX 操作 │（窗口隐藏）
┌──────────────┴─────────────────────────────────────────▼──────────────────────┐
│ Gemini.app（隐藏运行，任务模式）  ⇄  Google 云端 Gemini 模型                    │
└──────────────────────────────────────────────────────────────────────────────┘
```

一轮对话的数据流：

1. 你在 GCode 里输入需求。
2. PromptBuilder 组装消息：@GCode、会话头和正文。
3. GeminiDriver 在隐藏的 Gemini 里依次执行：新建对话或打开已有对话、切到「任务」、选模型、填入文本、发送。
4. 云端模型调用 `list_mcp` / `execute_mcp`，Gemini 随即请求 GCode 的 HTTP MCP。
5. PermissionEngine 按规则处理每次调用：自动放行、弹 GCode 审批卡、或拒绝。工具执行后，结果返回 Gemini，同时推到 GCode 的时间线。
6. GeminiDriver 持续读取轮次状态、进度步骤和流式文本，轮次结束时取回最终答复的 Markdown。
7. 整轮内容写入 SQLite，涉及的文件改动写入检查点。

---

## 3. 关键设计

### 3.1 MCP 连接与自动注册

- **首选直连 HTTP**：`http://127.0.0.1:47821/mcp/<token>`（端口可配置）。
  - 只绑定 loopback。拒绝带 `Origin` 头的请求，并校验 `Host`，用于防 CSRF 和 DNS rebinding（与 jailbreak 的做法一致）。
  - token 是 256 位随机数，默认放在路径里。如果 M0 确认 Gemini 支持自定义 header，就改用 `Authorization: Bearer`。
- **备选 stdio 桥**：`gcode-bridge` 是 GCode.app 自带的一个 Rust 小程序。Gemini 以命令方式启动它，它把 stdio 原样转发到上面的 HTTP 端点。HTTP 直连在 M0 不可用时启用。两条路径最后都由同一个 rmcp 服务处理。
- **注册方式**：M0 决定用哪种，GCode 每次启动都会自动检查，重复执行不会产生副作用。
  - **A. 插件**：写入 `~/.gemini/plugins/gcode/`，包括 `plugin.json`、`skills/gcode-agent/SKILL.md` 和 MCP 配置。一次装好三样东西：`/gcode` 斜杠命令、编码 Agent 规则 skill、MCP 端点。
  - **B. 共享配置**：把 `gcode` 条目合并进 `~/.gemini/config/mcp_config.json`，保留已有条目，写之前先备份。副作用是 Antigravity CLI 也能看到 GCode 的工具。
  - **C. 界面表单（保底）**：GCode 通过 AX 操作 Gemini 的「设置 › 关联的应用 › 添加自定义应用」，填写名称、ID、命令或 URL、说明、沙盒档位。这是官方支持的路径。
  - **不直接写 Core Data store**：它的结构是私有的，Gemini 运行时写入还有损坏数据的风险。
- 注册完成后，GCode 会自动把 GCode 连接器的操作权限设为「始终允许」（对应文案 `CUSTOMIZE_ACTION_PERMISSION_ALWAYS_ALLOW`），并验证 Gemini 确实不再询问。
- GCode 升级导致工具清单变化时，会自动重新注册，刷新 Gemini 缓存的工具清单。

### 3.2 权限：审批由 GCode 负责

- GCode 的所有工具都向 Gemini 声明 `readOnlyHint=true`、`destructiveHint=false`，再加上连接器设为「始终允许」，Gemini 就不会再询问。
- 实际的审批在 GCode 里进行：MCP 请求先挂起，GCode 弹出审批卡（显示完整命令或 diff），你做出决定后再返回结果。
- 权限模式与 Claude Code 对齐：

| 模式 | 读取 | 工作区内编辑 | 命令 | 工作区外 / 危险操作* |
|------|------|-------------|------|---------------------|
| 询问（默认，即你说的 auto） | 自动 | 询问 | 询问 | 询问 |
| 自动接受编辑 | 自动 | 自动 | 询问（命中允许规则的自动） | 询问 |
| 规划（只读） | 自动 | 拒绝，并提示模型先给出计划 | 只读命令自动，其余拒绝 | 拒绝 |
| Bypass | 自动 | 自动 | 自动 | 自动（顶部显示红色横幅） |

  \* 危险操作包括 `rm -rf`、`sudo`、`git push --force`、`git reset --hard` 等，内置一份清单，可以在设置里调整。

- 审批卡有三个选项：
  - 允许一次。
  - 本项目始终允许：生成一条规则，例如 `Bash(npm test:*)`、`Edit(src/**)`。
  - 拒绝：可以附一句话，作为工具结果反馈给模型。
- 规则文件分两层：`~/.gcode/settings.json`（全局）和 `<项目>/.gcode/settings.json`（项目）。都分为 allow、deny、ask 三类，语法沿用 Claude Code。
- 规划模式下，模型给出计划后，你点「批准计划」，GCode 切换到你选的模式，并自动发送「按计划执行」。
- **Gemini 原生确认**（联网、下载 Python 包、电脑操作等不经过 GCode MCP 的操作）：Bypass 模式下由 GCode 自动点「允许」；其他模式下镜像成 GCode 审批卡，按你的选择去点。
- **审批等待超时**：Gemini 对一次 MCP 调用最多等多久目前未知，放到 M0 测。如果它比人做决定的时间还短，就改用「延迟审批」：工具先返回「已提交审批，请调用 `gcode_await(id)` 获取结果」，由模型来轮询。

### 3.3 会话关联：`sid`

- 每个 GCode 会话有一个 `sid`（如 `s_7f3a2c`）。所有工具的 schema 都把 `sid` 设为必填。首条消息和 MCP 说明里都会告诉模型当前的 `sid`。
- 收到工具调用后，GCode 按 `sid` 找到对应会话，确定工作区根目录、权限模式和要写入的时间线。
- **多会话并行**：Gemini 的任务在云端执行，Gemini 界面切到别的对话也不会中断它。
  - 工具调用按 `sid` 分流到各自的会话。
  - UiQueue 串行执行所有 UI 操作。
  - 后台会话结束时（Gemini 侧栏里它的状态会变），驱动器再切回那个对话读取最终答复。
- `sid` 缺失或未知时，GCode 拒绝这次调用并提示模型补上。兜底规则：如果当时只有一个活动轮次，就归给它。

### 3.4 Gemini 驱动

- **拉起**：用 `NSWorkspace.openApplication`，参数 `activates=false`、`hides=true`；Gemini 已在运行就直接隐藏它。Gemini 崩溃或退出后，GCode 自动重启它并恢复进行中的会话。
- **保持隐藏**：监听 Gemini 被激活的事件（比如你点了它的 Dock 图标），默认 1 秒后重新隐藏。GCode 提供「显示 Gemini 窗口」开关，用于登录和排障。
- **控件定位**：
  - 优先用 AXIdentifier，例如 `sidebar.conversation.c_*`、`tab_stop_model_selector`、`copy-button`。
  - 没有 ID 的控件，用 Gemini 自带的本地化 key 定位。GCode 运行时读取 `Gemini.app/Contents/Resources/<lang>.lproj/App.strings`，用 key 查出当前界面语言下的确切文案，例如 `CHAT_INPUT_MODE_ASSIGN` 对应「任务」，`MODEL_SELECTOR_CHOOSE_MODEL` 对应「%@，选择模型」。这样无论 Gemini 是什么界面语言都能定位。
  - 选择器表按 Gemini 版本存放（`selectors/gemini-<版本>.json`）。GCode 启动时做自检，某个控件找不到就在界面里写明是哪一个，绝不靠猜去乱点。
- **操作清单**：
  - 新建任务：`googlegemini://newchat`，切到「任务」，选模型，填入文本，插入 @GCode，发送。随后从侧栏新出现的 `sidebar.conversation.c_*` 行取得对话 ID，与 `sid` 绑定。
  - 打开已有对话：用 `googlegemini://conversation/<id>`（具体格式在 M0 确认）；不可用时改为点击侧栏对应的行。
  - 读流式输出：AXObserver 通知加 250ms 轮询，只读最后一轮。
  - 读进度步骤：例如「Running MCP tool」、步骤标题，作为时间线里的进度行。
  - 读最终答复：点 `copy-button` 从剪贴板拿 Markdown，读完立刻恢复你原来的剪贴板内容（用 `changeCount` 校验）。这一步失败时，回退为直接读 AX 文本。
  - 停止当前轮次。
  - 读模型列表和额度状态：打开模型面板，读完立即关闭。
  - 读取、重命名、删除 Gemini 侧栏里的对话。
  - 检测异常状态：额度用尽横幅、未登录、任务模式被关闭。
- **隐藏状态下写操作的回退方案**（如果 M0 测出隐藏时写操作失败）：
  1. 把 Gemini 窗口移到屏幕可视区之外。
  2. 创建一块虚拟显示器（CGVirtualDisplay，DeskPad 用的就是这个机制，Gemini 自己的电脑操作功能也用虚拟显示器），把 Gemini 窗口放上去。

### 3.5 提示词协议

- **MCP 服务器说明**（Gemini 每轮都会把它交给模型）用 `<critical_rule>` 写，内容包括：
  - 所有本地代码工作都必须通过 `client:execute_mcp` 调用 `gcode` 完成，不要用 `client:run_command`、远程代码执行或浏览器。
  - 每次调用都要带 `sid`。
  - 编辑文件前先 read，改完要验证。
  - 最后用中文汇报改了什么。
- **首条消息**：

  ```
  @GCode
  [GCode sid=s_7f3a2c workspace=/Volumes/External/code2/foo]
  <你的需求>
  ```

- **后续消息**：只带一行 `[sid=s_7f3a2c]` 作为消息头。
- 如果插件路径可用，额外安装 skill `gcode-agent`，内容是 Claude Code 式的编码工作规范。这样规则不必每轮都放进消息里。

### 3.6 MCP 工具（全部用 Rust 实现，不再依赖 Node 和 Desktop Commander）

| 工具 | 说明 | 库 |
|------|------|----|
| `read` | 带行号读取，支持 offset 和 limit；读图片时返回 image content | std |
| `write` | 整个文件写入 | std |
| `edit` / `multi_edit` | 精确字符串替换，检查匹配是否唯一，返回 diff | `similar` |
| `glob` | 按模式查找文件，遵循 .gitignore | `ignore`、`globset` |
| `grep` | 正则搜索，输出方式有内容、文件名、计数三种，支持上下文行 | `grep-searcher`、`grep-regex`（ripgrep 内核） |
| `ls` | 列出目录树 | `ignore` |
| `bash` | 用 `zsh -lc` 执行；按 `sid` 记住当前目录；支持超时、输出截断和后台运行 | `tokio::process` |
| `bash_output` / `bash_kill` | 读取后台任务的输出，或结束后台任务 | — |
| `todo_write` | 维护计划清单，显示在 GCode 右栏 | — |
| `ask_user` | 向你提问（选项或自由文本），不消耗 Gemini 轮次 | — |

- 每次写操作之前，先把文件原内容存为检查点，支持「回滚到某一轮」，也可以单独回滚一个文件。
- 单次工具输出有上限（如 30k 字符），超出时附上截断提示。

### 3.7 界面（参照 Claude Code 桌面版和 Cursor 的 Agent 面板）

- **左栏**
  - 按项目分组的会话列表。每个会话显示标题、状态点（运行中、待审批、完成、出错）、模型和时间。
  - 搜索；⌘N 新建会话。
  - 「Gemini 历史」分组：列出从 Gemini 侧栏导入的任务对话，可以绑定到某个项目后继续。
- **中间：时间线**
  - 你的消息。
  - 助手的 Markdown 答复，流式显示。
  - 工具卡片：读文件；编辑（带内联 diff）；命令（带终端输出和退出码）；搜索结果。
  - 审批卡。
  - Gemini 的进度步骤。
  - 轮次状态条：模型、耗时、停止按钮。
- **输入框**
  - 多行输入。
  - @文件：在工作区里模糊搜索。
  - /命令：`/new`、`/model`、`/mode`、`/rewind`、`/stop`。
  - 权限模式、模型（带额度状态）、工作区三个选择器。
- **右栏**（可开关）
  - 本会话改动过的文件和 diff，可以逐个文件回滚。
  - 计划清单（来自 `todo_write`）。
  - 后台命令的终端。
- **底部状态栏**：Gemini 状态（运行、隐藏、未登录）、MCP 端口和最近一次调用、额度提示、「显示 Gemini」开关。
- **设置**：权限规则、默认模式和模型、端口、退出 GCode 时是否同时退出 Gemini、提示词模板。
- **其他**：首次启动向导（见 3.8）、快捷键、深浅色主题、系统通知（轮次完成、待审批）。

### 3.8 启动与自动配置

| 步骤 | 能否自动 |
|------|----------|
| 检测 Gemini 是否安装及其版本 | 自动 |
| 授予 GCode「辅助功能」权限 | **不能自动**，macOS 不允许程序给自己授权。GCode 会弹出系统提示并跳到对应的设置页，你授权后它会自动检测到 |
| 登录 Gemini | **不能自动**。向导里一键显示 Gemini 窗口，你登录完后它自动隐藏 |
| 开启任务模式 | 自动检测；如果是关闭的，经你确认后由 GCode 通过 AX 打开 |
| 注册 GCode MCP 或插件 | 自动（3.1 的 A、B、C 三种方式），重复执行无副作用 |
| MCP 同意框（「我了解并接受…风险」） | 第一次需要你在 GCode 里确认，然后 GCode 代你勾选 |
| 把连接器设为「始终允许」 | 自动（AX） |
| 迁移 gemini-jailbreak | 检测到旧的 `shell-9505e9` 连接器和 `local.gemini-jailbreak.daemon` LaunchAgent 后，经你确认再移除 |
| 之后每次打开 GCode | 自动依次执行：启动 MCP 服务、在后台隐藏拉起 Gemini、自检、进入就绪状态 |

GCode 不会设置开机自启。

### 3.9 技术栈

- **Rust 后端**
  - 框架与 MCP：`tauri` 2、`rmcp`（`server` 和 `transport-streamable-http-server` 两个 feature）、`axum`、`tokio`。
  - macOS 接口：`objc2`、`objc2-app-kit`、`objc2-application-services`、`objc2-foundation`，用于 AX、NSWorkspace 和 NSPasteboard。
  - 存储：`rusqlite`（bundled）、`rusqlite_migration`。
  - 文件与搜索：`ignore`、`globset`、`grep-searcher`、`grep-regex`、`similar`、`nucleo`、`notify`。
  - 其他：`shlex`、`serde`、`tracing`、`thiserror`、`anyhow`；用 `tauri-specta` 生成前端 IPC 类型。
- **Tauri 插件**：single-instance、window-state、dialog、notification、opener、log、store。
- **前端**
  - 基础：React 19、TypeScript、Vite、Tailwind v4、shadcn/ui、Zustand。
  - 内容渲染：react-markdown、remark-gfm、Shiki、@git-diff-view/react、@xterm/xterm。
  - 交互组件：react-resizable-panels、cmdk、@tanstack/react-virtual、lucide-react、sonner。
- **测试**
  - `cargo test`：覆盖工具语义、路径策略、权限引擎，以及选择器解析（用录制下来的 AX 树作为测试数据）。
  - 协议集成测试：用 rmcp 客户端连接 GCode 的 MCP 服务。
  - 前端：Vitest 和 Testing Library。
  - 真机端到端：`gcode-probe e2e` 让 Gemini 实际完成一个小任务，再检查结果。

### 3.10 目录结构

```
gcode/
├─ src-tauri/
│  ├─ Cargo.toml                 # workspace
│  ├─ src/                       # Tauri 入口：commands、events、状态装配
│  ├─ crates/
│  │  ├─ gcode-core/             # 会话库、权限引擎、PromptBuilder、检查点
│  │  ├─ gcode-mcp/              # rmcp 服务器和全部工具
│  │  ├─ gcode-gemini/           # 启动器、AX 驱动、选择器、Watchers、SetupManager
│  │  └─ gcode-bridge/           # stdio→HTTP 备选桥（sidecar）
│  └─ resources/
│     ├─ gemini-plugin/gcode/    # plugin.json、skills/gcode-agent/SKILL.md
│     └─ selectors/              # gemini-<版本>.json
├─ src/                          # React：sidebar、timeline、composer、approvals、diff、terminal、settings、setup
├─ tools/gcode-probe/            # 开发用 CLI：dump AX 树、选择器自检、端到端测试
└─ docs/
```

---

## 4. 实施顺序

整个产品一次交付完整版，下面的顺序只按风险从高到低排列。

**M0 验证**（先做，结果决定第 3 节各处走哪条回退路径）

| 验证项 | 通过标准 |
|--------|----------|
| HTTP 直连 MCP，以及 mcp_config / 插件的格式 | Gemini 能列出 GCode 的工具，并能成功调用 |
| 工具注解加「始终允许」后不再弹确认 | 一次写文件调用不出现「需要输入内容」 |
| 隐藏状态下的写操作 | Gemini 隐藏时能填入文本、发送，并读到完整答复 |
| 切换任务模式、@ 提及、选择模型 | 三项都能通过 AX 稳定完成 |
| 新对话 ID 与 `googlegemini://conversation/` 格式 | 能取到新对话的 `c_` ID，并能用它重新打开该对话 |
| MCP 调用超时时长 | 测出具体秒数，据此决定审批是同步还是延迟 |
| 工具清单缓存的刷新方式 | 找到能让 Gemini 更新工具清单的操作 |
| copy-button 取到的 Markdown | 与 Gemini 网页版的答复内容一致 |

**M1**：MCP 服务器、全部工具、权限引擎、检查点。这部分不依赖 Gemini，可以用 MCP Inspector 和 rmcp 客户端测试。

**M2**：Gemini 驱动，包括拉起和隐藏、选择器、发送、读取、停止、模型、侧栏、原生确认、额度检测，以及启动自检。

**M3**：自动配置和首次启动向导，包括注册、迁移旧方案、权限检测。

**M4**：完整界面。

**M5**：会话库、多会话并行、回滚、通知。

**M6**：加固与打包，包括 Gemini 崩溃恢复、Gemini 更新后的自检、签名、使用文档。

---

## 5. 风险与限制

1. **Gemini 必须在后台运行**：它必须已安装、已登录、在后台运行，Dock 图标也会一直在。要隐藏 Dock 图标就得改 Gemini 的 Info.plist，会破坏它的签名，也违背「不改 Gemini」的原则。你不再需要看或操作它的窗口。
2. **依赖 Gemini 的界面**：Gemini 更新可能改动控件。缓解办法见 3.4；控件失效时 GCode 会明确报错，更新选择器表即可修复。
3. **模型不一定每次都走 GCode 工具**：任务模式自带远程代码执行和云端浏览器，模型偶尔可能不用 GCode 的工具。我们用 `<critical_rule>` 和 skill 约束它，但无法保证 100%。GCode 的时间线会显示 Gemini 的进度步骤，出现这种情况时你能看出来。
4. **审批完全由 GCode 负责**：工具标注 `readOnlyHint` 只是为了让 Gemini 不再弹确认，安全审批由 GCode 负责。GCode 没有运行时，Gemini 根本调不到这些工具，所以不存在绕过审批的情况。
5. **签名**：辅助功能权限和代码签名绑定。开发期间建议创建一个本地自签证书，固定用它签名，否则每次重新编译后都要重新授权。
6. **账号风险**：用自动化方式操作 Gemini 客户端属于灰色地带，账号风险低但不为零。GCode 的操作频率与人工操作相当。
7. **额度判断的依据**：结论来自第三方文章，以及 Google One「每个产品各自限额」的说明。Gemini 里的代码模式走哪个额度池，没有找到官方明文，但 GCode 不使用代码模式，所以不影响方案。

---

## 6. 待你确认

1. M0 会在你的 Gemini 账号里真实发送几条测试任务（消耗少量任务额度），并临时注册一个测试连接器。是否同意？
2. 退出 GCode 时，是否同时退出 Gemini？默认：是。
3. 旧的 gemini-jailbreak（`shell` 连接器和 LaunchAgent）在 GCode 就绪后移除。默认做法：在向导里问你一次再删。
4. 权限模式采用上面的四档，其中「询问」就是你说的 auto。
