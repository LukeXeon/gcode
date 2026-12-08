# GCode

GCode 是一个 macOS 上的编码 Agent IDE（Tauri 2 + React）。它在后台驱动 **Gemini 桌面版的任务模式**，并通过本地 MCP 为 Gemini 提供文件读写、搜索和命令执行能力。你只需要使用 GCode 的界面，不用再打开 Gemini 窗口。

- **额度**：使用 Gemini App 的任务模式额度（与对话共用 Gemini App 额度池），不进入 Gemini 里的 Antigravity / 代码模式。
- **不修改 Gemini**：只通过 `~/.gemini/config/mcp_config.json` 注册本地 MCP 端点，再用 macOS 辅助功能（Accessibility）操作被隐藏的 Gemini 窗口。

## 工作原理

```
GCode.app ──(AX: 新建任务 / 选模型 / 发送 / 读进度 / 点确认卡)──▶ Gemini.app（隐藏，任务模式）
    ▲                                                                   │
    └──────────── HTTP MCP @127.0.0.1:47821/mcp（Bearer 令牌）◀──────────┘
                   read · write · edit · multi_edit · glob · grep · ls
                   bash · bash_output · bash_kill · todo_write · context
```

1. 启动时 GCode 在 `127.0.0.1` 上开一个 MCP 服务（rmcp，Streamable HTTP），把 `gcode` 条目写入 `~/.gemini/config/mcp_config.json`（只改这一个条目，首次修改前备份到 `~/.gcode/backups/`），然后在后台隐藏启动 Gemini。
2. 你在 GCode 里发消息：GCode 在 Gemini 里新建对话 → 切到「任务」→ 选模型 → 填入带 `[GCode sid=…]` 头的消息 → 发送。
3. Gemini 的模型通过 `client:execute_mcp` 调用 GCode 的工具；每次调用都带 `sid`，GCode 据此把调用归到对应会话，支持多个会话并行。
4. GCode 持续读取 Gemini 的界面：进度步骤、流式答复（答复元素的 AXDescription 就是 Markdown 原文）、确认卡。
5. 修改类工具（write / edit / multi_edit / bash）标注为 `destructiveHint=true`，Gemini 会在同一轮里弹出确认卡并等待（不消耗额外轮次，也不受单次调用约 20 秒的时限影响）。GCode 读出卡片里的参数，按你的权限模式和规则决定：自动点「允许」、自动点「取消」，或在 GCode 里弹出审批卡让你决定。

## 权限模式

| 模式 | 读取 | 工作区内修改 | 命令 | 工作区外 / 高风险 |
|------|------|-------------|------|------------------|
| 询问（默认） | 自动 | 询问 | 只读命令自动，其余询问 | 询问 |
| 自动接受编辑 | 自动 | 自动 | 询问 | 询问 |
| 规划（只读） | 自动 | 拒绝 | 只读命令自动，其余拒绝 | 拒绝 |
| Bypass | 自动 | 自动 | 自动 | 自动 |

规则语法与 Claude Code 相同：`Bash(npm test:*)`、`Edit(src/**)`、`Read(~/notes/**)`。全局规则在设置里，项目规则在 `<工作区>/.gcode/settings.json`（审批卡上的「本项目始终允许」会写入这里）。优先级：拒绝 > 询问 > 允许 > 模式默认；`rm -rf`、`sudo`、`git push --force` 等高风险命令即使命中允许规则也会询问（Bypass 除外）。

## 功能

- 会话按工作区分组，状态实时显示；多会话并行；消息排队。
- 时间线：用户消息、流式 Markdown 答复（代码高亮）、工具卡片（diff、命令输出、退出码）、审批卡、Gemini 进度步骤。
- 右栏：本会话改动的文件和 diff（可逐个撤销）、计划清单（`todo_write`）、后台命令终端（实时输出、可结束）。
- 检查点：每次修改前保存原文件，可「回滚到某一轮之前」，回滚后下一条消息会告诉 Gemini。
- `@` 引用文件（模糊搜索）、`/` 命令（/new、/stop、/rewind、/mode、/model、/settings）、⌘K 命令面板、⌘1–9 切换会话。
- Gemini 历史：列出 Gemini 侧栏的对话，可导入为 GCode 会话继续。
- 额度、登录、任务模式可用性检测；Gemini 崩溃或退出后自动重启并继续跟踪进行中的轮次。

## 安装与运行

要求：macOS 14+、已安装并登录的 Gemini 桌面版（账号需能使用任务模式）、Rust 1.85+、Node 22、pnpm。

```bash
pnpm install
pnpm tauri build            # 产物：src-tauri/target/release/bundle/macos/GCode.app
cp -R src-tauri/target/release/bundle/macos/GCode.app /Applications/
open /Applications/GCode.app
```

首次运行需要在 **系统设置 › 隐私与安全性 › 辅助功能** 中打开 GCode 的开关（macOS 不允许程序自己授权）。授权后 GCode 会自动继续。

开发：

```bash
pnpm tauri dev              # 前端热更新 + Rust 调试构建
pnpm test                   # 前端单元测试
cd src-tauri && cargo test  # Rust 单元测试 + MCP HTTP 端到端测试
pnpm bindings               # 重新生成 src/bindings/*.ts
./scripts/restart-app.sh    # 打包签名版并无缝替换重启 /Applications/GCode.app
```

使用 GCode 自身进行自举开发与无缝重启的标准流程见 [AGENTS.md](AGENTS.md)。

`gcode-probe`（`src-tauri/src/bin/gcode-probe.rs`）是驱动层的调试工具，直接对正在运行的 Gemini 操作：`pane`、`sidebar`、`transcript`、`models`、`send "<text>"`、`selftest`，以及完整后端的端到端测试 `e2e <ask|accept|plan|bypass> "<prompt>"`（在临时工作区里真实走一遍 Gemini 任务模式）。从终端运行时它继承终端的辅助功能权限：

```bash
cd src-tauri && cargo run --features probe --bin gcode-probe -- e2e ask
```

## 数据位置

| 路径 | 内容 |
|------|------|
| `~/.gcode/settings.json` | 设置与全局权限规则 |
| `~/.gcode/gcode.db` | 会话、轮次、时间线、文件检查点（SQLite） |
| `~/.gcode/mcp-token` | MCP Bearer 令牌（0600） |
| `~/.gcode/logs/` | 日志 |
| `~/.gemini/config/mcp_config.json` | Gemini 的 MCP 配置（GCode 只维护 `gcode` 条目） |

## 已知限制

- Gemini 必须在后台运行，Dock 图标会一直存在（去掉它需要修改 Gemini，GCode 不这么做）。
- 依赖 Gemini 的界面结构。GCode 用稳定的 AX 标识和 Gemini 自带的本地化字符串定位控件，Gemini 大版本更新后如果自检失败，需要更新 `src-tauri/src/gemini/ui.rs`。
- 单次 MCP 调用约 20 秒的时限由 Gemini 云端决定；长命令会转入后台并通过 `bash_output` 续读。
- 通过 `bash` 产生的文件改动不在检查点里，回滚只恢复 write / edit / multi_edit 改过的文件。
- 模型偶尔可能不使用 GCode 的工具；服务器说明里用 `<critical_rule>` 约束了这一点，时间线里的 Gemini 进度步骤能看出它做了什么。

详细的调研和实测结论见 [docs/PLAN.md](docs/PLAN.md)，前后端接口见 [docs/IPC.md](docs/IPC.md)。
