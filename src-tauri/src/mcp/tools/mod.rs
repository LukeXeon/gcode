//! GCode MCP tools: definitions (schemas + annotations) and dispatch.

pub mod fs;
pub mod misc;
pub mod search;
pub mod shell;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::host::{Authz, SessionCtx, ToolHost};
use crate::core::paths;
use crate::core::types::{ToolCallView, ToolStatus};

/// Gemini abandons a tools/call after ~20 s; every tool must answer well before that.
pub const CALL_BUDGET: Duration = Duration::from_secs(14);
/// Max characters of text returned to the model in one result.
pub const MAX_RESULT_CHARS: usize = 40_000;

pub struct ToolDef {
    pub name: &'static str,
    pub description: &'static str,
    pub destructive: bool,
    pub schema: Value,
}

fn obj(props: Value, required: &[&str]) -> Value {
    let mut p = props;
    p.as_object_mut().unwrap().insert(
        "sid".into(),
        json!({"type": "string", "description": "GCode 会话 ID，取自用户消息开头的 [GCode sid=...]。"}),
    );
    let mut req: Vec<&str> = vec!["sid"];
    req.extend_from_slice(required);
    json!({"type": "object", "properties": p, "required": req, "additionalProperties": false})
}

pub fn definitions() -> Vec<ToolDef> {
    vec![
        ToolDef {
            name: "context",
            description: "获取当前会话的工作区信息：工作区路径、当前目录、权限模式、git 分支和改动概况、项目说明文件（AGENTS.md / GCODE.md / CLAUDE.md / GEMINI.md）的内容。每个会话第一轮先调用一次。",
            destructive: false,
            schema: obj(json!({}), &[]),
        },
        ToolDef {
            name: "read",
            description: "读取文本文件，按 `行号\\t内容` 的格式返回（行号从 1 开始）。默认最多 2000 行；大文件用 offset/limit 分段读取。也能读取图片（png/jpg/gif/webp）。修改文件前必须先读。",
            destructive: false,
            schema: obj(
                json!({
                    "file_path": {"type": "string", "description": "文件的绝对路径"},
                    "offset": {"type": "integer", "description": "起始行号（从 1 开始），可选"},
                    "limit": {"type": "integer", "description": "读取的行数，可选，默认 2000"}
                }),
                &["file_path"],
            ),
        },
        ToolDef {
            name: "write",
            description: "新建文件或整体覆盖文件内容（会自动创建父目录）。覆盖已有文件前必须先用 read 读过。只修改局部时请用 edit。",
            destructive: true,
            schema: obj(
                json!({
                    "file_path": {"type": "string", "description": "文件的绝对路径"},
                    "content": {"type": "string", "description": "完整的文件内容"}
                }),
                &["file_path", "content"],
            ),
        },
        ToolDef {
            name: "edit",
            description: "在文件中做精确字符串替换。old_string 必须与文件内容逐字一致（包括缩进），并且在文件中唯一；要替换所有出现的位置时设置 replace_all=true。必须先用 read 读过该文件。",
            destructive: true,
            schema: obj(
                json!({
                    "file_path": {"type": "string", "description": "文件的绝对路径"},
                    "old_string": {"type": "string", "description": "要替换的原文"},
                    "new_string": {"type": "string", "description": "替换后的文本（必须与 old_string 不同）"},
                    "replace_all": {"type": "boolean", "description": "是否替换全部出现位置，默认 false"}
                }),
                &["file_path", "old_string", "new_string"],
            ),
        },
        ToolDef {
            name: "multi_edit",
            description: "对同一个文件按顺序做多处精确替换，要么全部成功，要么都不生效。每一处的规则与 edit 相同（后一处在前一处替换后的内容上匹配）。",
            destructive: true,
            schema: obj(
                json!({
                    "file_path": {"type": "string", "description": "文件的绝对路径"},
                    "edits": {
                        "type": "array",
                        "minItems": 1,
                        "items": {
                            "type": "object",
                            "properties": {
                                "old_string": {"type": "string"},
                                "new_string": {"type": "string"},
                                "replace_all": {"type": "boolean"}
                            },
                            "required": ["old_string", "new_string"]
                        }
                    }
                }),
                &["file_path", "edits"],
            ),
        },
        ToolDef {
            name: "glob",
            description: "按 glob 模式查找文件（如 `**/*.rs`、`src/**/*.{ts,tsx}`），遵循 .gitignore，按修改时间从新到旧返回，最多 300 个。",
            destructive: false,
            schema: obj(
                json!({
                    "pattern": {"type": "string", "description": "glob 模式"},
                    "path": {"type": "string", "description": "搜索的根目录（绝对路径），默认是当前目录"}
                }),
                &["pattern"],
            ),
        },
        ToolDef {
            name: "grep",
            description: "用正则表达式搜索文件内容（ripgrep 内核，遵循 .gitignore）。output_mode：files_with_matches（默认，只列文件）、content（列出匹配行，可带上下文）、count（每个文件的匹配数）。",
            destructive: false,
            schema: obj(
                json!({
                    "pattern": {"type": "string", "description": "正则表达式（Rust regex 语法）"},
                    "path": {"type": "string", "description": "搜索的文件或目录（绝对路径），默认是当前目录"},
                    "glob": {"type": "string", "description": "只搜索匹配该 glob 的文件，如 `*.ts`"},
                    "type": {"type": "string", "description": "文件类型过滤，如 rust、js、py、go"},
                    "output_mode": {"type": "string", "enum": ["files_with_matches", "content", "count"]},
                    "case_insensitive": {"type": "boolean"},
                    "context": {"type": "integer", "description": "content 模式下匹配行前后各显示的行数"},
                    "multiline": {"type": "boolean", "description": "允许跨行匹配"},
                    "head_limit": {"type": "integer", "description": "最多返回的条目数，默认 200"}
                }),
                &["pattern"],
            ),
        },
        ToolDef {
            name: "ls",
            description: "列出目录内容（目录在前），遵循 .gitignore。depth 控制层级（默认 1，最大 4）。",
            destructive: false,
            schema: obj(
                json!({
                    "path": {"type": "string", "description": "目录的绝对路径"},
                    "depth": {"type": "integer", "description": "层级，默认 1"},
                    "ignore": {"type": "array", "items": {"type": "string"}, "description": "额外忽略的 glob 模式"}
                }),
                &["path"],
            ),
        },
        ToolDef {
            name: "bash",
            description: "在用户的 zsh 环境里执行命令（非交互、无 stdin），工作目录会在调用之间保持（cd 会生效）。最多等待约 12 秒：命令没结束时返回 job_id，命令继续在后台运行，用 bash_output 继续等待和读取输出，不要重复启动。timeout_seconds 是命令总时长上限（默认 600，最大 7200）。dev server、watch 这类常驻进程设置 run_in_background=true。不要运行需要交互或 sudo 密码的命令。",
            destructive: true,
            schema: obj(
                json!({
                    "command": {"type": "string", "description": "要执行的命令"},
                    "description": {"type": "string", "description": "用一句话说明这条命令做什么"},
                    "timeout_seconds": {"type": "integer"},
                    "run_in_background": {"type": "boolean"}
                }),
                &["command"],
            ),
        },
        ToolDef {
            name: "bash_output",
            description: "读取后台命令自上次读取以来的新输出，并最多再等待 wait_seconds 秒（默认 10，最大 12）直到命令结束。返回命令状态和退出码。",
            destructive: false,
            schema: obj(
                json!({
                    "job_id": {"type": "string"},
                    "wait_seconds": {"type": "number"}
                }),
                &["job_id"],
            ),
        },
        ToolDef {
            name: "bash_kill",
            description: "结束一个由 bash 启动的后台命令（连同它的子进程）。",
            destructive: false,
            schema: obj(json!({"job_id": {"type": "string"}}), &["job_id"]),
        },
        ToolDef {
            name: "todo_write",
            description: "更新本会话的任务计划清单（整体替换）。多步骤任务开始时列出计划，推进时及时把条目标为 in_progress / completed。同一时间只保留一个 in_progress。",
            destructive: false,
            schema: obj(
                json!({
                    "todos": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "content": {"type": "string"},
                                "status": {"type": "string", "enum": ["pending", "in_progress", "completed"]}
                            },
                            "required": ["content", "status"]
                        }
                    }
                }),
                &["todos"],
            ),
        },
    ]
}

