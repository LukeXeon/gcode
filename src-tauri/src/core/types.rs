//! Types shared between the Rust core and the React UI.
//!
//! Everything here derives `TS` so `cargo test export_bindings` regenerates
//! `src/bindings/*.ts`. Field names are camelCase on the wire.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Hash, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum PermissionMode {
    /// Reads are automatic; edits and commands ask.
    Ask,
    /// Edits inside the workspace are automatic; commands ask unless allowed by a rule.
    AcceptEdits,
    /// Read-only: edits are refused and the model is asked to produce a plan.
    Plan,
    /// Everything is allowed automatically.
    Bypass,
}

impl PermissionMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            PermissionMode::Ask => "ask",
            PermissionMode::AcceptEdits => "acceptEdits",
            PermissionMode::Plan => "plan",
            PermissionMode::Bypass => "bypass",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s {
            "acceptEdits" => PermissionMode::AcceptEdits,
            "plan" => PermissionMode::Plan,
            "bypass" => PermissionMode::Bypass,
            _ => PermissionMode::Ask,
        }
    }
    pub fn label_zh(&self) -> &'static str {
        match self {
            PermissionMode::Ask => "询问",
            PermissionMode::AcceptEdits => "自动接受编辑",
            PermissionMode::Plan => "规划（只读）",
            PermissionMode::Bypass => "Bypass",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum SessionStatus {
    Idle,
    Running,
    AwaitingApproval,
    Error,
}

#[derive(Serialize, Deserialize, Clone, Debug, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SessionInfo {
    pub id: String,
    pub title: String,
    pub workspace: String,
    pub gemini_chat_id: Option<String>,
    pub model: Option<String>,
    pub mode: PermissionMode,
    pub status: SessionStatus,
    #[ts(type = "number")]
    pub created_at: i64,
    #[ts(type = "number")]
    pub updated_at: i64,
    pub archived: bool,
    pub pending_approvals: u32,
    pub turn_count: u32,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum TurnStatus {
    Queued,
    Sending,
    Running,
    AwaitingApproval,
    Done,
    Stopped,
    Error,
    Interrupted,
}

impl TurnStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            TurnStatus::Queued => "queued",
            TurnStatus::Sending => "sending",
            TurnStatus::Running => "running",
            TurnStatus::AwaitingApproval => "awaitingApproval",
            TurnStatus::Done => "done",
            TurnStatus::Stopped => "stopped",
            TurnStatus::Error => "error",
            TurnStatus::Interrupted => "interrupted",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s {
            "queued" => TurnStatus::Queued,
            "sending" => TurnStatus::Sending,
            "running" => TurnStatus::Running,
            "awaitingApproval" => TurnStatus::AwaitingApproval,
            "done" => TurnStatus::Done,
            "stopped" => TurnStatus::Stopped,
            "interrupted" => TurnStatus::Interrupted,
            _ => TurnStatus::Error,
        }
    }
    pub fn is_active(&self) -> bool {
        matches!(
            self,
            TurnStatus::Queued | TurnStatus::Sending | TurnStatus::Running | TurnStatus::AwaitingApproval
        )
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TurnInfo {
    #[ts(type = "number")]
    pub id: i64,
    pub session_id: String,
    pub index: u32,
    pub user_text: String,
    pub status: TurnStatus,
    pub model: Option<String>,
    #[ts(type = "number")]
    pub started_at: i64,
    #[ts(type = "number | null")]
    pub ended_at: Option<i64>,
    pub final_markdown: Option<String>,
    pub gemini_title: Option<String>,
    pub error: Option<String>,
    pub rewound: bool,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ToolStatus {
    Running,
    Background,
    Done,
    Error,
    Denied,
}

#[derive(Serialize, Deserialize, Clone, Debug, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ToolCallView {
    pub call_id: String,
    pub tool: String,
    #[ts(type = "Record<string, unknown>")]
    pub args: serde_json::Value,
    pub status: ToolStatus,
    /// One-line human summary, e.g. "读取 src/main.rs（120 行）".
    pub summary: String,
    pub output: Option<String>,
    /// Unified diff for write/edit tools.
    pub diff: Option<String>,
    pub exit_code: Option<i32>,
    pub job_id: Option<String>,
    pub file_path: Option<String>,
    #[ts(type = "number | null")]
    pub duration_ms: Option<u64>,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ApprovalState {
    Pending,
    Allowed,
    Denied,
    Expired,
}

#[derive(Serialize, Deserialize, Clone, Debug, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ApprovalView {
    pub approval_id: String,
    /// GCode tool name (`edit`, `bash`…) or `external` for Gemini-native confirmations.
    pub tool: String,
    pub title: String,
    /// Raw text Gemini shows in the confirmation card.
    pub details: String,
    #[ts(type = "Record<string, unknown>")]
    pub args: serde_json::Value,
    pub command: Option<String>,
    pub file_path: Option<String>,
    pub preview_diff: Option<String>,
    pub outside_workspace: bool,
    pub dangerous: bool,
    /// Button labels of an external card, in display order.
    pub buttons: Vec<String>,
    pub state: ApprovalState,
    /// `user`, `rule`, `mode` or `timeout`.
    pub decided_by: Option<String>,
    pub suggested_rule: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum NoticeLevel {
    Info,
    Warning,
    Error,
}

#[derive(Serialize, Deserialize, Clone, Debug, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ImageInput {
    /// Base64-encoded image bytes (without `data:...;base64,` prefix).
    pub data_base64: String,
    /// MIME type, e.g. `image/png`, `image/jpeg`, `image/gif`, `image/webp`.
    pub mime_type: String,
    /// Original filename if known.
    pub name: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ImageAttachment {
    /// Absolute path on disk under `~/.gcode/attachments/<sid>/...`.
    pub path: String,
    pub mime_type: String,
    pub name: String,
    #[ts(type = "number")]
    pub size_bytes: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, TS)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
#[ts(export)]
pub enum ItemData {
    UserMessage {
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        images: Vec<ImageAttachment>,
    },
    AssistantMessage { markdown: String, partial: bool },
    Progress { title: Option<String>, steps: Vec<String> },
    ToolCall(ToolCallView),
    Approval(ApprovalView),
    Notice { level: NoticeLevel, text: String },
}

impl ItemData {
    pub fn kind(&self) -> &'static str {
        match self {
            ItemData::UserMessage { .. } => "userMessage",
            ItemData::AssistantMessage { .. } => "assistantMessage",
            ItemData::Progress { .. } => "progress",
            ItemData::ToolCall(_) => "toolCall",
            ItemData::Approval(_) => "approval",
            ItemData::Notice { .. } => "notice",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TimelineItem {
    #[ts(type = "number")]
    pub id: i64,
    pub session_id: String,
    #[ts(type = "number | null")]
    pub turn_id: Option<i64>,
    #[ts(type = "number")]
    pub created_at: i64,
    pub data: ItemData,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum TodoStatus {
    Pending,
    InProgress,
    Completed,
}

#[derive(Serialize, Deserialize, Clone, Debug, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TodoItem {
    pub content: String,
    pub status: TodoStatus,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum JobStatus {
    Running,
    Exited,
    Killed,
    TimedOut,
}

#[derive(Serialize, Deserialize, Clone, Debug, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct JobInfo {
    pub job_id: String,
    pub session_id: String,
    pub command: String,
    pub cwd: String,
    pub status: JobStatus,
    pub exit_code: Option<i32>,
    #[ts(type = "number")]
    pub started_at: i64,
    #[ts(type = "number | null")]
    pub ended_at: Option<i64>,
    #[ts(type = "number")]
    pub output_bytes: u64,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
}

#[derive(Serialize, Deserialize, Clone, Debug, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ChangedFile {
    pub path: String,
    pub kind: ChangeKind,
    pub additions: u32,
    pub deletions: u32,
    #[ts(type = "number")]
    pub last_turn_id: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SessionTimeline {
    pub session: SessionInfo,
    pub turns: Vec<TurnInfo>,
    pub items: Vec<TimelineItem>,
    pub todos: Vec<TodoItem>,
    pub jobs: Vec<JobInfo>,
    pub changed_files: Vec<ChangedFile>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct PermissionRules {
    pub allow: Vec<String>,
    pub deny: Vec<String>,
    pub ask: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ThemePref {
    System,
    Light,
    Dark,
}

#[derive(Serialize, Deserialize, Clone, Debug, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct Settings {
    pub default_mode: PermissionMode,
    pub default_model: Option<String>,
    pub mcp_port: u16,
    pub quit_gemini_on_exit: bool,
    pub keep_gemini_hidden: bool,
    pub theme: ThemePref,
    pub notify_on_done: bool,
    pub notify_on_approval: bool,
    pub recent_workspaces: Vec<String>,
    pub permissions: PermissionRules,
    /// Default overall timeout for `bash`, in seconds.
    pub bash_timeout_secs: u32,
    /// Extra text appended to the first message of every session.
    pub custom_instructions: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            default_mode: PermissionMode::Ask,
            default_model: None,
            mcp_port: 47821,
            quit_gemini_on_exit: true,
            keep_gemini_hidden: true,
            theme: ThemePref::System,
            notify_on_done: true,
            notify_on_approval: true,
            recent_workspaces: vec![],
            permissions: PermissionRules::default(),
            bash_timeout_secs: 600,
            custom_instructions: String::new(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum QuotaState {
    Unknown,
    Ok,
    Low,
    Exhausted,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum DriverPhase {
    Starting,
    NeedsAccessibility,
    GeminiMissing,
    Launching,
    NeedsLogin,
    Ready,
    Busy,
    Error,
}

#[derive(Serialize, Deserialize, Clone, Debug, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SelfTestItem {
    pub name: String,
    pub ok: bool,
    pub detail: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct GeminiStatus {
    pub phase: DriverPhase,
    pub message: Option<String>,
    pub installed: bool,
    pub version: Option<String>,
    pub running: bool,
    pub hidden: bool,
    pub ax_trusted: bool,
    pub task_mode_available: Option<bool>,
    pub quota: QuotaState,
    pub models: Vec<String>,
    pub current_model: Option<String>,
    pub show_window: bool,
    pub mcp_port: u16,
    #[ts(type = "number")]
    pub mcp_calls: u64,
    #[ts(type = "number | null")]
    pub last_mcp_call_at: Option<i64>,
    pub ui_language: Option<String>,
    pub selftest: Vec<SelfTestItem>,
}

impl Default for GeminiStatus {
    fn default() -> Self {
        GeminiStatus {
            phase: DriverPhase::Starting,
            message: None,
            installed: false,
            version: None,
            running: false,
            hidden: false,
            ax_trusted: false,
            task_mode_available: None,
            quota: QuotaState::Unknown,
            models: vec![],
            current_model: None,
            show_window: false,
            mcp_port: 0,
            mcp_calls: 0,
            last_mcp_call_at: None,
            ui_language: None,
            selftest: vec![],
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct GeminiChatEntry {
    pub chat_id: String,
    pub title: String,
    /// Localized badge text as shown by Gemini, if any.
    pub badge: Option<String>,
    pub bound_session_id: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Bootstrap {
    pub version: String,
    pub settings: Settings,
    pub sessions: Vec<SessionInfo>,
    pub gemini: GeminiStatus,
    pub home_dir: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ApprovalDecision {
    Allow,
    AllowAlways,
    Deny,
}

/// Payload for the `gcode://todos` event.
#[derive(Serialize, Deserialize, Clone, Debug, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TodosEvent {
    pub session_id: String,
    pub todos: Vec<TodoItem>,
}

/// Payload for the `gcode://jobs` event.
#[derive(Serialize, Deserialize, Clone, Debug, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct JobsEvent {
    pub session_id: String,
    pub jobs: Vec<JobInfo>,
}

/// Payload for the `gcode://changed-files` event.
#[derive(Serialize, Deserialize, Clone, Debug, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ChangedFilesEvent {
    pub session_id: String,
    pub files: Vec<ChangedFile>,
}

/// Payload for the `gcode://job-output` event (incremental terminal output).
#[derive(Serialize, Deserialize, Clone, Debug, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct JobOutputEvent {
    pub session_id: String,
    pub job_id: String,
    pub chunk: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct GitFileStatus {
    pub path: String,
    /// Two-letter porcelain v1 status, e.g. `" M"`, `"M "`, `"??"`, `"A "`, `" D"`.
    pub status: String,
    pub staged: bool,
    pub untracked: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct GitWorktree {
    pub path: String,
    pub branch: Option<String>,
    pub head: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct GitStatusInfo {
    pub is_repo: bool,
    pub branch: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub files: Vec<GitFileStatus>,
    #[serde(default)]
    pub worktrees: Vec<GitWorktree>,
}
