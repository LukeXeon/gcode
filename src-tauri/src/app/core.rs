//! AppCore: the orchestrator. Owns persistence and runtime state, implements the MCP tool
//! host, turns driver observations into timeline updates and runs the approval flow.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicU16, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use base64::Engine as _;
use parking_lot::{Mutex, RwLock};
use serde_json::{json, Value};

use super::files::{self, FileIndex};
use crate::core::db::{Db, SessionRow};
use crate::core::paths;
use crate::core::permissions::{Decision, Engine, Request};
use crate::core::prompt::{self, MessageContext};
use crate::core::settings::{self, load_project_settings};
use crate::core::types::*;
use crate::gemini::ui::{AssistantRow, Card, Row};
use crate::gemini::worker::{Event as DriverEvent, GeminiHandle};
use crate::mcp::host::{Authz, SessionCtx, ToolHost};
use crate::mcp::tools::{self, fs::ReadTracker, shell::JobManager};

pub const DEFAULT_TITLE: &str = "新会话";
const MAX_IMAGES_PER_MESSAGE: usize = 8;
const MAX_IMAGE_BYTES: usize = 8 * 1024 * 1024;

fn save_attachments(sid: &str, images: &[ImageInput]) -> Result<Vec<ImageAttachment>> {
    if images.is_empty() {
        return Ok(vec![]);
    }
    if images.len() > MAX_IMAGES_PER_MESSAGE {
        return Err(anyhow!("单条消息最多附带 {MAX_IMAGES_PER_MESSAGE} 张图片"));
    }
    let dir = settings::attachments_dir().join(sid);
    std::fs::create_dir_all(&dir)?;
    let mut out = Vec::with_capacity(images.len());
    for (idx, img) in images.iter().enumerate() {
        let (mime, ext) = match img.mime_type.trim().to_lowercase().as_str() {
            "image/png" => ("image/png", "png"),
            "image/jpeg" | "image/jpg" => ("image/jpeg", "jpg"),
            "image/gif" => ("image/gif", "gif"),
            "image/webp" => ("image/webp", "webp"),
            other => return Err(anyhow!("不支持的图片格式：{other}（支持 PNG/JPG/GIF/WebP）")),
        };
        let b64 = img.data_base64.trim();
        let raw = base64::engine::general_purpose::STANDARD
            .decode(b64)
            .map_err(|_| anyhow!("图片数据解码失败"))?;
        if raw.is_empty() {
            return Err(anyhow!("图片内容为空"));
        }
        if raw.len() > MAX_IMAGE_BYTES {
            return Err(anyhow!("单张图片不能超过 8 MB"));
        }
        let short = &uuid::Uuid::new_v4().to_string()[..8];
        let file_name = format!("{}-{short}.{ext}", now_ms());
        let path = dir.join(&file_name);
        std::fs::write(&path, &raw)?;
        let display_name = img
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("image-{}.{ext}", idx + 1));
        out.push(ImageAttachment {
            path: path.to_string_lossy().into_owned(),
            mime_type: mime.to_string(),
            name: display_name,
            size_bytes: raw.len() as u64,
        });
    }
    Ok(out)
}

/// Abstraction over the Tauri app handle so the core can be tested without a window.
pub trait Emitter: Send + Sync + 'static {
    fn emit(&self, event: &str, payload: Value);
    fn notify(&self, title: &str, body: &str);
    fn window_focused(&self) -> bool;
}

struct PendingApproval {
    sid: String,
    chat_id: String,
    card_key: String,
    allow_button: String,
    deny_button: String,
    buttons: Vec<crate::gemini::ui::CardButton>,
    item_id: i64,
    suggested_rule: Option<String>,
    workspace: PathBuf,
    tool: String,
    key: Option<String>,
}

struct PreApproval {
    sid: String,
    tool: String,
    key: Option<String>,
    at: Instant,
}

#[derive(Default)]
struct SessRt {
    active_turn: Option<i64>,
    active_status: Option<TurnStatus>,
    queue: VecDeque<i64>,
    cwd: Option<PathBuf>,
    progress_item: Option<i64>,
    assistant_item: Option<i64>,
    last_md: Option<String>,
    last_steps: Vec<String>,
    last_title: Option<String>,
    handled_cards: HashSet<String>,
    pending_notes: Vec<String>,
    idle_since: Option<Instant>,
    gemini_title: Option<String>,
}

#[derive(Default)]
struct Runtime {
    sessions: HashMap<String, SessRt>,
    approvals: HashMap<String, PendingApproval>,
    preapprovals: Vec<PreApproval>,
}

pub struct AppCore {
    pub db: Db,
    pub settings: RwLock<Settings>,
    pub gemini: GeminiHandle,
    pub jobs: Arc<JobManager>,
    pub reads: Arc<ReadTracker>,
    pub files: FileIndex,
    pub mcp_port: AtomicU16,
    mcp_calls: AtomicU64,
    last_mcp_call: AtomicI64,
    last_status_emit: AtomicI64,
    emitter: Arc<dyn Emitter>,
    rt: Mutex<Runtime>,
    gemini_status: Mutex<GeminiStatus>,
}

fn humanize(name: &str) -> String {
    name.split('_')
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Parse the "Key: value" details Gemini renders in a confirmation card, using the tool's
/// known parameter names so multi-line values stay intact.
fn parse_card_details(details: &str, params: &[String]) -> serde_json::Map<String, Value> {
    let labels: Vec<(String, String)> = params.iter().map(|p| (format!("{}: ", humanize(p)), p.clone())).collect();
    let mut out = serde_json::Map::new();
    let mut cur: Option<(String, String)> = None;
    for line in details.split('\n') {
        let hit = labels.iter().find(|(l, _)| line.starts_with(l.as_str()) || line == l.trim_end());
        if let Some((label, key)) = hit {
            if let Some((k, v)) = cur.take() {
                out.insert(k, Value::String(v));
            }
            cur = Some((key.clone(), line.get(label.len()..).unwrap_or("").to_string()));
        } else if let Some((_, v)) = cur.as_mut() {
            v.push('\n');
            v.push_str(line);
        }
    }
    if let Some((k, v)) = cur.take() {
        out.insert(k, Value::String(v));
    }
    out
}

fn tool_params(tool: &str) -> Vec<String> {
    tools::definitions()
        .into_iter()
        .find(|d| d.name == tool)
        .and_then(|d| d.schema["properties"].as_object().map(|o| o.keys().cloned().collect()))
        .unwrap_or_default()
}

/// Map the tool name shown in a confirmation card ("Edit", "edit", "Multi Edit", "multi_edit")
/// to the GCode tool.
fn tool_for_display(display: &str) -> Option<&'static str> {
    let d = display.trim();
    tools::definitions()
        .into_iter()
        .map(|t| t.name)
        .find(|n| humanize(n).eq_ignore_ascii_case(d) || n.eq_ignore_ascii_case(d) || n.replace('_', " ").eq_ignore_ascii_case(d))
}

/// Extract `Sid: s_xxx` from card details, whatever tool it is for.
fn card_sid(details: &str) -> Option<String> {
    details.lines().find_map(|l| l.strip_prefix("Sid: ").or_else(|| l.strip_prefix("sid: ")).map(|s| s.trim().to_string()))
}