pub fn is_destructive(name: &str) -> bool {
    definitions().iter().any(|d| d.name == name && d.destructive)
}

/// Hash of tool names + schemas; changes whenever the tool surface changes.
pub fn fingerprint() -> String {
    let mut s = String::new();
    for d in definitions() {
        s.push_str(d.name);
        s.push_str(d.description);
        s.push_str(&d.schema.to_string());
        s.push(d.destructive as u8 as char);
    }
    // FNV-1a, enough for change detection.
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{:012x}", h & 0xffff_ffff_ffff)
}

/// What a tool returns: text for the model plus fields for the UI card.
#[derive(Default, Debug)]
pub struct Outcome {
    pub text: String,
    pub is_error: bool,
    pub images: Vec<(String, String)>, // (base64, mime)
    pub summary: Option<String>,
    pub output: Option<String>,
    pub diff: Option<String>,
    pub exit_code: Option<i32>,
    pub job_id: Option<String>,
    pub file_path: Option<String>,
    pub background: bool,
}

impl Outcome {
    pub fn ok(text: impl Into<String>) -> Outcome {
        Outcome { text: text.into(), ..Default::default() }
    }
    pub fn err(text: impl Into<String>) -> Outcome {
        Outcome { text: text.into(), is_error: true, ..Default::default() }
    }
}

