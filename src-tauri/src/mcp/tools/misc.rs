//! `context` and `todo_write`.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::{Outcome, ToolEnv};
use crate::core::types::{TodoItem, TodoStatus};

const INSTRUCTION_FILES: &[&str] = &["AGENTS.md", "GCODE.md", "CLAUDE.md", "GEMINI.md", ".cursorrules"];

/// Run a short command with a hard time limit; returns trimmed stdout on success.
fn quick(cmd: &str, args: &[&str], cwd: &Path) -> Option<String> {
    let mut child = Command::new(cmd)
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .env("GIT_TERMINAL_PROMPT", "0")
        .spawn()
        .ok()?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(st)) if st.success() => break,
            Ok(Some(_)) => return None,
            Ok(None) if started.elapsed() < Duration::from_secs(3) => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                return None;
            }
        }
    }
    let mut out = String::new();
    use std::io::Read;
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    Some(out.trim_end().to_string())
}

pub fn context(env: &ToolEnv) -> Outcome {
    let ws = &env.ctx.workspace;
    let mut out = String::new();
    out.push_str(&format!("工作区：{}\n", ws.display()));
    out.push_str(&format!("当前目录：{}\n", env.ctx.cwd.display()));
    out.push_str(&format!("权限模式：{}（{}）\n", env.ctx.mode.as_str(), env.ctx.mode.label_zh()));
    out.push_str(&format!("日期：{}\n", chrono::Local::now().format("%Y-%m-%d %H:%M %Z")));
    let os = quick("sw_vers", &["-productVersion"], ws).unwrap_or_default();
    out.push_str(&format!("系统：macOS {os}（{}），shell：zsh\n", std::env::consts::ARCH));

    if let Some(branch) = quick("git", &["rev-parse", "--abbrev-ref", "HEAD"], ws) {
        out.push_str(&format!("\n## git\n分支：{branch}\n"));
        if let Some(status) = quick("git", &["status", "--porcelain=v1", "--untracked-files=normal"], ws) {
            let lines: Vec<&str> = status.lines().collect();
            if lines.is_empty() {
                out.push_str("工作区干净。\n");
            } else {
                out.push_str(&format!("未提交的改动（{} 项）：\n", lines.len()));
                for l in lines.iter().take(40) {
                    out.push_str(&format!("  {l}\n"));
                }
                if lines.len() > 40 {
                    out.push_str("  …\n");
                }
            }
        }
        if let Some(log) = quick("git", &["log", "--oneline", "-8"], ws) {
            out.push_str("最近提交：\n");
            for l in log.lines() {
                out.push_str(&format!("  {l}\n"));
            }
        }
    } else {
        out.push_str("\n（工作区不是 git 仓库）\n");
    }

    out.push_str("\n## 顶层目录\n");
    if let Ok(rd) = std::fs::read_dir(ws) {
        let mut names: Vec<(bool, String)> = rd
            .flatten()
            .map(|e| (e.file_type().map(|t| t.is_dir()).unwrap_or(false), e.file_name().to_string_lossy().into_owned()))
            .filter(|(_, n)| n != ".git" && n != ".DS_Store")
            .collect();
        names.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        for (is_dir, n) in names.iter().take(80) {
            out.push_str(&format!("  {n}{}\n", if *is_dir { "/" } else { "" }));
        }
        if names.len() > 80 {
            out.push_str(&format!("  …（共 {} 项）\n", names.len()));
        }
    }

    // Auto-detect project scripts & stack so the model doesn't burn a turn inspecting package.json/Cargo.toml.
    let mut stack_notes = Vec::new();
    if let Ok(raw) = std::fs::read_to_string(ws.join("package.json")) {
        if let Ok(v) = serde_json::from_str::<Value>(&raw) {
            if let Some(scripts) = v.get("scripts").and_then(Value::as_object) {
                let mut pairs: Vec<String> = scripts
                    .iter()
                    .take(12)
                    .filter_map(|(k, val)| val.as_str().map(|cmd| format!("    {k}: {cmd}")))
                    .collect();
                pairs.sort();
                if !pairs.is_empty() {
                    stack_notes.push(format!("package.json scripts:\n{}", pairs.join("\n")));
                }
            }
        }
    }
    for (marker, label) in [
        ("Cargo.toml", "Rust (Cargo.toml)"),
        ("src-tauri/Cargo.toml", "Tauri / Rust (src-tauri/Cargo.toml)"),
        ("pyproject.toml", "Python (pyproject.toml)"),
        ("go.mod", "Go (go.mod)"),
        ("Makefile", "Makefile"),
    ] {
        if ws.join(marker).exists() {
            stack_notes.push(label.to_string());
        }
    }
    if !stack_notes.is_empty() {
        out.push_str("\n## 项目技术栈与常用脚本\n");
        for note in stack_notes {
            out.push_str(&format!("  {note}\n"));
        }
    }

    let mut found = false;
    for name in INSTRUCTION_FILES {
        let p = ws.join(name);
        if let Ok(text) = std::fs::read_to_string(&p) {
            if !found {
                out.push_str("\n## 项目说明（请遵守）\n");
                found = true;
            }
            let t: String = text.chars().take(12_000).collect();
            out.push_str(&format!("\n### {name}\n{t}\n"));
            if text.chars().count() > 12_000 {
                out.push_str("…（内容过长已截断，需要时用 read 读取全文）\n");
            }
        }
    }
    // Check 1-level subdirectories for nested AGENTS.md / CLAUDE.md files.
    let mut nested = Vec::new();
    if let Ok(rd) = std::fs::read_dir(ws) {
        for entry in rd.flatten() {
            if !entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                continue;
            }
            let dname = entry.file_name().to_string_lossy().into_owned();
            if matches!(dname.as_str(), ".git" | "node_modules" | "target" | "dist" | ".next") {
                continue;
            }
            for name in ["AGENTS.md", "CLAUDE.md"] {
                let p = entry.path().join(name);
                if p.is_file() {
                    nested.push(format!("{dname}/{name}"));
                }
            }
        }
    }
    if !nested.is_empty() {
        nested.sort();
        out.push_str("\n## 子目录说明文件（修改对应目录前请 read）\n");
        for n in nested {
            out.push_str(&format!("  {n}\n"));
        }
    }
    let mut o = Outcome::ok(out);
    o.summary = Some("获取工作区上下文".into());
    o
}

