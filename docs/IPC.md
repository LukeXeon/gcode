# GCode IPC 契约

前端通过 `@tauri-apps/api/core` 的 `invoke` 调用命令，通过 `@tauri-apps/api/event` 的 `listen` 订阅事件。
所有类型定义在 `src-tauri/src/core/types.rs`，由 ts-rs 生成到 `src/bindings/*.ts`（运行 `cd src-tauri && cargo test export_bindings`）。
字段在传输中一律是 camelCase。命令参数也是 camelCase（Tauri 默认会把 Rust 的 snake_case 参数名转换过来）。

## 命令

| 命令 | 参数 | 返回 | 说明 |
|------|------|------|------|
| `get_bootstrap` | — | `Bootstrap` | 启动时调用一次 |
| `list_sessions` | — | `SessionInfo[]` | 按 `updatedAt` 倒序 |
| `create_session` | `{ workspace: string, title?: string, mode?: PermissionMode, model?: string }` | `SessionInfo` | |
| `update_session` | `{ id: string, title?: string, mode?: PermissionMode, model?: string, clearModel?: boolean, archived?: boolean }` | `SessionInfo` | 修改权限模式立即生效；`clearModel=true` 恢复为默认模型 |
| `delete_session` | `{ id: string, deleteGeminiChat: boolean }` | `null` | |
| `get_timeline` | `{ sessionId: string }` | `SessionTimeline` | |
| `send_message` | `{ sessionId: string, text: string }` | `TurnInfo` | 如果已有轮次在运行，会排队 |
| `stop_turn` | `{ sessionId: string }` | `null` | |
| `respond_approval` | `{ approvalId: string, decision: ApprovalDecision, feedback?: string, buttonIndex?: number }` | `null` | `buttonIndex` 只用于外部确认卡（`tool === "external"`） |
| `rewind` | `{ sessionId: string, turnId: number }` | `string[]` | 把文件恢复到该轮开始之前的状态，返回被恢复的路径 |
| `revert_file` | `{ sessionId: string, path: string }` | `null` | 恢复到本会话首次修改该文件之前的状态 |
| `get_file_diff` | `{ sessionId: string, path: string }` | `string` | 统一 diff 格式：本会话首次修改前 → 当前内容 |
| `search_files` | `{ workspace: string, query: string, limit?: number }` | `string[]` | 用于 @ 文件补全，返回相对路径 |
| `get_settings` | — | `Settings` | |
| `update_settings` | `{ settings: Settings }` | `Settings` | |
| `gemini_show_window` | `{ show: boolean }` | `null` | 显示或重新隐藏 Gemini 窗口（用于登录和排障） |
| `gemini_restart` | — | `null` | |
| `gemini_refresh_models` | — | `string[]` | |
| `list_gemini_chats` | — | `GeminiChatEntry[]` | Gemini 侧栏里的对话 |
| `import_gemini_chat` | `{ chatId: string, workspace: string }` | `SessionInfo` | 把 Gemini 里已有的对话绑定成 GCode 会话 |
| `run_selftest` | — | `SelfTestItem[]` | |
| `open_accessibility_settings` | — | `null` | |
| `kill_job` | `{ sessionId: string, jobId: string }` | `null` | |
| `get_job_output` | `{ sessionId: string, jobId: string }` | `string` | 后台命令的完整输出（保留首尾） |

错误统一以字符串形式抛出（`invoke` 会 reject）。

## 事件

| 事件 | 载荷 | 说明 |
|------|------|------|
| `gcode://session-updated` | `SessionInfo` | 新建、状态变化、改名等 |
| `gcode://session-removed` | `{ id: string }` | |
| `gcode://turn-updated` | `TurnInfo` | |
| `gcode://item-upserted` | `TimelineItem` | 按 `id` 插入或更新；`assistantMessage` 的 `partial=true` 表示还在流式输出 |
| `gcode://todos` | `TodosEvent` | |
| `gcode://jobs` | `JobsEvent` | |
| `gcode://job-output` | `JobOutputEvent` | 后台命令的增量输出 |
| `gcode://changed-files` | `ChangedFilesEvent` | |
| `gcode://gemini-status` | `GeminiStatus` | |

## 时间线渲染约定

- 一个会话的时间线由 `items` 按 `id` 升序组成；`turnId` 把条目归到某一轮。
- `toolCall` 条目会先以 `status=running` 出现，完成后用同一个 `id` 更新。
- `approval` 条目在 `state=pending` 时要渲染成可操作的审批卡：允许一次 / 本项目始终允许（显示 `suggestedRule`）/ 拒绝（可填反馈）。外部确认卡（`tool === "external"`）显示 `buttons`，点击时传 `buttonIndex`。
- `progress` 条目是 Gemini 自己的进度步骤，渲染成一行灰色小字，可以展开。
- `turn.rewound=true` 的轮次整体置灰。
