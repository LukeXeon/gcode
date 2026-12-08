//! Developer CLI for the Gemini driver.
//!
//!   gcode-probe tree                 dump the main window AX tree
//!   gcode-probe pane                 parsed chat pane controls
//!   gcode-probe sidebar              sidebar conversations with badges
//!   gcode-probe transcript [n]       parse the last n transcript rows
//!   gcode-probe models               list task-mode models
//!   gcode-probe open <chat_id>       open a conversation
//!   gcode-probe send <text> [model]  start a task and follow it until it finishes
//!   gcode-probe selftest             run the driver self-test

use std::time::{Duration, Instant};

use gcode_lib::gemini::driver::Driver;
use gcode_lib::gemini::ui::Row;
use gcode_lib::gemini::worker::{Event, GeminiHandle};

fn driver() -> Driver {
    let mut d = Driver::new();
    if !d.attach() {
        eprintln!("Gemini 没有运行");
        std::process::exit(1);
    }
    d.load_selectors().expect("load selectors");
    d
}

fn print_rows(rows: &[Row]) {
    for r in rows {
        match r {
            Row::User(t) => println!("USER: {}", t.chars().take(160).collect::<String>().replace('\n', "⏎")),
            Row::Assistant(a) => {
                println!(
                    "ASSISTANT finished={} waiting={} stopped={} summary={:?} heading={:?}",
                    a.finished, a.waiting_input, a.stopped, a.summary, a.heading
                );
                for s in &a.steps {
                    println!("   step: {s}");
                }
                if let Some(c) = &a.card {
                    println!("   CARD title={:?} tool={:?} buttons={:?}", c.title, c.tool_display, c.buttons);
                    println!("   details: {}", c.details.replace('\n', "⏎"));
                }
                if let Some(m) = &a.markdown {
                    println!("   md: {}", m.chars().take(400).collect::<String>().replace('\n', "⏎"));
                }
            }
        }
    }
}

struct StderrLog;

impl log::Log for StderrLog {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() <= log::Level::Info && m.target().starts_with("gcode")
    }
    fn log(&self, r: &log::Record) {
        if self.enabled(r.metadata()) {
            eprintln!("{} [{}] {}", chrono::Local::now().format("%H:%M:%S%.3f"), r.target(), r.args());
        }
    }
    fn flush(&self) {}
}