pub fn todo_write(env: &ToolEnv, args: &Value) -> Outcome {
    let raw = match args.get("todos") {
        Some(Value::Array(a)) => a.clone(),
        Some(Value::String(s)) => match serde_json::from_str::<Value>(s) {
            Ok(Value::Array(a)) => a,
            _ => return Outcome::err("todos 必须是数组。"),
        },
        _ => return Outcome::err("todos 必须是数组。"),
    };
    let mut todos = Vec::new();
    for t in raw {
        let Some(content) = t.get("content").and_then(Value::as_str) else { continue };
        let status = match t.get("status").and_then(Value::as_str) {
            Some("in_progress") | Some("inProgress") => TodoStatus::InProgress,
            Some("completed") | Some("done") => TodoStatus::Completed,
            _ => TodoStatus::Pending,
        };
        todos.push(TodoItem { content: content.to_string(), status });
    }
    let done = todos.iter().filter(|t| t.status == TodoStatus::Completed).count();
    let total = todos.len();
    let mut text = format!("计划已更新（{done}/{total} 完成）：\n");
    for t in &todos {
        let mark = match t.status {
            TodoStatus::Completed => "[x]",
            TodoStatus::InProgress => "[>]",
            TodoStatus::Pending => "[ ]",
        };
        text.push_str(&format!("{mark} {}\n", t.content));
    }
    env.host.set_todos(&env.ctx, todos);
    Outcome::ok(text)
}
