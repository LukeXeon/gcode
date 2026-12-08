//! Tauri commands (see docs/IPC.md).

use std::sync::Arc;

use tauri::State;

use super::core::AppCore;
use crate::core::settings;
use crate::core::types::*;

type Core<'a> = State<'a, Arc<AppCore>>;
type R<T> = Result<T, String>;

fn e<E: std::fmt::Display>(err: E) -> String {
    err.to_string()
}

#[tauri::command]
pub fn get_bootstrap(core: Core) -> R<Bootstrap> {
    Ok(Bootstrap {
        version: env!("CARGO_PKG_VERSION").into(),
        settings: core.settings.read().clone(),
        sessions: core.list_sessions().map_err(e)?,
        gemini: core.gemini_status(),
        home_dir: crate::core::paths::home_dir().to_string_lossy().into_owned(),
    })
}

#[tauri::command]
pub fn list_sessions(core: Core) -> R<Vec<SessionInfo>> {
    core.list_sessions().map_err(e)
}

#[tauri::command]
pub fn create_session(core: Core, workspace: String, title: Option<String>, mode: Option<PermissionMode>, model: Option<String>) -> R<SessionInfo> {
    core.create_session(&workspace, title, mode, model).map_err(e)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn update_session(
    core: Core,
    id: String,
    title: Option<String>,
    mode: Option<PermissionMode>,
    model: Option<String>,
    clear_model: Option<bool>,
    archived: Option<bool>,
) -> R<SessionInfo> {
    let model = if clear_model.unwrap_or(false) { Some(None) } else { model.map(Some) };
    core.update_session(&id, title, mode, model, archived).map_err(e)
}

#[tauri::command]
pub async fn delete_session(core: Core<'_>, id: String, delete_gemini_chat: bool) -> R<()> {
    core.inner().clone().delete_session(&id, delete_gemini_chat).await.map_err(e)
}

#[tauri::command]
pub fn get_timeline(core: Core, session_id: String) -> R<SessionTimeline> {
    core.timeline(&session_id).map_err(e)
}

#[tauri::command]
pub fn send_message(core: Core, session_id: String, text: String, images: Option<Vec<ImageInput>>) -> R<TurnInfo> {
    core.inner().send_message(&session_id, &text, images.unwrap_or_default()).map_err(e)
}

#[tauri::command]
pub fn cancel_queued_turn(core: Core, session_id: String, turn_id: i64) -> R<()> {
    core.cancel_queued_turn(&session_id, turn_id).map_err(e)
}

#[tauri::command]
pub fn read_attachment_data_url(core: Core, path: String) -> R<String> {
    core.read_attachment_data_url(&path).map_err(e)
}

#[tauri::command]
pub async fn stop_turn(core: Core<'_>, session_id: String) -> R<()> {
    core.inner().clone().stop_turn(&session_id).await.map_err(e)
}

#[tauri::command]
pub fn respond_approval(core: Core, approval_id: String, decision: ApprovalDecision, feedback: Option<String>, button_index: Option<usize>) -> R<()> {
    core.inner().respond_approval(&approval_id, decision, feedback, button_index).map_err(e)
}

#[tauri::command]
pub fn rewind(core: Core, session_id: String, turn_id: i64) -> R<Vec<String>> {
    core.rewind(&session_id, turn_id).map_err(e)
}

#[tauri::command]
pub fn revert_file(core: Core, session_id: String, path: String) -> R<()> {
    core.revert_file(&session_id, &path).map_err(e)
}

#[tauri::command]
pub fn get_file_diff(core: Core, session_id: String, path: String) -> R<String> {
    core.file_diff(&session_id, &path).map_err(e)
}

#[tauri::command]
pub async fn search_files(core: Core<'_>, workspace: String, query: String, limit: Option<usize>) -> R<Vec<String>> {
    let core = core.inner().clone();
    tauri::async_runtime::spawn_blocking(move || core.files.search(std::path::Path::new(&workspace), &query, limit.unwrap_or(30)))
        .await
        .map_err(e)
}

#[tauri::command]
pub async fn get_git_status(workspace: String) -> R<GitStatusInfo> {
    tauri::async_runtime::spawn_blocking(move || crate::app::files::git_status(std::path::Path::new(&workspace)))
        .await
        .map_err(e)
}

#[tauri::command]
pub async fn get_git_diff(workspace: String, path: String, untracked: Option<bool>) -> R<String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::app::files::git_diff(std::path::Path::new(&workspace), &path, untracked.unwrap_or(false))
    })
    .await
    .map_err(e)
}

#[tauri::command]
pub async fn git_stage_file(workspace: String, path: String) -> R<()> {
    tauri::async_runtime::spawn_blocking(move || crate::app::files::git_stage(std::path::Path::new(&workspace), &path))
        .await
        .map_err(e)?
        .map_err(e)
}