#[tokio::main]
async fn main() {
    let _ = log::set_logger(&StderrLog).map(|()| log::set_max_level(log::LevelFilter::Info));
    let args: Vec<String> = std::env::args().collect();
    let cmd = args.get(1).map(String::as_str).unwrap_or("pane");
    match cmd {
        "tree" => {
            let d = driver();
            let w = d.main_window().expect("no window");
            let mut budget = 5000;
            print!("{}", w.tree(60, &mut budget, &|_| false).dump());
        }
        "pane" => {
            let d = driver();
            let p = d.pane().expect("pane");
            println!("lang={}", d.sel().unwrap().lang());
            println!("input={} value={:?}", p.input.is_some(), p.input_value);
            println!("send={:?} stop={}", p.send.as_ref().map(|s| s.1), p.stop.is_some());
            println!("mode_task={:?} mode_ask={:?}", p.mode_task.as_ref().map(|m| m.1), p.mode_ask.as_ref().map(|m| m.1));
            println!("model={:?}", p.model.as_ref().map(|m| m.1.clone()));
            println!("transcript={} login={} quota_low={} quota_exhausted={}", p.transcript_table.is_some(), p.login_needed, p.quota_low, p.quota_exhausted);
            println!("window={:?}", d.window_title());
        }
        "sidebar" => {
            let d = driver();
            for e in d.sidebar() {
                println!("{} {:<40} {:?}{}", e.chat_id, e.title, e.badge, if e.selected { " SELECTED" } else { "" });
            }
        }
        "transcript" => {
            let d = driver();
            let n = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(8);
            print_rows(&d.transcript(n).expect("transcript"));
        }
        "models" => {
            let d = driver();
            d.press_new_chat().expect("new chat");
            d.ensure_task_mode().expect("task mode");
            println!("{:?}", d.list_models().expect("models"));
        }
        "open" => {
            let d = driver();
            d.open_chat(&args[2]).expect("open");
            println!("opened; selected={:?}", d.selected_chat());
        }
        "delete" => {
            let d = driver();
            d.delete_chat(&args[2]).expect("delete");
            println!("deleted");
        }
        "send" => {
            let text = args.get(2).cloned().expect("text");
            let model = args.get(3).cloned();
            let (h, mut rx) = GeminiHandle::spawn(false, true);
            // Wait for Ready.
            let started = Instant::now();
            loop {
                match tokio::time::timeout(Duration::from_secs(60), rx.recv()).await {
                    Ok(Some(Event::Status(s))) => {
                        println!("status: {:?} {:?} models={:?}", s.phase, s.message, s.models);
                        if s.phase == gcode_lib::core::types::DriverPhase::Ready {
                            break;
                        }
                    }
                    Ok(Some(_)) => {}
                    _ => {
                        eprintln!("driver did not become ready");
                        return;
                    }
                }
            }
            println!("ready after {:?}", started.elapsed());
            let chat = h.send_turn(1, None, text, vec![], model).await;
            println!("send_turn -> {chat:?}");
            let Ok(chat) = chat else { return };
            let deadline = Instant::now() + Duration::from_secs(600);
            while Instant::now() < deadline {
                match tokio::time::timeout(Duration::from_secs(30), rx.recv()).await {
                    Ok(Some(Event::Observation { running, user_seen, row, .. })) => {
                        println!("obs running={running} user_seen={user_seen}");
                        if let Some(r) = &row {
                            print_rows(&[Row::Assistant(r.clone())]);
                            if let Some(c) = &r.card {
                                let allow = c.buttons.last().map(|b| b.id.clone()).unwrap_or_default();
                                println!(">>> auto-allow card via {allow}");
                                println!("press -> {:?}", h.press_card(&chat, &c.key(), &allow).await);
                            }
                            if r.finished && !running {
                                println!("=== finished");
                                break;
                            }
                        }
                    }
                    Ok(Some(Event::Sidebar { title, badge, .. })) => println!("sidebar: {title} {badge:?}"),
                    Ok(Some(Event::Status(s))) => println!("status: {:?} {:?}", s.phase, s.message),
                    Ok(None) => break,
                    Err(_) => println!("(no events in 30s)"),
                }
            }
            h.unwatch(&chat);
        }
        "e2e" => e2e(&args[2..]).await,
        "debugrows" => debug_rows(&driver(), args.get(2).and_then(|s| s.parse().ok()).unwrap_or(3)),
        "selftest" => {
            let (h, mut rx) = GeminiHandle::spawn(false, true);
            loop {
                if let Ok(Some(Event::Status(s))) = tokio::time::timeout(Duration::from_secs(60), rx.recv()).await {
                    if s.phase == gcode_lib::core::types::DriverPhase::Ready {
                        break;
                    }
                    println!("status: {:?} {:?}", s.phase, s.message);
                } else {
                    break;
                }
            }
            for item in h.selftest().await {
                println!("[{}] {} {}", if item.ok { "OK" } else { "FAIL" }, item.name, item.detail);
            }
        }
        other => eprintln!("unknown command {other}"),
    }
}

#[allow(dead_code)]
fn debug_rows(d: &Driver, n: usize) {
    let pane = d.pane().unwrap();
    let table = pane.transcript_table.unwrap();
    let rows: Vec<_> = table.children().into_iter().filter(|r| r.str_attr("AXRole").as_deref() == Some("AXRow")).collect();
    for r in rows.iter().rev().take(n) {
        let mut b = 600;
        let t = r.tree(18, &mut b, &|_| false);
        println!("ROW kids={} role={}", t.kids.len(), t.node.role);
        for c in &t.kids {
            println!("  {} {} kids={}", c.node.role, c.node.subrole, c.kids.len());
            for h in &c.kids {
                println!("    {} {} kids={}", h.node.role, h.node.subrole, h.kids.len());
                for k in &h.kids {
                    println!("      {} id={} d={:.40}", k.node.role, k.node.id, k.node.desc);
                }
            }
        }
    }
}

struct PrintEmitter {
    tx: std::sync::mpsc::Sender<(String, serde_json::Value)>,
}