pub struct ToolEnv {
    pub host: Arc<dyn ToolHost>,
    pub ctx: SessionCtx,
    pub reads: Arc<fs::ReadTracker>,
    pub jobs: Arc<shell::JobManager>,
}

impl ToolEnv {
    pub fn resolve(&self, p: &str) -> PathBuf {
        paths::resolve(p, &self.ctx.cwd)
    }
    pub fn rel(&self, p: &std::path::Path) -> String {
        paths::display_rel(p, &self.ctx.workspace)
    }
}

pub fn arg_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str)
}

pub fn arg_i64(args: &Value, key: &str) -> Option<i64> {
    args.get(key).and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)).or_else(|| v.as_str().and_then(|s| s.parse().ok())))
}

pub fn arg_bool(args: &Value, key: &str) -> Option<bool> {
    args.get(key).and_then(|v| v.as_bool().or_else(|| v.as_str().map(|s| s == "true")))
}

pub fn require_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    arg_str(args, key).ok_or_else(|| format!("缺少必填参数 `{key}`"))
}

/// Truncate keeping the head and tail, on char boundaries.
pub fn truncate_middle(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let head: String = s.chars().take(max * 2 / 3).collect();
    let tail_n = max / 3;
    let total = s.chars().count();
    let tail: String = s.chars().skip(total - tail_n).collect();
    format!("{head}\n\n…（省略 {} 个字符）…\n\n{tail}", total - head.chars().count() - tail_n)
}

