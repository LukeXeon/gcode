//! End-to-end test of the MCP endpoint over real HTTP, with a mock host.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use gcode_lib::core::types::{JobInfo, PermissionMode, TodoItem, ToolCallView};
use gcode_lib::mcp::host::{Authz, SessionCtx, ToolHost};
use gcode_lib::mcp::server::{self, McpShared};
use gcode_lib::mcp::tools::{fs::ReadTracker, shell::JobManager};

struct MockHost {
    ws: PathBuf,
    cwd: Mutex<PathBuf>,
    calls: Mutex<Vec<ToolCallView>>,
    mode: PermissionMode,
}

impl ToolHost for MockHost {
    fn session(&self, sid: &str) -> Option<SessionCtx> {
        (sid == "s_test").then(|| SessionCtx {
            sid: sid.into(),
            workspace: self.ws.clone(),
            cwd: self.cwd.lock().clone(),
            mode: self.mode,
            turn_id: Some(1),
        })
    }
    fn set_cwd(&self, _sid: &str, cwd: &Path) {
        *self.cwd.lock() = cwd.to_path_buf();
    }
    fn authorize(&self, _ctx: &SessionCtx, tool: &str, _args: &Value) -> Authz {
        if tool == "bash" && self.mode == PermissionMode::Plan {
            Authz::Deny("plan".into())
        } else {
            Authz::Allow
        }
    }
    fn tool_started(&self, _ctx: &SessionCtx, view: &ToolCallView) -> Option<i64> {
        self.calls.lock().push(view.clone());
        Some(self.calls.lock().len() as i64)
    }
    fn tool_updated(&self, _ctx: &SessionCtx, id: Option<i64>, view: &ToolCallView) {
        if let Some(i) = id {
            self.calls.lock()[(i - 1) as usize] = view.clone();
        }
    }
    fn checkpoint(&self, _ctx: &SessionCtx, _path: &Path) {}
    fn file_changed(&self, _ctx: &SessionCtx, _path: &Path) {}
    fn set_todos(&self, _ctx: &SessionCtx, _todos: Vec<TodoItem>) {}
    fn jobs_changed(&self, _sid: &str, _jobs: Vec<JobInfo>) {}
    fn job_output(&self, _sid: &str, _job_id: &str, _chunk: &str) {}
    fn mcp_activity(&self) {}
}

async fn http(port: u16, path: &str, headers: &[(&str, &str)], body: Option<&Value>) -> (u16, String) {
    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let body_s = body.map(|b| b.to_string()).unwrap_or_default();
    let method = if body.is_some() { "POST" } else { "GET" };
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n");
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    if body.is_some() {
        req.push_str(&format!("Content-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\n", body_s.len()));
    }
    req.push_str("\r\n");
    req.push_str(&body_s);
    s.write_all(req.as_bytes()).await.unwrap();
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).await.unwrap();
    let text = String::from_utf8_lossy(&buf).into_owned();
    let status: u16 = text.split_whitespace().nth(1).unwrap_or("0").parse().unwrap_or(0);
    let body = text.split_once("\r\n\r\n").map(|(_, b)| b.to_string()).unwrap_or_default();
    // Decode chunked transfer encoding if present.
    let body = if text.to_lowercase().contains("transfer-encoding: chunked") {
        let mut out = String::new();
        let mut rest = body.as_str();
        while let Some((len, tail)) = rest.split_once("\r\n") {
            let n = usize::from_str_radix(len.trim(), 16).unwrap_or(0);
            if n == 0 {
                break;
            }
            out.push_str(&tail[..n.min(tail.len())]);
            rest = tail.get(n + 2..).unwrap_or("");
        }
        out
    } else {
        body
    };
    (status, body)
}