impl gcode_lib::app::core::Emitter for PrintEmitter {
    fn emit(&self, event: &str, payload: serde_json::Value) {
        let _ = self.tx.send((event.to_string(), payload));
    }
    fn notify(&self, title: &str, body: &str) {
        println!("[notify] {title}: {body}");
    }
    fn window_focused(&self) -> bool {
        true
    }
}

/// Full backend run against the real Gemini: `gcode-probe e2e <ask|bypass> <prompt>`.
async fn e2e(args: &[String]) {
    use gcode_lib::app::core::AppCore;
    use gcode_lib::core::types::{ApprovalDecision, DriverPhase, PermissionMode, Settings, TurnStatus};
    use gcode_lib::mcp::server::{self as srv, McpShared};
    use gcode_lib::mcp::tools::{fs::ReadTracker, shell::JobManager};
    use std::sync::Arc;

    let mode = match args.first().map(String::as_str) {
        Some("ask") => PermissionMode::Ask,
        Some("accept") => PermissionMode::AcceptEdits,
        Some("plan") => PermissionMode::Plan,
        _ => PermissionMode::Bypass,
    };
    let prompt = args.get(1).cloned().unwrap_or_else(|| "在工作区里新建 hello.txt，内容是 hello from gcode；然后修改 src/lib.rs 里的 add 函数让它返回 a + b + 0；最后运行 cat hello.txt 和 wc -l src/lib.rs。".into());
    let ws = std::env::temp_dir().join(format!("gcode-e2e-{}", std::process::id()));
    std::fs::create_dir_all(ws.join("src")).unwrap();
    std::fs::write(ws.join("src/lib.rs"), "pub fn add(a: i32, b: i32) -> i32 {\n    a + b\n}\n").unwrap();
    std::fs::write(ws.join("AGENTS.md"), "这是 GCode 的端到端测试工作区。回答用简体中文，尽量简短。\n").unwrap();
    println!("workspace: {}", ws.display());

    let jobs = Arc::new(JobManager::default());
    jobs.warm_up();
    let reads = Arc::new(ReadTracker::default());
    let late: Arc<LateHost> = Arc::new(LateHost(once_cell::sync::OnceCell::new()));
    let shared = McpShared::new(late.clone(), reads.clone(), jobs.clone());
    let token = gcode_lib::core::settings::load_or_create_token().unwrap();
    let server = srv::start(shared, token.clone(), 47831).await.unwrap();
    let port = server.addr.port();
    let desc = gcode_lib::core::prompt::server_description(&gcode_lib::mcp::tools::fingerprint());
    let changed = gcode_lib::gemini::setup::ensure_registered(port, &token, &desc).unwrap();
    println!("mcp on {port}, config changed={changed}");
    let (gemini, mut events) = GeminiHandle::spawn(changed, true);
    let (etx, erx) = std::sync::mpsc::channel();
    let db = gcode_lib::core::db::Db::open_in_memory().unwrap();
    let core = AppCore::new(db, Settings::default(), gemini, jobs, reads, Arc::new(PrintEmitter { tx: etx }));
    core.mcp_port.store(port, std::sync::atomic::Ordering::Relaxed);
    let _ = late.0.set(core.clone());
    let pump = core.clone();
    let (ready_tx, mut ready_rx) = tokio::sync::watch::channel(false);
    tokio::spawn(async move {
        while let Some(ev) = events.recv().await {
            if let Event::Status(s) = &ev {
                println!("[gemini] {:?} {:?}", s.phase, s.message);
                if s.phase == DriverPhase::Ready {
                    let _ = ready_tx.send(true);
                }
            }
            pump.on_driver_event(ev);
        }
    });
    let _ = tokio::time::timeout(Duration::from_secs(120), ready_rx.wait_for(|r| *r)).await;
    let session = core.create_session(&ws.to_string_lossy(), Some("e2e".into()), Some(mode), None).unwrap();
    let turn = core.send_message(&session.id, &prompt, vec![]).unwrap();
    println!("turn {} sent (mode {:?})", turn.id, mode);
    let started = Instant::now();
    loop {
        while let Ok((ev, payload)) = erx.try_recv() {
            if ev == "gcode://item-upserted" {
                let d = &payload["data"];
                match d["type"].as_str().unwrap_or("") {
                    "toolCall" => println!("  tool {:<10} {:<10} {}", d["tool"].as_str().unwrap_or(""), d["status"].as_str().unwrap_or(""), d["summary"].as_str().unwrap_or("")),
                    "approval" => {
                        println!("  approval tool={} title={} cmd={} file={} state={}", d["tool"], d["title"], d["command"], d["filePath"], d["state"]);
                        if d["state"] == "pending" {
                            println!("    details: {}", d["details"].as_str().unwrap_or("").replace('\n', "⏎").chars().take(200).collect::<String>());
                        }
                        if d["state"] == "pending" {
                            let id = d["approvalId"].as_str().unwrap().to_string();
                            println!("  >>> simulating user: allow");
                            if let Err(e) = core.respond_approval(&id, ApprovalDecision::Allow, None, None) {
                                println!("  respond failed: {e}");
                            }
                        }
                    }
                    "assistantMessage" => {
                        if d["partial"] == false {
                            println!("  answer: {}", d["markdown"].as_str().unwrap_or("").replace('\n', "⏎").chars().take(300).collect::<String>());
                        }
                    }
                    "progress" => {}
                    "notice" => println!("  notice: {}", d["text"]),
                    _ => {}
                }
            } else if ev == "gcode://turn-updated" {
                println!("  turn -> {}", payload["status"]);
            }
        }
        let t = core.db.get_turn(turn.id).unwrap().unwrap();
        if !t.status.is_active() {
            println!("=== turn finished: {:?} after {:?}", t.status, started.elapsed());
            if t.status != TurnStatus::Done {
                println!("error: {:?}", t.error);
            }
            break;
        }
        if started.elapsed() > Duration::from_secs(900) {
            println!("=== timeout");
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    for f in ["hello.txt", "src/lib.rs"] {
        println!("--- {f}:\n{}", std::fs::read_to_string(ws.join(f)).unwrap_or_else(|_| "(missing)".into()));
    }
    let cps = core.db.list_checkpoints(&session.id).unwrap();
    println!("checkpoints: {}", cps.len());
    core.gemini.unwatch(session.gemini_chat_id.as_deref().unwrap_or(""));
}

struct LateHost(once_cell::sync::OnceCell<std::sync::Arc<gcode_lib::app::core::AppCore>>);

impl gcode_lib::mcp::host::ToolHost for LateHost {
    fn session(&self, sid: &str) -> Option<gcode_lib::mcp::host::SessionCtx> {
        self.0.get()?.session(sid)
    }
    fn set_cwd(&self, sid: &str, cwd: &std::path::Path) {
        self.0.get().unwrap().set_cwd(sid, cwd)
    }
    fn authorize(&self, c: &gcode_lib::mcp::host::SessionCtx, t: &str, a: &serde_json::Value) -> gcode_lib::mcp::host::Authz {
        self.0.get().unwrap().authorize(c, t, a)
    }
    fn tool_started(&self, c: &gcode_lib::mcp::host::SessionCtx, v: &gcode_lib::core::types::ToolCallView) -> Option<i64> {
        self.0.get().unwrap().tool_started(c, v)
    }
    fn tool_updated(&self, c: &gcode_lib::mcp::host::SessionCtx, id: Option<i64>, v: &gcode_lib::core::types::ToolCallView) {
        self.0.get().unwrap().tool_updated(c, id, v)
    }
    fn checkpoint(&self, c: &gcode_lib::mcp::host::SessionCtx, p: &std::path::Path) {
        self.0.get().unwrap().checkpoint(c, p)
    }
    fn file_changed(&self, c: &gcode_lib::mcp::host::SessionCtx, p: &std::path::Path) {
        self.0.get().unwrap().file_changed(c, p)
    }
    fn set_todos(&self, c: &gcode_lib::mcp::host::SessionCtx, t: Vec<gcode_lib::core::types::TodoItem>) {
        self.0.get().unwrap().set_todos(c, t)
    }
    fn jobs_changed(&self, sid: &str, j: Vec<gcode_lib::core::types::JobInfo>) {
        if let Some(c) = self.0.get() {
            c.jobs_changed(sid, j)
        }
    }
    fn job_output(&self, sid: &str, id: &str, ch: &str) {
        if let Some(c) = self.0.get() {
            c.job_output(sid, id, ch)
        }
    }
    fn mcp_activity(&self) {
        if let Some(c) = self.0.get() {
            gcode_lib::mcp::host::ToolHost::mcp_activity(c.as_ref())
        }
    }
}