fn initial_summary(tool: &str, args: &Value, env: &ToolEnv) -> String {
    let p = |k: &str| arg_str(args, k).map(|s| env.rel(&env.resolve(s))).unwrap_or_default();
    match tool {
        "context" => "获取工作区上下文".into(),
        "read" => format!("读取 {}", p("file_path")),
        "write" => format!("写入 {}", p("file_path")),
        "edit" | "multi_edit" => format!("编辑 {}", p("file_path")),
        "glob" => format!("查找文件 {}", arg_str(args, "pattern").unwrap_or("")),
        "grep" => format!("搜索 {}", arg_str(args, "pattern").unwrap_or("")),
        "ls" => format!("列出 {}", p("path")),
        "bash" => arg_str(args, "description")
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("运行 {}", arg_str(args, "command").unwrap_or("").lines().next().unwrap_or(""))),
        "bash_output" => format!("读取后台命令 {} 的输出", arg_str(args, "job_id").unwrap_or("")),
        "bash_kill" => format!("结束后台命令 {}", arg_str(args, "job_id").unwrap_or("")),
        "todo_write" => "更新计划".into(),
        other => other.to_string(),
    }
}

/// Whether a tool call deserves its own timeline card.
fn shows_in_timeline(tool: &str) -> bool {
    !matches!(tool, "todo_write" | "context")
}

pub async fn dispatch(
    host: Arc<dyn ToolHost>,
    reads: Arc<fs::ReadTracker>,
    jobs: Arc<shell::JobManager>,
    tool: &str,
    args: Value,
) -> Outcome {
    host.mcp_activity();
    if !definitions().iter().any(|d| d.name == tool) {
        return Outcome::err(format!("未知工具 `{tool}`。可用工具：{}", definitions().iter().map(|d| d.name).collect::<Vec<_>>().join(", ")));
    }
    let Some(sid) = arg_str(&args, "sid").map(str::to_string) else {
        return Outcome::err("缺少必填参数 `sid`。请使用用户消息开头 [GCode sid=...] 里的会话 ID 重新调用。");
    };
    let Some(ctx) = host.session(&sid) else {
        return Outcome::err(format!("未知的 sid `{sid}`。请检查用户消息开头 [GCode sid=...] 里的会话 ID。"));
    };

    match host.authorize(&ctx, tool, &args) {
        Authz::Allow => {}
        Authz::Deny(reason) => {
            let mut view = new_view(tool, &args, &ToolEnv { host: host.clone(), ctx: ctx.clone(), reads: reads.clone(), jobs: jobs.clone() });
            view.status = ToolStatus::Denied;
            view.output = Some(reason.clone());
            let id = host.tool_started(&ctx, &view);
            host.tool_updated(&ctx, id, &view);
            return Outcome::err(format!("操作被拒绝：{reason}"));
        }
        Authz::NeedConfirmation(msg) => return Outcome::err(msg),
    }

    let env = ToolEnv { host: host.clone(), ctx: ctx.clone(), reads, jobs };
    let mut view = new_view(tool, &args, &env);
    let item_id = if shows_in_timeline(tool) { host.tool_started(&ctx, &view) } else { None };
    let started = Instant::now();

    let mut outcome = run_tool(&env, tool, &args).await;

    // OpenCode-style overflow spill: if a tool result exceeds MAX_RESULT_CHARS, save the full
    // text to disk so the model can grep/read the exact lines instead of losing them forever.
    if outcome.text.chars().count() > MAX_RESULT_CHARS {
        let spill_note = spill_tool_output(&ctx.sid, tool, &outcome.text);
        outcome.text = truncate_middle(&outcome.text, MAX_RESULT_CHARS);
        if let Some(path) = spill_note {
            outcome.text.push_str(&format!("\n\n（完整输出已保存到 {path}，可用 read/grep 精确定位）"));
        }
    }

    if shows_in_timeline(tool) {
        view.status = if outcome.background {
            ToolStatus::Background
        } else if outcome.is_error {
            ToolStatus::Error
        } else {
            ToolStatus::Done
        };
        if let Some(s) = &outcome.summary {
            view.summary = s.clone();
        }
        view.output = outcome.output.clone().or_else(|| {
            if outcome.is_error || matches!(tool, "glob" | "grep" | "ls" | "bash_output" | "bash_kill") {
                Some(truncate_middle(&outcome.text, 20_000))
            } else {
                None
            }
        });
        view.diff = outcome.diff.clone();
        view.exit_code = outcome.exit_code;
        view.job_id = outcome.job_id.clone();
        if outcome.file_path.is_some() {
            view.file_path = outcome.file_path.clone();
        }
        view.duration_ms = Some(started.elapsed().as_millis() as u64);
        host.tool_updated(&ctx, item_id, &view);
    }
    outcome
}