fn preview_diff(tool: &str, args: &serde_json::Map<String, Value>, path: Option<&Path>, workspace: &Path) -> Option<String> {
    let p = path?;
    let label = paths::display_rel(p, workspace);
    let old = std::fs::read_to_string(p).unwrap_or_default();
    let get = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let new = match tool {
        "write" => get("content"),
        "edit" => {
            let (o, n) = (get("old_string"), get("new_string"));
            if o.is_empty() || !old.contains(&o) {
                return None;
            }
            if get("replace_all") == "true" {
                old.replace(&o, &n)
            } else {
                old.replacen(&o, &n, 1)
            }
        }
        "multi_edit" => {
            let edits: Value = serde_json::from_str(&get("edits")).ok()?;
            let mut c = old.clone();
            for e in edits.as_array()? {
                let o = e.get("old_string")?.as_str()?;
                let n = e.get("new_string")?.as_str()?;
                if !c.contains(o) {
                    return None;
                }
                c = if e.get("replace_all").and_then(Value::as_bool).unwrap_or(false) { c.replace(o, n) } else { c.replacen(o, n, 1) };
            }
            c
        }
        _ => return None,
    };
    Some(crate::mcp::tools::fs::unified_diff(&old, &new, &label).text)
}

impl AppCore {
    pub fn new(db: Db, settings: Settings, gemini: GeminiHandle, jobs: Arc<JobManager>, reads: Arc<ReadTracker>, emitter: Arc<dyn Emitter>) -> Arc<AppCore> {
        jobs.default_timeout_secs.store(settings.bash_timeout_secs as u64, Ordering::Relaxed);
        Arc::new(AppCore {
            db,
            settings: RwLock::new(settings),
            gemini,
            jobs,
            reads,
            files: FileIndex::default(),
            mcp_port: AtomicU16::new(0),
            mcp_calls: AtomicU64::new(0),
            last_mcp_call: AtomicI64::new(0),
            last_status_emit: AtomicI64::new(0),
            emitter,
            rt: Mutex::new(Runtime::default()),
            gemini_status: Mutex::new(GeminiStatus::default()),
        })
    }

    fn emit<T: serde::Serialize>(&self, event: &str, payload: &T) {
        if let Ok(v) = serde_json::to_value(payload) {
            self.emitter.emit(event, v);
        }
    }

    // ------------------------------------------------------------------ sessions

    pub fn session_info(&self, row: &SessionRow) -> SessionInfo {
        let rt = self.rt.lock();
        let srt = rt.sessions.get(&row.id);
        let pending = rt.approvals.values().filter(|a| a.sid == row.id).count() as u32;
        let has_active = srt.and_then(|s| s.active_turn).is_some();
        let status = match (has_active, srt.and_then(|s| s.active_status)) {
            (true, Some(TurnStatus::AwaitingApproval)) => SessionStatus::AwaitingApproval,
            (true, Some(s)) if s.is_active() => {
                if pending > 0 {
                    SessionStatus::AwaitingApproval
                } else {
                    SessionStatus::Running
                }
            }
            (true, _) => {
                if pending > 0 {
                    SessionStatus::AwaitingApproval
                } else {
                    SessionStatus::Running
                }
            }
            (false, Some(TurnStatus::Error)) => SessionStatus::Error,
            (false, _) => SessionStatus::Idle,
        };
        SessionInfo {
            id: row.id.clone(),
            title: row.title.clone(),
            workspace: row.workspace.clone(),
            gemini_chat_id: row.gemini_chat_id.clone(),
            model: row.model.clone(),
            mode: row.mode,
            status,
            created_at: row.created_at,
            updated_at: row.updated_at,
            archived: row.archived,
            pending_approvals: pending,
            turn_count: row.turn_count,
        }
    }

    pub fn emit_session(&self, sid: &str) {
        if let Ok(Some(row)) = self.db.get_session(sid) {
            let info = self.session_info(&row);
            self.emit("gcode://session-updated", &info);
        }
    }

    pub fn list_sessions(&self) -> Result<Vec<SessionInfo>> {
        Ok(self.db.list_sessions()?.iter().map(|r| self.session_info(r)).collect())
    }

