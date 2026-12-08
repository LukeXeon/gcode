//! Interface between the MCP tool layer and the rest of the app.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::core::types::{JobInfo, PermissionMode, TodoItem, ToolCallView};

#[derive(Clone, Debug)]
pub struct SessionCtx {
    pub sid: String,
    pub workspace: PathBuf,
    pub cwd: PathBuf,
    pub mode: PermissionMode,
    /// The GCode turn currently running for this session, if any.
    pub turn_id: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Authz {
    Allow,
    Deny(String),
    /// The call needs user approval but did not come through a Gemini confirmation card
    /// (the model sent destructiveHint=false). The text tells the model how to retry.
    NeedConfirmation(String),
}

pub trait ToolHost: Send + Sync + 'static {
    fn session(&self, sid: &str) -> Option<SessionCtx>;
    fn set_cwd(&self, sid: &str, cwd: &Path);
    fn authorize(&self, ctx: &SessionCtx, tool: &str, args: &Value) -> Authz;
    /// A tool call started; returns the timeline item id used for later updates.
    fn tool_started(&self, ctx: &SessionCtx, view: &ToolCallView) -> Option<i64>;
    fn tool_updated(&self, ctx: &SessionCtx, item_id: Option<i64>, view: &ToolCallView);
    /// Called before a file is modified, so the pre-image can be saved for rewind.
    fn checkpoint(&self, ctx: &SessionCtx, path: &Path);
    fn file_changed(&self, ctx: &SessionCtx, path: &Path);
    fn set_todos(&self, ctx: &SessionCtx, todos: Vec<TodoItem>);
    fn jobs_changed(&self, sid: &str, jobs: Vec<JobInfo>);
    fn job_output(&self, sid: &str, job_id: &str, chunk: &str);
    fn mcp_activity(&self);
}