/// Save oversized tool output to `~/.gcode/tool-outputs/<sid>/<ts>-<tool>.log`.
fn spill_tool_output(sid: &str, tool: &str, full: &str) -> Option<String> {
    let dir = crate::core::settings::tool_outputs_dir().join(sid);
    std::fs::create_dir_all(&dir).ok()?;
    let name = format!("{}-{}-{}.log", crate::core::types::now_ms(), tool, &uuid::Uuid::new_v4().simple().to_string()[..6]);
    let path = dir.join(name);
    std::fs::write(&path, full.as_bytes()).ok()?;
    Some(path.to_string_lossy().into_owned())
}

fn new_view(tool: &str, args: &Value, env: &ToolEnv) -> ToolCallView {
    let mut shown = args.clone();
    if let Some(o) = shown.as_object_mut() {
        o.remove("sid");
    }
    ToolCallView {
        call_id: uuid::Uuid::new_v4().simple().to_string(),
        tool: tool.to_string(),
        args: shown,
        status: ToolStatus::Running,
        summary: initial_summary(tool, args, env),
        output: None,
        diff: None,
        exit_code: None,
        job_id: None,
        file_path: arg_str(args, "file_path").or_else(|| arg_str(args, "path")).map(|p| env.resolve(p).to_string_lossy().into_owned()),
        duration_ms: None,
    }
}

async fn run_tool(env: &ToolEnv, tool: &str, args: &Value) -> Outcome {
    match tool {
        "bash" => shell::bash(env, args).await,
        "bash_output" => shell::bash_output(env, args).await,
        "bash_kill" => shell::bash_kill(env, args).await,
        _ => {
            // File and search tools are blocking; run them off the async workers with a time budget.
            let env2 = ToolEnv { host: env.host.clone(), ctx: env.ctx.clone(), reads: env.reads.clone(), jobs: env.jobs.clone() };
            let tool = tool.to_string();
            let args = args.clone();
            let task = tokio::task::spawn_blocking(move || match tool.as_str() {
                "context" => misc::context(&env2),
                "read" => fs::read(&env2, &args),
                "write" => fs::write(&env2, &args),
                "edit" => fs::edit(&env2, &args),
                "multi_edit" => fs::multi_edit(&env2, &args),
                "ls" => fs::ls(&env2, &args),
                "glob" => search::glob(&env2, &args),
                "grep" => search::grep(&env2, &args),
                "todo_write" => misc::todo_write(&env2, &args),
                _ => Outcome::err("未知工具"),
            });
            match tokio::time::timeout(CALL_BUDGET, task).await {
                Ok(Ok(o)) => o,
                Ok(Err(e)) => Outcome::err(format!("工具执行出错：{e}")),
                Err(_) => Outcome::err("工具执行超时（约 14 秒）。请缩小搜索范围或用更具体的路径/模式后重试。"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn definitions_are_valid() {
        let defs = definitions();
        assert_eq!(defs.len(), 12);
        for d in &defs {
            assert_eq!(d.schema["type"], "object");
            assert!(d.schema["required"].as_array().unwrap().iter().any(|v| v == "sid"));
        }
        assert!(is_destructive("bash"));
        assert!(!is_destructive("read"));
        assert_eq!(fingerprint().len(), 12);
    }

    #[test]
    fn truncation_keeps_ends() {
        let s: String = (0..1000).map(|i| char::from(b'a' + (i % 26) as u8)).collect();
        let t = truncate_middle(&s, 100);
        assert!(t.starts_with("abc"));
        assert!(t.contains("省略"));
    }
}