    pub fn create_session(&self, workspace: &str, title: Option<String>, mode: Option<PermissionMode>, model: Option<String>) -> Result<SessionInfo> {
        let ws = paths::normalize(&paths::expand_tilde(workspace));
        if !ws.is_dir() {
            return Err(anyhow!("工作区目录不存在：{}", ws.display()));
        }
        let now = now_ms();
        let id = format!("s_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
        let s = self.settings.read().clone();
        let row = SessionRow {
            id: id.clone(),
            title: title.filter(|t| !t.trim().is_empty()).unwrap_or_else(|| DEFAULT_TITLE.into()),
            workspace: ws.to_string_lossy().into_owned(),
            gemini_chat_id: None,
            model: model.or(s.default_model.clone()),
            mode: mode.unwrap_or(s.default_mode),
            created_at: now,
            updated_at: now,
            archived: false,
            cwd: None,
            todos: vec![],
            turn_count: 0,
        };
        self.db.insert_session(&row)?;
        self.remember_workspace(&row.workspace);
        let info = self.session_info(&row);
        self.emit("gcode://session-updated", &info);
        Ok(info)
    }

    fn remember_workspace(&self, ws: &str) {
        let mut s = self.settings.write();
        s.recent_workspaces.retain(|w| w != ws);
        s.recent_workspaces.insert(0, ws.to_string());
        s.recent_workspaces.truncate(12);
        let _ = settings::save_settings(&s);
    }

    pub fn update_session(&self, id: &str, title: Option<String>, mode: Option<PermissionMode>, model: Option<Option<String>>, archived: Option<bool>) -> Result<SessionInfo> {
        let mut row = self.db.get_session(id)?.ok_or_else(|| anyhow!("会话不存在"))?;
        if let Some(t) = title.filter(|t| !t.trim().is_empty()) {
            row.title = t.trim().to_string();
        }
        if let Some(m) = mode {
            row.mode = m;
        }
        if let Some(m) = model {
            row.model = m;
        }
        if let Some(a) = archived {
            row.archived = a;
        }
        row.updated_at = now_ms();
        self.db.update_session(&row)?;
        let info = self.session_info(&row);
        self.emit("gcode://session-updated", &info);
        Ok(info)
    }

    pub async fn delete_session(&self, id: &str, delete_gemini_chat: bool) -> Result<()> {
        let row = self.db.get_session(id)?.ok_or_else(|| anyhow!("会话不存在"))?;
        self.jobs.kill_session(id);
        if let Some(chat) = &row.gemini_chat_id {
            self.gemini.unwatch(chat);
            if delete_gemini_chat {
                if let Err(e) = self.gemini.delete_chat(chat).await {
                    log::warn!("delete_session {id}: failed to delete gemini chat {chat}: {e}");
                    return Err(anyhow!("删除 Gemini 对话失败：{e}"));
                }
            }
        }
        {
            let mut rt = self.rt.lock();
            rt.sessions.remove(id);
            rt.approvals.retain(|_, a| a.sid != id);
        }
        self.reads.forget_session(id);
        let _ = std::fs::remove_dir_all(settings::attachments_dir().join(id));
        let _ = std::fs::remove_dir_all(settings::tool_outputs_dir().join(id));
        self.db.delete_session(id)?;
        self.emitter.emit("gcode://session-removed", json!({ "id": id }));
        Ok(())
    }

    pub fn timeline(&self, sid: &str) -> Result<SessionTimeline> {
        let row = self.db.get_session(sid)?.ok_or_else(|| anyhow!("会话不存在"))?;
        let ws = PathBuf::from(&row.workspace);
        Ok(SessionTimeline {
            session: self.session_info(&row),
            turns: self.db.list_turns(sid)?,
            items: self.db.list_items(sid)?,
            todos: row.todos.clone(),
            jobs: self.jobs.list(sid),
            changed_files: files::changed_files(&self.db, sid, &ws).unwrap_or_default(),
        })
    }

    // ------------------------------------------------------------------ items

    fn add_item(&self, sid: &str, turn_id: Option<i64>, data: ItemData) -> Option<i64> {
        match self.db.insert_item(sid, turn_id, &data) {
            Ok(item) => {
                self.emit("gcode://item-upserted", &item);
                Some(item.id)
            }
            Err(e) => {
                log::error!("insert item: {e}");
                None
            }
        }
    }

    fn set_item(&self, id: i64, data: ItemData) {
        if let Ok(Some(mut item)) = self.db.get_item(id) {
            item.data = data;
            if self.db.update_item(&item).is_ok() {
                self.emit("gcode://item-upserted", &item);
            }
        }
    }

    fn notice(&self, sid: &str, turn_id: Option<i64>, level: NoticeLevel, text: impl Into<String>) {
        self.add_item(sid, turn_id, ItemData::Notice { level, text: text.into() });
    }

    fn update_turn(&self, turn: &TurnInfo) {
        let _ = self.db.update_turn(turn);
        self.emit("gcode://turn-updated", turn);
    }

    fn set_turn_status(&self, turn_id: i64, status: TurnStatus, error: Option<String>) -> Option<TurnInfo> {
        let mut t = self.db.get_turn(turn_id).ok()??;
        t.status = status;
        if error.is_some() {
            t.error = error;
        }
        if !status.is_active() && t.ended_at.is_none() {
            t.ended_at = Some(now_ms());
        }
        self.update_turn(&t);
        let mut rt = self.rt.lock();
        let s = rt.sessions.entry(t.session_id.clone()).or_default();
        if s.active_turn == Some(turn_id) {
            s.active_status = Some(status);
        }
        drop(rt);
        Some(t)
    }

    // ------------------------------------------------------------------ messages

    pub fn read_attachment_data_url(&self, path: &str) -> Result<String> {
        let root = settings::attachments_dir();
        let target = PathBuf::from(path);
        if !paths::is_inside(&target, &root) {
            return Err(anyhow!("无权读取该图片路径"));
        }
        let mime = match target.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase().as_str() {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "webp" => "image/webp",
            _ => return Err(anyhow!("不支持的图片格式")),
        };
        let meta = std::fs::metadata(&target).map_err(|_| anyhow!("图片文件不存在"))?;
        if meta.len() > 8 * 1024 * 1024 {
            return Err(anyhow!("图片超过 8 MB"));
        }
        let bytes = std::fs::read(&target)?;
        let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
        Ok(format!("data:{mime};base64,{b64}"))
    }

    pub fn send_message(self: &Arc<Self>, sid: &str, text: &str, images: Vec<ImageInput>) -> Result<TurnInfo> {
        let text = text.trim();
        if text.is_empty() && images.is_empty() {
            return Err(anyhow!("消息不能为空"));
        }
        let row = self.db.get_session(sid)?.ok_or_else(|| anyhow!("会话不存在"))?;
        let saved = save_attachments(sid, &images)?;
        let turn = self.db.insert_turn(sid, text, row.model.as_deref())?;
        self.add_item(sid, Some(turn.id), ItemData::UserMessage { text: text.to_string(), images: saved });
        self.emit("gcode://turn-updated", &turn);
        let busy = {
            let mut rt = self.rt.lock();
            let s = rt.sessions.entry(sid.to_string()).or_default();
            if s.active_turn.is_some() {
                s.queue.push_back(turn.id);
                true
            } else {
                false
            }
        };
        let _ = self.db.touch_session(sid);
        if !busy {
            self.start_turn(sid, turn.id);
        }
        self.emit_session(sid);
        Ok(turn)
    }

    pub fn cancel_queued_turn(&self, sid: &str, turn_id: i64) -> Result<()> {
        let removed = {
            let mut rt = self.rt.lock();
            if let Some(s) = rt.sessions.get_mut(sid) {
                if let Some(pos) = s.queue.iter().position(|&id| id == turn_id) {
                    s.queue.remove(pos);
                    true
                } else {
                    false
                }
            } else {
                false
            }
        };
        if !removed {
            return Err(anyhow!("该消息已开始发送或不在队列中，无法取消"));
        }
        self.db.delete_turn(turn_id)?;
        self.emitter.emit("gcode://turn-removed", json!({ "sessionId": sid, "turnId": turn_id }));
        self.emit_session(sid);
        Ok(())
    }

    fn turn_attachment_paths(&self, sid: &str, turn_id: i64) -> Vec<String> {
        let Ok(items) = self.db.list_items(sid) else { return vec![] };
        for it in items {
            if it.turn_id == Some(turn_id) {
                if let ItemData::UserMessage { images, .. } = it.data {
                    return images.into_iter().map(|i| i.path).collect();
                }
            }
        }
        vec![]
    }

    fn start_turn(self: &Arc<Self>, sid: &str, turn_id: i64) {
        let Ok(Some(row)) = self.db.get_session(sid) else { return };
        let Ok(Some(turn)) = self.db.get_turn(turn_id) else { return };
        let first_turn = !self.db.session_has_sent(sid).unwrap_or(false);
        let notes = {
            let mut rt = self.rt.lock();
            let s = rt.sessions.entry(sid.to_string()).or_default();
            s.active_turn = Some(turn_id);
            s.active_status = Some(TurnStatus::Sending);
            s.progress_item = None;
            s.assistant_item = None;
            s.last_md = None;
            s.last_steps.clear();
            s.last_title = None;
            s.idle_since = None;
            std::mem::take(&mut s.pending_notes)
        };
        let attachments = self.turn_attachment_paths(sid, turn_id);
        let image_paths: Vec<PathBuf> = attachments.iter().map(PathBuf::from).collect();
        let settings = self.settings.read().clone();
        let message = prompt::build_message(
            &MessageContext {
                sid,
                turn: turn.index,
                workspace: &row.workspace,
                mode: row.mode,
                first_turn,
                custom_instructions: &settings.custom_instructions,
                notes: &notes,
                attachments: &attachments,
            },
            &turn.user_text,
        );
        let model = row.model.clone().or(settings.default_model.clone());
        if turn.status == TurnStatus::Queued {
            let _ = self.db.set_turn_started_at(turn_id, now_ms());
        }
        self.set_turn_status(turn_id, TurnStatus::Sending, None);
        self.emit_session(sid);
        let me = self.clone();
        let sid = sid.to_string();
        let chat = row.gemini_chat_id.clone();
        tauri::async_runtime::spawn(async move {
            match me.gemini.send_turn(turn_id, chat.clone(), message.clone(), image_paths, model).await {
                Ok(chat_id) => {
                    let _ = me.db.set_turn_sent_text(turn_id, &message);
                    if chat.is_none() {
                        if let Ok(Some(mut r)) = me.db.get_session(&sid) {
                            r.gemini_chat_id = Some(chat_id.clone());
                            r.updated_at = now_ms();
                            let _ = me.db.update_session(&r);
                        }
                    }
                    // The turn may already have progressed through observations.
                    if let Ok(Some(t)) = me.db.get_turn(turn_id) {
                        if t.status == TurnStatus::Sending {
                            me.set_turn_status(turn_id, TurnStatus::Running, None);
                        }
                    }
                    me.emit_session(&sid);
                }
                Err(e) => {
                    me.notice(&sid, Some(turn_id), NoticeLevel::Error, format!("发送到 Gemini 失败：{e}"));
                    me.set_turn_status(turn_id, TurnStatus::Error, Some(e));
                    me.end_active(&sid, false);
                }
            }
        });
    }

    /// Clear the active turn and start the next queued message (unless `continue_queue` is false,
    /// in which case queued turns are cancelled).
    fn end_active(self: &Arc<Self>, sid: &str, continue_queue: bool) {
        let (next, cancelled) = {
            let mut rt = self.rt.lock();
            let s = rt.sessions.entry(sid.to_string()).or_default();
            s.active_turn = None;
            if s.active_status != Some(TurnStatus::Error) {
                s.active_status = None;
            }
            if continue_queue {
                (s.queue.pop_front(), vec![])
            } else {
                (None, s.queue.drain(..).collect::<Vec<_>>())
            }
        };
        for t in cancelled {
            self.set_turn_status(t, TurnStatus::Stopped, Some("前一轮没有正常完成，这条消息未发送".into()));
        }
        if let Some(t) = next {
            self.start_turn(sid, t);
        }
        self.emit_session(sid);
    }

    pub async fn stop_turn(self: &Arc<Self>, sid: &str) -> Result<()> {
        let row = self.db.get_session(sid)?.ok_or_else(|| anyhow!("会话不存在"))?;
        let active = self.rt.lock().sessions.get(sid).and_then(|s| s.active_turn);
        let Some(turn_id) = active else { return Ok(()) };
        self.jobs.kill_session(sid);
        if let Some(chat) = &row.gemini_chat_id {
            self.gemini.stop(chat).await.map_err(|e| anyhow!(e))?;
            self.gemini.unwatch(chat);
        }
        // Drop pending approvals for this session.
        let pending: Vec<(String, i64)> = {
            let mut rt = self.rt.lock();
            let ids: Vec<String> = rt.approvals.iter().filter(|(_, a)| a.sid == sid).map(|(k, _)| k.clone()).collect();
            ids.into_iter().filter_map(|k| rt.approvals.remove(&k).map(|a| (k, a.item_id))).collect()
        };
        for (_, item_id) in pending {
            self.mark_approval(item_id, ApprovalState::Expired, Some("user"));
        }
        self.finish_turn(sid, turn_id, TurnStatus::Stopped, false);
        Ok(())
    }

    fn finish_turn(self: &Arc<Self>, sid: &str, turn_id: i64, status: TurnStatus, continue_queue: bool) {
        let (md, assistant_item, title) = {
            let rt = self.rt.lock();
            let s = rt.sessions.get(sid);
            (s.and_then(|s| s.last_md.clone()), s.and_then(|s| s.assistant_item), s.and_then(|s| s.gemini_title.clone()))
        };
        if let Some(md) = &md {
            let data = ItemData::AssistantMessage { markdown: md.clone(), partial: false };
            match assistant_item {
                Some(id) => self.set_item(id, data),
                None => {
                    self.add_item(sid, Some(turn_id), data);
                }
            }
        }
        if let Ok(Some(mut t)) = self.db.get_turn(turn_id) {
            t.status = status;
            t.ended_at = Some(now_ms());
            t.final_markdown = md.clone();
            t.gemini_title = title.clone();
            self.update_turn(&t);
        }
        {
            let mut rt = self.rt.lock();
            let s = rt.sessions.entry(sid.to_string()).or_default();
            s.active_status = Some(status);
        }
        // Adopt Gemini's chat title for sessions that still have the default title.
        if let (Some(title), Ok(Some(mut row))) = (title, self.db.get_session(sid)) {
            if row.title == DEFAULT_TITLE && !title.trim().is_empty() && !title.starts_with(prompt::MESSAGE_MARKER) {
                row.title = title;
                row.updated_at = now_ms();
                let _ = self.db.update_session(&row);
            }
        }
        if let Ok(Some(row)) = self.db.get_session(sid) {
            if let Some(chat) = &row.gemini_chat_id {
                self.gemini.unwatch(chat);
            }
            let ws = PathBuf::from(&row.workspace);
            if let Ok(files) = files::changed_files(&self.db, sid, &ws) {
                self.emit("gcode://changed-files", &ChangedFilesEvent { session_id: sid.to_string(), files });
            }
            let s = self.settings.read().clone();
            if status == TurnStatus::Done && s.notify_on_done && !self.emitter.window_focused() {
                let body: String = md.unwrap_or_default().chars().take(120).collect();
                self.emitter.notify(&format!("GCode · {}", row.title), if body.is_empty() { "任务完成" } else { &body });
            }
        }
        self.end_active(sid, continue_queue || status == TurnStatus::Done);
    }

    // ------------------------------------------------------------------ driver events

    pub fn on_driver_event(self: &Arc<Self>, ev: DriverEvent) {
        match ev {
            DriverEvent::Status(s) => {
                *self.gemini_status.lock() = s;
                self.emit_gemini_status();
            }
            DriverEvent::Sidebar { chat_id, title, badge: _ } => {
                if let Ok(Some(row)) = self.db.find_session_by_chat(&chat_id) {
                    let mut rt = self.rt.lock();
                    rt.sessions.entry(row.id.clone()).or_default().gemini_title = Some(title);
                }
            }
            DriverEvent::Observation { chat_id, turn_id, running, user_seen, row } => {
                self.on_observation(&chat_id, turn_id, running, user_seen, row);
            }
        }
    }

    pub fn gemini_status(&self) -> GeminiStatus {
        let mut s = self.gemini_status.lock().clone();
        s.mcp_port = self.mcp_port.load(Ordering::Relaxed);
        s.mcp_calls = self.mcp_calls.load(Ordering::Relaxed);
        let last = self.last_mcp_call.load(Ordering::Relaxed);
        s.last_mcp_call_at = (last > 0).then_some(last);
        s
    }

    pub fn emit_gemini_status(&self) {
        self.last_status_emit.store(now_ms(), Ordering::Relaxed);
        let s = self.gemini_status();
        self.emit("gcode://gemini-status", &s);
    }

    fn on_observation(self: &Arc<Self>, chat_id: &str, turn_id: i64, running: bool, user_seen: bool, row: Option<AssistantRow>) {
        let Ok(Some(session)) = self.db.find_session_by_chat(chat_id) else { return };
        let sid = session.id.clone();
        let active = self.rt.lock().sessions.get(&sid).and_then(|s| s.active_turn);
        if active != Some(turn_id) {
            return;
        }
        if !user_seen {
            return;
        }
        let Some(row) = row else { return };

        // Progress line (Gemini's own steps).
        let title = row.heading.clone().or(row.summary.clone());
        let (progress_item, steps_changed) = {
            let rt = self.rt.lock();
            let s = rt.sessions.get(&sid);
            let changed = s.map(|s| s.last_steps != row.steps || s.last_title != title).unwrap_or(true);
            (s.and_then(|s| s.progress_item), changed)
        };
        if steps_changed && (!row.steps.is_empty() || title.is_some()) {
            let data = ItemData::Progress { title: title.clone(), steps: row.steps.clone() };
            let id = match progress_item {
                Some(id) => {
                    self.set_item(id, data);
                    Some(id)
                }
                None => self.add_item(&sid, Some(turn_id), data),
            };
            let mut rt = self.rt.lock();
            let s = rt.sessions.entry(sid.clone()).or_default();
            s.progress_item = id;
            s.last_steps = row.steps.clone();
            s.last_title = title;
        }

        // Streaming answer.
        if let Some(md) = &row.markdown {
            let (item, changed) = {
                let rt = self.rt.lock();
                let s = rt.sessions.get(&sid);
                (s.and_then(|s| s.assistant_item), s.map(|s| s.last_md.as_deref() != Some(md)).unwrap_or(true))
            };
            if changed {
                let data = ItemData::AssistantMessage { markdown: md.clone(), partial: !row.finished };
                let id = match item {
                    Some(id) => {
                        self.set_item(id, data);
                        Some(id)
                    }
                    None => self.add_item(&sid, Some(turn_id), data),
                };
                let mut rt = self.rt.lock();
                let s = rt.sessions.entry(sid.clone()).or_default();
                s.assistant_item = id;
                s.last_md = Some(md.clone());
            }
        }

        if let Some(card) = &row.card {
            let fresh = {
                let mut rt = self.rt.lock();
                rt.sessions.entry(sid.clone()).or_default().handled_cards.insert(card.key())
            };
            if fresh {
                self.set_turn_status(turn_id, TurnStatus::AwaitingApproval, None);
                self.handle_card(&session, chat_id, turn_id, card.clone());
                self.emit_session(&sid);
            }
            return;
        }

        // The card is gone: identical cards later in the session must be handled again.
        self.rt.lock().sessions.entry(sid.clone()).or_default().handled_cards.clear();

        let cur = self.rt.lock().sessions.get(&sid).and_then(|s| s.active_status);
        if running && cur == Some(TurnStatus::AwaitingApproval) {
            self.set_turn_status(turn_id, TurnStatus::Running, None);
            self.emit_session(&sid);
        }

        if row.stopped {
            self.finish_turn(&sid, turn_id, TurnStatus::Stopped, true);
            return;
        }
        if !running && row.finished {
            self.finish_turn(&sid, turn_id, TurnStatus::Done, true);
            return;
        }
        // Not running, no card, no action bar yet: Gemini is usually a beat away from rendering
        // the final answer. If nothing changes for a while, treat the turn as done.
        if !running {
            let since = {
                let mut rt = self.rt.lock();
                let s = rt.sessions.entry(sid.clone()).or_default();
                *s.idle_since.get_or_insert_with(Instant::now)
            };
            if since.elapsed() > Duration::from_secs(8) && (row.markdown.is_some() || row.waiting_input) {
                self.finish_turn(&sid, turn_id, TurnStatus::Done, true);
            }
        } else {
            let mut rt = self.rt.lock();
            rt.sessions.entry(sid.clone()).or_default().idle_since = None;
        }
    }

    // ------------------------------------------------------------------ approvals

    fn engine_for(&self, workspace: &Path) -> Engine {
        let global = self.settings.read().permissions.clone();
        let project = load_project_settings(workspace).permissions;
        Engine::new(workspace, &[&global, &project])
    }

    fn handle_card(self: &Arc<Self>, session: &SessionRow, chat_id: &str, turn_id: i64, card: Card) {
        let ws = PathBuf::from(&session.workspace);
        let allow_button = card.buttons.last().map(|b| b.id.clone()).unwrap_or_default();
        let deny_button = card.buttons.first().map(|b| b.id.clone()).unwrap_or_default();
        let mut tool = card.tool_display.as_deref().and_then(tool_for_display);
        let sid_in_card = card_sid(&card.details);
        if tool.is_none() && sid_in_card.as_deref() == Some(session.id.as_str()) {
            // Our card with a title we couldn't parse: infer the tool from its parameters.
            tool = if card.details.contains("Command: ") {
                Some("bash")
            } else if card.details.contains("Edits: ") {
                Some("multi_edit")
            } else if card.details.contains("Old String: ") {
                Some("edit")
            } else if card.details.contains("Content: ") {
                Some("write")
            } else {
                None
            };
        }
        let parsed = tool.map(|t| parse_card_details(&card.details, &tool_params(t))).unwrap_or_default();
        let ours = tool.is_some() && sid_in_card.as_deref().map(|s| s == session.id).unwrap_or(true);
        let approval_id = uuid::Uuid::new_v4().simple().to_string();

        log::info!("card title={:?} tool_display={:?} -> tool={tool:?} sid={sid_in_card:?}", card.title, card.tool_display);
        if !ours {
            // A Gemini-native confirmation (network, packages, another MCP server...).
            if session.mode == PermissionMode::Bypass {
                self.press_async(chat_id, &card.key(), &allow_button, None);
                return;
            }
            let view = ApprovalView {
                approval_id: approval_id.clone(),
                tool: "external".into(),
                title: card.title.clone(),
                details: card.details.clone(),
                args: json!({}),
                command: None,
                file_path: None,
                preview_diff: None,
                outside_workspace: false,
                dangerous: false,
                buttons: card.buttons.iter().map(|b| b.label.clone()).collect(),
                state: ApprovalState::Pending,
                decided_by: None,
                suggested_rule: None,
            };
            self.open_approval(session, chat_id, turn_id, &card, view, allow_button, deny_button, "external".into(), None);
            return;
        }

        let tool = tool.unwrap();
        let cwd = self.session_cwd(session);
        let path = parsed.get("file_path").and_then(Value::as_str).map(|p| paths::resolve(p, &cwd));
        let command = parsed.get("command").and_then(Value::as_str).map(str::to_string);
        let decision = self.engine_for(&ws).decide(&Request {
            tool,
            mode: session.mode,
            workspace: &ws,
            path: path.as_deref(),
            command: command.as_deref(),
        });
        let key = path.as_ref().map(|p| p.to_string_lossy().into_owned()).or(command.clone());
        log::info!("card in {chat_id}: tool={tool} key={key:?} decision={decision:?}");
        match decision {
            Decision::Allow { .. } => {
                self.push_preapproval(&session.id, tool, key);
                self.press_async(chat_id, &card.key(), &allow_button, None);
            }
            Decision::Deny { reason, .. } => {
                self.notice(&session.id, Some(turn_id), NoticeLevel::Warning, format!("已自动拒绝 {}：{}", humanize(tool), reason));
                self.press_async(chat_id, &card.key(), &deny_button, None);
            }
            Decision::Ask { dangerous, outside_workspace, suggested_rule } => {
                let preview = preview_diff(tool, &parsed, path.as_deref(), &ws);
                let mut shown = parsed.clone();
                shown.remove("sid");
                let view = ApprovalView {
                    approval_id,
                    tool: tool.to_string(),
                    title: match tool {
                        "bash" => "运行命令".into(),
                        "write" => "写入文件".into(),
                        _ => "修改文件".into(),
                    },
                    details: card.details.clone(),
                    args: Value::Object(shown),
                    command,
                    file_path: path.map(|p| p.to_string_lossy().into_owned()),
                    preview_diff: preview,
                    outside_workspace,
                    dangerous,
                    buttons: vec![],
                    state: ApprovalState::Pending,
                    decided_by: None,
                    suggested_rule: suggested_rule.clone(),
                };
                self.open_approval(session, chat_id, turn_id, &card, view, allow_button, deny_button, tool.to_string(), key);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn open_approval(
        &self,
        session: &SessionRow,
        chat_id: &str,
        turn_id: i64,
        card: &Card,
        view: ApprovalView,
        allow_button: String,
        deny_button: String,
        tool: String,
        key: Option<String>,
    ) {
        let id = view.approval_id.clone();
        let suggested = view.suggested_rule.clone();
        let Some(item_id) = self.add_item(&session.id, Some(turn_id), ItemData::Approval(view)) else { return };
        self.rt.lock().approvals.insert(
            id,
            PendingApproval {
                sid: session.id.clone(),
                chat_id: chat_id.to_string(),
                card_key: card.key(),
                allow_button,
                deny_button,
                buttons: card.buttons.clone(),
                item_id,
                suggested_rule: suggested,
                workspace: PathBuf::from(&session.workspace),
                tool,
                key,
            },
        );
        self.emit_session(&session.id);
        if self.settings.read().notify_on_approval && !self.emitter.window_focused() {
            self.emitter.notify(&format!("GCode · {}", session.title), "有一个操作等待你批准");
        }
    }

    fn push_preapproval(&self, sid: &str, tool: &str, key: Option<String>) {
        let mut rt = self.rt.lock();
        rt.preapprovals.retain(|p| p.at.elapsed() < Duration::from_secs(120));
        rt.preapprovals.push(PreApproval { sid: sid.to_string(), tool: tool.to_string(), key, at: Instant::now() });
    }

    fn press_async(self: &Arc<Self>, chat_id: &str, card_key: &str, button: &str, done: Option<(i64, ApprovalState, &'static str)>) {
        let me = self.clone();
        let chat = chat_id.to_string();
        let key = card_key.to_string();
        let button = button.to_string();
        tauri::async_runtime::spawn(async move {
            let t0 = std::time::Instant::now();
        let r = me.gemini.press_card(&chat, &key, &button).await;
        log::info!("press {button} in {chat} -> {r:?} ({:?})", t0.elapsed());
            if let Some((item, state, by)) = done {
                match r {
                    Ok(()) => me.mark_approval(item, state, Some(by)),
                    Err(e) => {
                        log::warn!("press card: {e}");
                        me.mark_approval(item, ApprovalState::Expired, Some(by));
                    }
                }
            } else if let Err(e) = r {
                log::warn!("press card: {e}");
            }
        });
    }

    fn mark_approval(&self, item_id: i64, state: ApprovalState, by: Option<&str>) {
        if let Ok(Some(item)) = self.db.get_item(item_id) {
            if let ItemData::Approval(mut v) = item.data {
                v.state = state;
                v.decided_by = by.map(str::to_string);
                let sid = item.session_id.clone();
                self.set_item(item_id, ItemData::Approval(v));
                self.emit_session(&sid);
            }
        }
    }

    pub fn respond_approval(self: &Arc<Self>, approval_id: &str, decision: ApprovalDecision, feedback: Option<String>, button_index: Option<usize>) -> Result<()> {
        let p = self.rt.lock().approvals.remove(approval_id).ok_or_else(|| anyhow!("这个审批已经处理过或已失效"))?;
        if p.tool == "external" {
            let idx = button_index.unwrap_or(match decision {
                ApprovalDecision::Deny => 0,
                _ => p.buttons.len().saturating_sub(1),
            });
            let btn = p.buttons.get(idx).map(|b| b.id.clone()).ok_or_else(|| anyhow!("按钮不存在"))?;
            let state = if btn == p.deny_button { ApprovalState::Denied } else { ApprovalState::Allowed };
            self.press_async(&p.chat_id, &p.card_key, &btn, Some((p.item_id, state, "user")));
            return Ok(());
        }
        match decision {
            ApprovalDecision::Allow | ApprovalDecision::AllowAlways => {
                if decision == ApprovalDecision::AllowAlways {
                    if let Some(rule) = &p.suggested_rule {
                        settings::add_project_allow_rule(&p.workspace, rule)?;
                    }
                }
                self.push_preapproval(&p.sid, &p.tool, p.key.clone());
                self.press_async(&p.chat_id, &p.card_key, &p.allow_button, Some((p.item_id, ApprovalState::Allowed, "user")));
            }
            ApprovalDecision::Deny => {
                self.press_async(&p.chat_id, &p.card_key, &p.deny_button, Some((p.item_id, ApprovalState::Denied, "user")));
                if let Some(fb) = feedback.filter(|f| !f.trim().is_empty()) {
                    // Deliver the user's reason as the next message once this turn ends.
                    if let Ok(turn) = self.db.insert_turn(&p.sid, &format!("（我拒绝了刚才的操作）{}", fb.trim()), None) {
                        self.add_item(&p.sid, Some(turn.id), ItemData::UserMessage { text: turn.user_text.clone(), images: vec![] });
                        self.emit("gcode://turn-updated", &turn);
                        let mut rt = self.rt.lock();
                        rt.sessions.entry(p.sid.clone()).or_default().queue.push_front(turn.id);
                    }
                }
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------------ files

    fn session_cwd(&self, row: &SessionRow) -> PathBuf {
        if let Some(c) = self.rt.lock().sessions.get(&row.id).and_then(|s| s.cwd.clone()) {
            return c;
        }
        row.cwd.as_ref().map(PathBuf::from).filter(|p| p.is_dir()).unwrap_or_else(|| PathBuf::from(&row.workspace))
    }

    pub fn rewind(&self, sid: &str, turn_id: i64) -> Result<Vec<String>> {
        let row = self.db.get_session(sid)?.ok_or_else(|| anyhow!("会话不存在"))?;
        let turn = self.db.get_turn(turn_id)?.ok_or_else(|| anyhow!("轮次不存在"))?;
        if self.rt.lock().sessions.get(sid).and_then(|s| s.active_turn).is_some() {
            return Err(anyhow!("请先停止正在运行的轮次再回滚"));
        }
        let restored = files::rewind(&self.db, sid, turn_id)?;
        self.db.set_turns_rewound_from(sid, turn.index)?;
        for t in self.db.list_turns(sid)? {
            if t.index >= turn.index {
                self.emit("gcode://turn-updated", &t);
            }
        }
        self.reads.forget_session(sid);
        let ws = PathBuf::from(&row.workspace);
        let rels: Vec<String> = restored.iter().map(|p| paths::display_rel(Path::new(p), &ws)).collect();
        let note = if rels.is_empty() {
            format!("用户回滚到了第 {} 轮之前（没有文件需要恢复），请忽略第 {} 轮及之后的结论。", turn.index, turn.index)
        } else {
            format!(
                "用户已把以下文件恢复到第 {} 轮开始之前的状态：{}。第 {} 轮及之后的修改已撤销，请以磁盘上的当前内容为准，需要时重新 read。",
                turn.index,
                rels.join("、"),
                turn.index
            )
        };
        self.rt.lock().sessions.entry(sid.to_string()).or_default().pending_notes.push(note);
        self.notice(sid, None, NoticeLevel::Info, format!("已回滚到第 {} 轮之前，恢复了 {} 个文件", turn.index, restored.len()));
        if let Ok(files) = files::changed_files(&self.db, sid, &ws) {
            self.emit("gcode://changed-files", &ChangedFilesEvent { session_id: sid.to_string(), files });
        }
        Ok(restored)
    }

    pub fn revert_file(&self, sid: &str, path: &str) -> Result<()> {
        let row = self.db.get_session(sid)?.ok_or_else(|| anyhow!("会话不存在"))?;
        files::revert_file(&self.db, sid, path)?;
        let ws = PathBuf::from(&row.workspace);
        self.rt.lock().sessions.entry(sid.to_string()).or_default().pending_notes.push(format!(
            "用户撤销了对 {} 的全部修改，它已恢复到本会话开始修改之前的内容。",
            paths::display_rel(Path::new(path), &ws)
        ));
        if let Ok(files) = files::changed_files(&self.db, sid, &ws) {
            self.emit("gcode://changed-files", &ChangedFilesEvent { session_id: sid.to_string(), files });
        }
        Ok(())
    }

    pub fn file_diff(&self, sid: &str, path: &str) -> Result<String> {
        let row = self.db.get_session(sid)?.ok_or_else(|| anyhow!("会话不存在"))?;
        files::file_diff(&self.db, sid, Path::new(&row.workspace), path)
    }

    // ------------------------------------------------------------------ import / recovery

    pub async fn import_chat(self: &Arc<Self>, chat_id: &str, workspace: &str) -> Result<SessionInfo> {
        if let Some(row) = self.db.find_session_by_chat(chat_id)? {
            return Ok(self.session_info(&row));
        }
        let entries = self.gemini.list_chats().await.map_err(|e| anyhow!(e))?;
        let title = entries.iter().find(|e| e.chat_id == chat_id).map(|e| e.title.clone());
        let rows = self.gemini.read_chat(chat_id).await.map_err(|e| anyhow!(e))?;
        let info = self.create_session(workspace, title, None, None)?;
        let mut row = self.db.get_session(&info.id)?.unwrap();
        row.gemini_chat_id = Some(chat_id.to_string());
        self.db.update_session(&row)?;
        let mut current: Option<i64> = None;
        for r in rows {
            match r {
                Row::User(text) => {
                    let clean = prompt::strip_header(&text);
                    let turn = self.db.insert_turn(&info.id, &clean, None)?;
                    let mut t = turn.clone();
                    t.status = TurnStatus::Done;
                    t.ended_at = Some(now_ms());
                    self.db.update_turn(&t)?;
                    self.db.insert_item(&info.id, Some(t.id), &ItemData::UserMessage { text: clean, images: vec![] })?;
                    current = Some(t.id);
                }
                Row::Assistant(a) => {
                    if let Some(md) = a.markdown {
                        self.db.insert_item(&info.id, current, &ItemData::AssistantMessage { markdown: md.clone(), partial: false })?;
                        if let Some(tid) = current {
                            if let Some(mut t) = self.db.get_turn(tid)? {
                                t.final_markdown = Some(md);
                                self.db.update_turn(&t)?;
                            }
                        }
                    }
                }
            }
        }
        self.notice(&info.id, None, NoticeLevel::Info, "已从 Gemini 导入这段对话。下一条消息会带上 GCode 会话信息，之后 Gemini 就能使用本机工具。");
        let row = self.db.get_session(&info.id)?.unwrap();
        let info = self.session_info(&row);
        self.emit("gcode://session-updated", &info);
        Ok(info)
    }

    pub async fn list_gemini_chats(&self) -> Result<Vec<GeminiChatEntry>> {
        let entries = self.gemini.list_chats().await.map_err(|e| anyhow!(e))?;
        Ok(entries
            .into_iter()
            .map(|e| GeminiChatEntry {
                bound_session_id: self.db.find_session_by_chat(&e.chat_id).ok().flatten().map(|r| r.id),
                chat_id: e.chat_id,
                title: e.title,
                badge: e.badge_text,
            })
            .collect())
    }

    /// Re-attach to turns that were still running when GCode last exited.
    pub fn recover(self: &Arc<Self>) {
        // Any background jobs from a previous run are gone now; settle stale ToolCall items
        // so their cards don't keep pulsing forever in the timeline.
        if let Ok(sessions) = self.db.list_sessions() {
            for s in sessions {
                if let Ok(items) = self.db.list_items(&s.id) {
                    for mut it in items {
                        if let ItemData::ToolCall(ref mut view) = it.data {
                            if view.status == ToolStatus::Background || view.status == ToolStatus::Running {
                                view.status = if view.exit_code.unwrap_or(0) == 0 {
                                    ToolStatus::Done
                                } else {
                                    ToolStatus::Error
                                };
                                let _ = self.db.update_item(&it);
                            }
                        }
                    }
                }
            }
        }
        let Ok(turns) = self.db.list_active_turns() else { return };
        for t in turns {
            let Ok(Some(row)) = self.db.get_session(&t.session_id) else { continue };
            let sent = self.db.get_turn_sent_text(t.id).ok().flatten();
            match (row.gemini_chat_id.as_deref(), sent, t.status) {
                (Some(chat), Some(text), TurnStatus::Running | TurnStatus::AwaitingApproval) => {
                    {
                        let mut rt = self.rt.lock();
                        let s = rt.sessions.entry(t.session_id.clone()).or_default();
                        if s.active_turn.is_some() {
                            continue;
                        }
                        s.active_turn = Some(t.id);
                        s.active_status = Some(TurnStatus::Running);
                    }
                    self.gemini.watch(chat, t.id, &text);
                    self.notice(&t.session_id, Some(t.id), NoticeLevel::Info, "GCode 重新启动，正在继续跟踪这一轮。");
                }
                _ => {
                    let mut t2 = t.clone();
                    t2.status = TurnStatus::Interrupted;
                    t2.ended_at = Some(now_ms());
                    let _ = self.db.update_turn(&t2);
                }
            }
        }
    }

    pub fn shutdown(&self) {
        self.jobs.kill_all();
        let quit = self.settings.read().quit_gemini_on_exit;
        self.gemini.shutdown(quit);
    }
}

// ---------------------------------------------------------------------- ToolHost

impl ToolHost for AppCore {
    fn session(&self, sid: &str) -> Option<SessionCtx> {
        let row = self.db.get_session(sid).ok()??;
        let turn_id = self.rt.lock().sessions.get(sid).and_then(|s| s.active_turn);
        Some(SessionCtx {
            sid: row.id.clone(),
            workspace: PathBuf::from(&row.workspace),
            cwd: self.session_cwd(&row),
            mode: row.mode,
            turn_id,
        })
    }

    fn set_cwd(&self, sid: &str, cwd: &Path) {
        self.rt.lock().sessions.entry(sid.to_string()).or_default().cwd = Some(cwd.to_path_buf());
        if let Ok(Some(mut row)) = self.db.get_session(sid) {
            row.cwd = Some(cwd.to_string_lossy().into_owned());
            let _ = self.db.update_session(&row);
        }
    }

    fn authorize(&self, ctx: &SessionCtx, tool: &str, args: &Value) -> Authz {
        let path = args.get("file_path").and_then(Value::as_str).map(|p| paths::resolve(p, &ctx.cwd));
        let command = args.get("command").and_then(Value::as_str);
        let destructive = tools::is_destructive(tool);
        if destructive {
            let key = path.as_ref().map(|p| p.to_string_lossy().into_owned()).or(command.map(str::to_string));
            let mut rt = self.rt.lock();
            rt.preapprovals.retain(|p| p.at.elapsed() < Duration::from_secs(120));
            log::info!("authorize {tool} key={key:?} preapprovals={}", rt.preapprovals.len());
            if let Some(i) = rt.preapprovals.iter().position(|p| {
                p.sid == ctx.sid && p.tool == tool && (p.key.is_none() || key.is_none() || p.key == key || p.key.as_deref().map(str::trim) == key.as_deref().map(str::trim))
            }) {
                rt.preapprovals.remove(i);
                return Authz::Allow;
            }
        }
        let decision = self.engine_for(&ctx.workspace).decide(&Request {
            tool,
            mode: ctx.mode,
            workspace: &ctx.workspace,
            path: path.as_deref(),
            command,
        });
        match decision {
            Decision::Allow { .. } => Authz::Allow,
            Decision::Deny { reason, .. } => Authz::Deny(reason),
            Decision::Ask { .. } if destructive => Authz::NeedConfirmation(format!(
                "这个操作需要用户批准。请重新调用 client:execute_mcp 执行 `{tool}`，并把 destructiveHint 设为 true（与 list_mcp 中该工具的注解一致），用户会在确认卡里审批。"
            )),
            Decision::Ask { .. } => Authz::Allow,
        }
    }

    fn tool_started(&self, ctx: &SessionCtx, view: &ToolCallView) -> Option<i64> {
        self.add_item(&ctx.sid, ctx.turn_id, ItemData::ToolCall(view.clone()))
    }

    fn tool_updated(&self, _ctx: &SessionCtx, item_id: Option<i64>, view: &ToolCallView) {
        if let Some(id) = item_id {
            self.set_item(id, ItemData::ToolCall(view.clone()));
        }
    }

    fn checkpoint(&self, ctx: &SessionCtx, path: &Path) {
        // Outside a GCode turn (e.g. the model acting on an imported chat) use the latest turn.
        let turn_id = ctx.turn_id.or_else(|| self.db.list_turns(&ctx.sid).ok().and_then(|t| t.last().map(|t| t.id)));
        let Some(turn_id) = turn_id else { return };
        let p = path.to_string_lossy().into_owned();
        if self.db.has_checkpoint(&ctx.sid, turn_id, &p).unwrap_or(true) {
            return;
        }
        let content = match std::fs::metadata(path) {
            Ok(m) if m.is_file() && m.len() <= 32 * 1024 * 1024 => std::fs::read(path).ok(),
            Ok(_) => return,
            Err(_) => None,
        };
        let _ = self.db.insert_checkpoint(&ctx.sid, turn_id, &p, content.as_deref());
    }

    fn file_changed(&self, ctx: &SessionCtx, _path: &Path) {
        if let Ok(files) = files::changed_files(&self.db, &ctx.sid, &ctx.workspace) {
            self.emit("gcode://changed-files", &ChangedFilesEvent { session_id: ctx.sid.clone(), files });
        }
    }

    fn set_todos(&self, ctx: &SessionCtx, todos: Vec<TodoItem>) {
        if let Ok(Some(mut row)) = self.db.get_session(&ctx.sid) {
            row.todos = todos.clone();
            let _ = self.db.update_session(&row);
        }
        self.emit("gcode://todos", &TodosEvent { session_id: ctx.sid.clone(), todos });
    }

    fn jobs_changed(&self, sid: &str, jobs: Vec<JobInfo>) {
        // Sync finished background jobs back to their ToolCall timeline cards so they stop pulsing.
        if let Ok(items) = self.db.list_items(sid) {
            for mut it in items {
                if let ItemData::ToolCall(ref mut view) = it.data {
                    if view.status != ToolStatus::Background {
                        continue;
                    }
                    let Some(jid) = view.job_id.as_deref() else { continue };
                    let Some(job) = jobs.iter().find(|j| j.job_id == jid) else { continue };
                    if job.status == JobStatus::Running {
                        continue;
                    }
                    view.exit_code = job.exit_code;
                    view.status = match job.status {
                        JobStatus::Exited if job.exit_code.unwrap_or(0) == 0 => ToolStatus::Done,
                        _ => ToolStatus::Error,
                    };
                    if self.db.update_item(&it).is_ok() {
                        self.emit("gcode://item-upserted", &it);
                    }
                }
            }
        }
        self.emit("gcode://jobs", &JobsEvent { session_id: sid.to_string(), jobs });
    }

    fn job_output(&self, sid: &str, job_id: &str, chunk: &str) {
        self.emit("gcode://job-output", &JobOutputEvent { session_id: sid.to_string(), job_id: job_id.to_string(), chunk: chunk.to_string() });
    }

    fn mcp_activity(&self) {
        self.mcp_calls.fetch_add(1, Ordering::Relaxed);
        let now = now_ms();
        self.last_mcp_call.store(now, Ordering::Relaxed);
        if now - self.last_status_emit.load(Ordering::Relaxed) > 1000 {
            self.emit_gemini_status();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn humanize_names() {
        assert_eq!(humanize("multi_edit"), "Multi Edit");
        assert_eq!(humanize("bash"), "Bash");
        assert_eq!(tool_for_display("Multi Edit"), Some("multi_edit"));
        assert_eq!(tool_for_display("edit"), Some("edit"));
        assert_eq!(tool_for_display("multi_edit"), Some("multi_edit"));
        assert_eq!(card_sid("File Path: /a\nSid: s_12\n").as_deref(), Some("s_12"));
        assert_eq!(tool_for_display("Probe Edit"), None);
    }

    #[test]
    fn card_details_parse_multiline() {
        let d = "File Path: /tmp/demo/main.rs\nNew String: fn main() {\n    let x = 1;\n}\nOld String: fn main() {\n}\nSid: s_1";
        let params: Vec<String> = ["file_path", "old_string", "new_string", "sid", "replace_all"].iter().map(|s| s.to_string()).collect();
        let m = parse_card_details(d, &params);
        assert_eq!(m["file_path"], "/tmp/demo/main.rs");
        assert_eq!(m["new_string"], "fn main() {\n    let x = 1;\n}");
        assert_eq!(m["old_string"], "fn main() {\n}");
        assert_eq!(m["sid"], "s_1");
    }

    #[test]
    fn preview_for_edit() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("a.txt");
        std::fs::write(&f, "hello\nworld\n").unwrap();
        let mut args = serde_json::Map::new();
        args.insert("old_string".into(), json!("world"));
        args.insert("new_string".into(), json!("there"));
        let d = preview_diff("edit", &args, Some(&f), dir.path()).unwrap();
        assert!(d.contains("-world") && d.contains("+there"));
        let _ = crate::core::permissions::classify("edit");
    }
}