#[tauri::command]
pub async fn git_unstage_file(workspace: String, path: String) -> R<()> {
    tauri::async_runtime::spawn_blocking(move || crate::app::files::git_unstage(std::path::Path::new(&workspace), &path))
        .await
        .map_err(e)?
        .map_err(e)
}

#[tauri::command]
pub async fn git_discard_file(workspace: String, path: String, untracked: bool) -> R<()> {
    tauri::async_runtime::spawn_blocking(move || crate::app::files::git_discard(std::path::Path::new(&workspace), &path, untracked))
        .await
        .map_err(e)?
        .map_err(e)
}

#[tauri::command]
pub async fn git_commit_staged(workspace: String, message: String) -> R<String> {
    tauri::async_runtime::spawn_blocking(move || crate::app::files::git_commit(std::path::Path::new(&workspace), &message))
        .await
        .map_err(e)?
        .map_err(e)
}

#[tauri::command]
pub fn run_shell_command(core: Core, session_id: String, command: String) -> R<JobInfo> {
    let cmd = command.trim();
    if cmd.is_empty() {
        return Err("命令不能为空".into());
    }
    let row = core.db.get_session(&session_id).map_err(e)?.ok_or_else(|| "会话不存在".to_string())?;
    let cwd = row
        .cwd
        .as_deref()
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| std::path::PathBuf::from(&row.workspace));
    let timeout = std::time::Duration::from_secs(core.jobs.default_timeout_secs.load(std::sync::atomic::Ordering::Relaxed));
    let job = core.jobs.spawn(core.inner().clone(), cmd, &session_id, &cwd, timeout, true)?;
    Ok(job.info())
}

#[tauri::command]
pub fn get_settings(core: Core) -> R<Settings> {
    Ok(core.settings.read().clone())
}

#[tauri::command]
pub fn update_settings(core: Core, settings: Settings) -> R<Settings> {
    settings::save_settings(&settings).map_err(e)?;
    core.jobs.default_timeout_secs.store(settings.bash_timeout_secs as u64, std::sync::atomic::Ordering::Relaxed);
    core.gemini.set_keep_hidden(settings.keep_gemini_hidden);
    *core.settings.write() = settings.clone();
    Ok(settings)
}

#[tauri::command]
pub fn gemini_show_window(core: Core, show: bool) -> R<()> {
    core.gemini.show_window(show);
    Ok(())
}

#[tauri::command]
pub fn gemini_restart(core: Core) -> R<()> {
    core.gemini.restart();
    Ok(())
}

#[tauri::command]
pub async fn gemini_refresh_models(core: Core<'_>) -> R<Vec<String>> {
    core.gemini.refresh_models().await
}

#[tauri::command]
pub async fn list_gemini_chats(core: Core<'_>) -> R<Vec<GeminiChatEntry>> {
    core.list_gemini_chats().await.map_err(e)
}

#[tauri::command]
pub async fn import_gemini_chat(core: Core<'_>, chat_id: String, workspace: String) -> R<SessionInfo> {
    core.inner().clone().import_chat(&chat_id, &workspace).await.map_err(e)
}

#[tauri::command]
pub async fn run_selftest(core: Core<'_>) -> R<Vec<SelfTestItem>> {
    let mut items = core.gemini.selftest().await;
    let port = core.mcp_port.load(std::sync::atomic::Ordering::Relaxed);
    items.insert(
        0,
        SelfTestItem {
            name: "MCP 服务".into(),
            ok: port > 0,
            detail: if port > 0 { format!("http://127.0.0.1:{port}/mcp") } else { "未启动".into() },
        },
    );
    let registered = crate::gemini::setup::is_registered(port);
    items.insert(
        1,
        SelfTestItem {
            name: "已注册到 Gemini".into(),
            ok: registered,
            detail: crate::gemini::setup::mcp_config_path().to_string_lossy().into_owned(),
        },
    );
    Ok(items)
}

#[tauri::command]
pub fn open_accessibility_settings() -> R<()> {
    crate::gemini::ax::prompt_trust();
    std::process::Command::new("/usr/bin/open")
        .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility")
        .spawn()
        .map_err(e)?;
    Ok(())
}

#[tauri::command]
pub fn kill_job(core: Core, session_id: String, job_id: String) -> R<()> {
    match core.jobs.get(&job_id) {
        Some(j) if j.sid == session_id => {
            core.jobs.kill(&job_id);
            Ok(())
        }
        _ => Err("找不到这个后台命令".into()),
    }
}

#[tauri::command]
pub fn get_job_output(core: Core, session_id: String, job_id: String) -> R<String> {
    match core.jobs.get(&job_id) {
        Some(j) if j.sid == session_id => Ok(core.jobs.full_output(&job_id).unwrap_or_default()),
        _ => Err("找不到这个后台命令".into()),
    }
}