fn rpc(id: u32, method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

fn result_text(body: &str) -> (bool, String) {
    let v: Value = serde_json::from_str(body).unwrap_or_else(|e| panic!("bad json {e}: {body}"));
    let r = &v["result"];
    let text = r["content"][0]["text"].as_str().unwrap_or("").to_string();
    (r["isError"].as_bool().unwrap_or(false), text)
}

#[tokio::test(flavor = "multi_thread")]
async fn mcp_end_to_end() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().canonicalize().unwrap();
    let host = Arc::new(MockHost { ws: ws.clone(), cwd: Mutex::new(ws.clone()), calls: Mutex::new(vec![]), mode: PermissionMode::Ask });
    let shared = McpShared::new(host.clone(), Arc::new(ReadTracker::default()), Arc::new(JobManager::default()));
    let srv = server::start(shared, "secret-token".into(), 0).await.unwrap();
    let port = srv.addr.port();
    let auth = ("Authorization", "Bearer secret-token");
    let proto = ("MCP-Protocol-Version", "2025-11-25");

    // Auth and browser protections.
    let (st, _) = http(port, "/mcp", &[], Some(&rpc(1, "initialize", json!({})))).await;
    assert_eq!(st, 401);
    let (st, _) = http(port, "/mcp", &[auth, ("Origin", "https://evil.example")], Some(&rpc(1, "initialize", json!({})))).await;
    assert_eq!(st, 403);

    // Handshake like Gemini does.
    let init = rpc(1, "initialize", json!({"protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": {"name": "gemini-gcode-client", "version": "1.0.0"}}));
    let (st, body) = http(port, "/mcp", &[auth], Some(&init)).await;
    assert_eq!(st, 200, "{body}");
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["result"]["protocolVersion"], "2025-11-25");
    assert_eq!(v["result"]["serverInfo"]["name"], "gcode");

    let (st, _) = http(port, "/mcp", &[auth, proto], Some(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))).await;
    assert!(st == 202 || st == 200, "initialized -> {st}");

    let (st, body) = http(port, "/mcp", &[auth, proto], Some(&rpc(2, "tools/list", json!({})))).await;
    assert_eq!(st, 200, "{body}");
    let v: Value = serde_json::from_str(&body).unwrap();
    let tools = v["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 12);
    let bash = tools.iter().find(|t| t["name"] == "bash").unwrap();
    assert_eq!(bash["annotations"]["destructiveHint"], true);
    let read = tools.iter().find(|t| t["name"] == "read").unwrap();
    assert_eq!(read["annotations"]["readOnlyHint"], true);

    let call = |id: u32, name: &str, args: Value| rpc(id, "tools/call", json!({"name": name, "arguments": args}));
    let f = ws.join("src/main.rs");

    // Unknown sid is rejected with guidance.
    let (_, body) = http(port, "/mcp", &[auth, proto], Some(&call(3, "read", json!({"sid": "nope", "file_path": "/etc/hosts"})))).await;
    let (err, text) = result_text(&body);
    assert!(err && text.contains("未知的 sid"));

    // write → edit requires read first → read → edit.
    let (_, body) = http(port, "/mcp", &[auth, proto], Some(&call(4, "write", json!({"sid": "s_test", "file_path": f, "content": "fn main() {\n    println!(\"hi\");\n}\n"})))).await;
    let (err, text) = result_text(&body);
    assert!(!err, "{text}");
    assert!(f.exists());

    let (_, body) = http(port, "/mcp", &[auth, proto], Some(&call(5, "edit", json!({"sid": "s_test", "file_path": f, "old_string": "hi", "new_string": "hello"})))).await;
    let (err, _) = result_text(&body);
    assert!(!err, "write records a read, so edit right after write is allowed");

    // Simulate an external change: edit must now demand a fresh read.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    std::fs::write(&f, "fn main() {\n    println!(\"hello\");\n    // touched\n}\n").unwrap();
    let (_, body) = http(port, "/mcp", &[auth, proto], Some(&call(6, "edit", json!({"sid": "s_test", "file_path": f, "old_string": "hello", "new_string": "world"})))).await;
    let (err, text) = result_text(&body);
    assert!(err && text.contains("重新 read"), "{text}");

    let (_, body) = http(port, "/mcp", &[auth, proto], Some(&call(7, "read", json!({"sid": "s_test", "file_path": f})))).await;
    let (err, text) = result_text(&body);
    assert!(!err && text.contains("     2\t    println!(\"hello\");"), "{text}");

    let (_, body) = http(port, "/mcp", &[auth, proto], Some(&call(8, "edit", json!({"sid": "s_test", "file_path": f, "old_string": "hello", "new_string": "world"})))).await;
    let (err, text) = result_text(&body);
    assert!(!err, "{text}");
    assert!(std::fs::read_to_string(&f).unwrap().contains("world"));

    // grep and glob.
    let (_, body) = http(port, "/mcp", &[auth, proto], Some(&call(9, "grep", json!({"sid": "s_test", "pattern": "world", "output_mode": "content"})))).await;
    let (_, text) = result_text(&body);
    assert!(text.contains("main.rs:2:"), "{text}");
    let (_, body) = http(port, "/mcp", &[auth, proto], Some(&call(10, "glob", json!({"sid": "s_test", "pattern": "*.rs"})))).await;
    let (_, text) = result_text(&body);
    assert!(text.contains("src/main.rs"), "{text}");

    // bash: output, exit code, cwd persistence.
    let (_, body) = http(port, "/mcp", &[auth, proto], Some(&call(11, "bash", json!({"sid": "s_test", "command": "cd src && echo hi-from-$GCODE && pwd"})))).await;
    let (err, text) = result_text(&body);
    assert!(!err && text.contains("退出码：0") && text.contains("hi-from-1"), "{text}");
    assert!(host.cwd.lock().ends_with("src"));
    let (_, body) = http(port, "/mcp", &[auth, proto], Some(&call(12, "bash", json!({"sid": "s_test", "command": "exit 3"})))).await;
    let (err, text) = result_text(&body);
    assert!(err && text.contains("退出码：3"), "{text}");

    // Long command: returns a job id within the budget, bash_output continues the wait.
    let started = std::time::Instant::now();
    let (_, body) = http(port, "/mcp", &[auth, proto], Some(&call(13, "bash", json!({"sid": "s_test", "command": "echo start; sleep 14; echo end"})))).await;
    assert!(started.elapsed().as_secs() < 15);
    let (_, text) = result_text(&body);
    assert!(text.contains("job_id=j3") && text.contains("start"), "{text}");
    let (_, body) = http(port, "/mcp", &[auth, proto], Some(&call(14, "bash_output", json!({"sid": "s_test", "job_id": "j3", "wait_seconds": 12})))).await;
    let (_, text) = result_text(&body);
    assert!(text.contains("end") && text.contains("退出码：0"), "{text}");

    let calls = host.calls.lock();
    assert!(calls.iter().any(|c| c.tool == "edit" && c.diff.as_deref().unwrap_or("").contains("+    println!(\"world\");")));
    srv.cancel.cancel();
}
