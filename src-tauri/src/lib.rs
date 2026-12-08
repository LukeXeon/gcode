pub mod app;
pub mod core;
pub mod gemini;
pub mod mcp;

use std::sync::atomic::Ordering;
use std::sync::Arc;

use serde_json::Value;
use tauri::{Emitter as _, Manager};
use tauri_plugin_notification::NotificationExt;

use app::core::{AppCore, Emitter};
use core::db::Db;
use core::settings;
use gemini::worker::GeminiHandle;
use mcp::server::{self as mcp_server, McpShared};
use mcp::tools::{fs::ReadTracker, shell::JobManager};

struct TauriEmitter {
    app: tauri::AppHandle,
}

impl Emitter for TauriEmitter {
    fn emit(&self, event: &str, payload: Value) {
        let _ = self.app.emit(event, payload);
    }

    fn notify(&self, title: &str, body: &str) {
        let _ = self.app.notification().builder().title(title).body(body).show();
    }

    fn window_focused(&self) -> bool {
        self.app
            .get_webview_window("main")
            .and_then(|w| w.is_focused().ok())
            .unwrap_or(false)
    }
}

/// Bridges the MCP server (created before AppCore) to the core once it exists.
struct LateHost(once_cell::sync::OnceCell<Arc<AppCore>>);

impl LateHost {
    fn core(&self) -> &Arc<AppCore> {
        self.0.get().expect("core not initialised")
    }
}

impl mcp::host::ToolHost for LateHost {
    fn session(&self, sid: &str) -> Option<mcp::host::SessionCtx> {
        self.0.get()?.session(sid)
    }
    fn set_cwd(&self, sid: &str, cwd: &std::path::Path) {
        self.core().set_cwd(sid, cwd)
    }
    fn authorize(&self, ctx: &mcp::host::SessionCtx, tool: &str, args: &Value) -> mcp::host::Authz {
        self.core().authorize(ctx, tool, args)
    }
    fn tool_started(&self, ctx: &mcp::host::SessionCtx, view: &core::types::ToolCallView) -> Option<i64> {
        self.core().tool_started(ctx, view)
    }
    fn tool_updated(&self, ctx: &mcp::host::SessionCtx, id: Option<i64>, view: &core::types::ToolCallView) {
        self.core().tool_updated(ctx, id, view)
    }
    fn checkpoint(&self, ctx: &mcp::host::SessionCtx, path: &std::path::Path) {
        self.core().checkpoint(ctx, path)
    }
    fn file_changed(&self, ctx: &mcp::host::SessionCtx, path: &std::path::Path) {
        self.core().file_changed(ctx, path)
    }
    fn set_todos(&self, ctx: &mcp::host::SessionCtx, todos: Vec<core::types::TodoItem>) {
        self.core().set_todos(ctx, todos)
    }
    fn jobs_changed(&self, sid: &str, jobs: Vec<core::types::JobInfo>) {
        if let Some(c) = self.0.get() {
            c.jobs_changed(sid, jobs)
        }
    }
    fn job_output(&self, sid: &str, job_id: &str, chunk: &str) {
        if let Some(c) = self.0.get() {
            c.job_output(sid, job_id, chunk)
        }
    }
    fn mcp_activity(&self) {
        if let Some(c) = self.0.get() {
            mcp::host::ToolHost::mcp_activity(c.as_ref())
        }
    }
}

fn init(app: &tauri::AppHandle) -> anyhow::Result<Arc<AppCore>> {
    std::fs::create_dir_all(settings::gcode_dir())?;
    let mut s = settings::load_settings();
    let db = Db::open(&settings::db_path())?;
    let token = settings::load_or_create_token()?;

    let jobs = Arc::new(JobManager::default());
    jobs.warm_up();
    let reads = Arc::new(ReadTracker::default());
    let late = Arc::new(LateHost(once_cell::sync::OnceCell::new()));
    let shared = McpShared::new(late.clone(), reads.clone(), jobs.clone());
    let server = tauri::async_runtime::block_on(mcp_server::start(shared, token.clone(), s.mcp_port))?;
    let port = server.addr.port();
    if port != s.mcp_port {
        log::warn!("MCP port {} busy, using {}", s.mcp_port, port);
        s.mcp_port = port;
        let _ = settings::save_settings(&s);
    }

    let description = core::prompt::server_description(&mcp::tools::fingerprint());
    let changed = gemini::setup::ensure_registered(port, &token, &description)?;
    log::info!("mcp_config.json {}", if changed { "updated" } else { "unchanged" });

    let (gemini, mut events) = GeminiHandle::spawn(changed, s.keep_gemini_hidden);
    let emitter = Arc::new(TauriEmitter { app: app.clone() });
    let core = AppCore::new(db, s, gemini, jobs, reads, emitter);
    core.mcp_port.store(port, Ordering::Relaxed);
    let _ = late.0.set(core.clone());

    let pump = core.clone();
    tauri::async_runtime::spawn(async move {
        while let Some(ev) = events.recv().await {
            pump.on_driver_event(ev);
        }
    });
    core.recover();
    // Keep the server alive for the life of the app.
    std::mem::forget(server);
    Ok(core)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
            }
        }))
        .plugin(
            tauri_plugin_log::Builder::new()
                .level(log::LevelFilter::Info)
                .level_for("tao", log::LevelFilter::Warn)
                .level_for("rmcp", log::LevelFilter::Warn)
                .target(tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::Folder {
                    path: settings::logs_dir(),
                    file_name: Some("gcode".into()),
                }))
                .target(tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::Stdout))
                .max_file_size(5_000_000)
                .build(),
        )
        .plugin(tauri_plugin_window_state::Builder::default().build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let core = init(app.handle()).map_err(|e| {
                log::error!("GCode 初始化失败: {e:#}");
                e
            })?;
            app.manage(core);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            app::commands::get_bootstrap,
            app::commands::list_sessions,
            app::commands::create_session,
            app::commands::update_session,
            app::commands::delete_session,
            app::commands::get_timeline,
            app::commands::send_message,
            app::commands::cancel_queued_turn,
            app::commands::read_attachment_data_url,
            app::commands::stop_turn,
            app::commands::respond_approval,
            app::commands::rewind,
            app::commands::revert_file,
            app::commands::get_file_diff,
            app::commands::search_files,
            app::commands::get_git_status,
            app::commands::get_git_diff,
            app::commands::git_stage_file,
            app::commands::git_unstage_file,
            app::commands::git_discard_file,
            app::commands::git_commit_staged,
            app::commands::run_shell_command,
            app::commands::get_settings,
            app::commands::update_settings,
            app::commands::gemini_show_window,
            app::commands::gemini_restart,
            app::commands::gemini_refresh_models,
            app::commands::list_gemini_chats,
            app::commands::import_gemini_chat,
            app::commands::run_selftest,
            app::commands::open_accessibility_settings,
            app::commands::kill_job,
            app::commands::get_job_output,
        ])
        .build(tauri::generate_context!())
        .expect("error while building GCode")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                if let Some(core) = app.try_state::<Arc<AppCore>>() {
                    core.shutdown();
                }
            }
        });
}
