//! Search tools built on the ripgrep crates: glob and grep.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use globset::GlobBuilder;
use grep_regex::RegexMatcherBuilder;
use grep_searcher::{BinaryDetection, Searcher, SearcherBuilder, Sink, SinkContext, SinkContextKind, SinkMatch};
use serde_json::Value;

use super::{arg_bool, arg_i64, arg_str, require_str, Outcome, ToolEnv, MAX_RESULT_CHARS};

const WALK_BUDGET: Duration = Duration::from_secs(11);

fn walker(root: &Path) -> ignore::WalkBuilder {
    let mut b = ignore::WalkBuilder::new(root);
    b.hidden(false)
        .git_ignore(true)
        .git_global(true)
        .parents(true)
        .follow_links(false)
        .filter_entry(|e| {
            let n = e.file_name();
            n != ".git" && n != "node_modules" && n != ".DS_Store"
        });
    b
}

fn mtime(p: &Path) -> SystemTime {
    std::fs::metadata(p).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH)
}

/// Split an absolute glob into (literal root, pattern relative to it).
fn split_glob_root(pattern: &str) -> (Option<PathBuf>, String) {
    if !pattern.starts_with('/') && !pattern.starts_with('~') {
        return (None, pattern.to_string());
    }
    let expanded = crate::core::paths::expand_tilde(pattern).to_string_lossy().into_owned();
    let comps: Vec<&str> = expanded.split('/').collect();
    let idx = comps.iter().position(|c| c.contains(['*', '?', '[', '{'])).unwrap_or(comps.len());
    let root = comps[..idx].join("/");
    let rest = comps[idx..].join("/");
    (Some(PathBuf::from(if root.is_empty() { "/".into() } else { root })), if rest.is_empty() { "**/*".into() } else { rest })
}

pub fn glob(env: &ToolEnv, args: &Value) -> Outcome {
    let raw = match require_str(args, "pattern") {
        Ok(p) => p,
        Err(e) => return Outcome::err(e),
    };
    let (abs_root, pattern) = split_glob_root(raw);
    let root = abs_root.unwrap_or_else(|| arg_str(args, "path").map(|p| env.resolve(p)).unwrap_or_else(|| env.ctx.cwd.clone()));
    if !root.is_dir() {
        return Outcome::err(format!("目录不存在：{}", root.display()));
    }
    // A bare `*.rs` should match at any depth, as users expect from find-like tools.
    let pattern = if !pattern.contains('/') && !pattern.starts_with("**") { format!("**/{pattern}") } else { pattern };
    let matcher = match GlobBuilder::new(&pattern).literal_separator(true).build() {
        Ok(g) => g.compile_matcher(),
        Err(e) => return Outcome::err(format!("glob 模式无效：{e}")),
    };
    let started = Instant::now();
    let mut hits: Vec<(PathBuf, SystemTime)> = Vec::new();
    let mut timed_out = false;
    for entry in walker(&root).build().flatten() {
        if started.elapsed() > WALK_BUDGET {
            timed_out = true;
            break;
        }
        if !entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
            continue;
        }
        let rel = entry.path().strip_prefix(&root).unwrap_or(entry.path());
        if matcher.is_match(rel) {
            hits.push((entry.path().to_path_buf(), mtime(entry.path())));
        }
    }
    hits.sort_by_key(|a| std::cmp::Reverse(a.1));
    let total = hits.len();
    let mut out = String::new();
    for (p, _) in hits.iter().take(300) {
        out.push_str(&p.to_string_lossy());
        out.push('\n');
    }
    if total == 0 {
        out.push_str("没有匹配的文件。\n");
    } else if total > 300 {
        out.push_str(&format!("…（共 {total} 个，只显示最近修改的 300 个。请用更具体的模式）\n"));
    }
    if timed_out {
        out.push_str("（遍历超时，结果可能不完整。请缩小搜索目录）\n");
    }
    let mut o = Outcome::ok(out);
    o.summary = Some(format!("查找 {raw}（{total} 个文件）"));
    o
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Files,
    Content,
    Count,
}

struct Collect<'a> {
    path: &'a str,
    mode: Mode,
    lines: Vec<String>,
    count: u64,
    last_line: Option<u64>,
    budget: usize,
}

impl Sink for Collect<'_> {
    type Error = std::io::Error;

    fn matched(&mut self, _s: &Searcher, m: &SinkMatch<'_>) -> Result<bool, Self::Error> {
        self.count += 1;
        match self.mode {
            Mode::Files => return Ok(false),
            Mode::Count => return Ok(true),
            Mode::Content => {}
        }
        let text = String::from_utf8_lossy(m.bytes());
        let ln = m.line_number().unwrap_or(0);
        for (i, line) in text.lines().enumerate() {
            let line_no = ln + i as u64;
            let shown: String = line.chars().take(400).collect();
            self.lines.push(format!("{}:{}:{}", self.path, line_no, shown));
            self.last_line = Some(line_no);
        }
        Ok(self.lines.len() < self.budget)
    }

    fn context(&mut self, _s: &Searcher, c: &SinkContext<'_>) -> Result<bool, Self::Error> {
        if self.mode != Mode::Content {
            return Ok(true);
        }
        let ln = c.line_number().unwrap_or(0);
        if matches!(c.kind(), SinkContextKind::Before | SinkContextKind::After) {
            let text = String::from_utf8_lossy(c.bytes());
            let shown: String = text.trim_end_matches(['\n', '\r']).chars().take(400).collect();
            self.lines.push(format!("{}-{}-{}", self.path, ln, shown));
            self.last_line = Some(ln);
        }
        Ok(self.lines.len() < self.budget)
    }

    fn context_break(&mut self, _s: &Searcher) -> Result<bool, Self::Error> {
        if self.mode == Mode::Content && !self.lines.is_empty() {
            self.lines.push("--".into());
        }
        Ok(true)
    }
}

pub fn grep(env: &ToolEnv, args: &Value) -> Outcome {
    let pattern = match require_str(args, "pattern") {
        Ok(p) => p,
        Err(e) => return Outcome::err(e),
    };
    let root = arg_str(args, "path").map(|p| env.resolve(p)).unwrap_or_else(|| env.ctx.cwd.clone());
    if !root.exists() {
        return Outcome::err(format!("路径不存在：{}", root.display()));
    }
    let mode = match arg_str(args, "output_mode") {
        Some("content") => Mode::Content,
        Some("count") => Mode::Count,
        _ => Mode::Files,
    };
    let multiline = arg_bool(args, "multiline").unwrap_or(false);
    let matcher = match RegexMatcherBuilder::new()
        .case_insensitive(arg_bool(args, "case_insensitive").unwrap_or(false))
        .multi_line(true)
        .dot_matches_new_line(multiline)
        .build(pattern)
    {
        Ok(m) => m,
        Err(e) => return Outcome::err(format!("正则表达式无效：{e}")),
    };
    let ctx_lines = arg_i64(args, "context").unwrap_or(0).clamp(0, 20) as usize;
    let head_limit = arg_i64(args, "head_limit").unwrap_or(200).clamp(1, 2000) as usize;

    let mut wb = walker(&root);
    if let Some(t) = arg_str(args, "type") {
        let mut tb = ignore::types::TypesBuilder::new();
        tb.add_defaults();
        tb.select(t);
        match tb.build() {
            Ok(types) => {
                wb.types(types);
            }
            Err(e) => return Outcome::err(format!("未知的文件类型 `{t}`：{e}")),
        }
    }
    if let Some(g) = arg_str(args, "glob") {
        let mut ob = ignore::overrides::OverrideBuilder::new(&root);
        for part in g.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            if let Err(e) = ob.add(part) {
                return Outcome::err(format!("glob 无效：{e}"));
            }
        }
        if let Ok(o) = ob.build() {
            wb.overrides(o);
        }
    }

    let mut searcher = SearcherBuilder::new()
        .line_number(true)
        .multi_line(multiline)
        .before_context(ctx_lines)
        .after_context(ctx_lines)
        .binary_detection(BinaryDetection::quit(b'\x00'))
        .build();

    let started = Instant::now();
    let mut timed_out = false;
    let mut file_hits: Vec<(PathBuf, SystemTime, u64)> = Vec::new();
    let mut content: Vec<String> = Vec::new();
    for entry in wb.build().flatten() {
        if started.elapsed() > WALK_BUDGET {
            timed_out = true;
            break;
        }
        if !entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
            continue;
        }
        let p = entry.path();
        let ps = p.to_string_lossy().into_owned();
        let mut sink = Collect {
            path: &ps,
            mode,
            lines: vec![],
            count: 0,
            last_line: None,
            budget: head_limit.saturating_sub(content.len()).max(1),
        };
        if searcher.search_path(&matcher, p, &mut sink).is_err() {
            continue;
        }
        if sink.count > 0 {
            let lines = sink.lines;
            file_hits.push((p.to_path_buf(), mtime(p), sink.count));
            if mode == Mode::Content {
                if !content.is_empty() {
                    content.push("--".into());
                }
                content.extend(lines);
                if content.len() >= head_limit {
                    break;
                }
            } else if file_hits.len() >= head_limit * 4 {
                break;
            }
        }
    }

    let mut out = String::new();
    match mode {
        Mode::Files => {
            file_hits.sort_by_key(|a| std::cmp::Reverse(a.1));
            for (p, _, _) in file_hits.iter().take(head_limit) {
                out.push_str(&p.to_string_lossy());
                out.push('\n');
            }
            if file_hits.len() > head_limit {
                out.push_str(&format!("…（至少 {} 个文件匹配，只显示 {head_limit} 个）\n", file_hits.len()));
            }
        }
        Mode::Count => {
            for (p, _, n) in file_hits.iter().take(head_limit) {
                out.push_str(&format!("{}:{}\n", p.to_string_lossy(), n));
            }
        }
        Mode::Content => {
            for l in content.iter().take(head_limit) {
                if out.len() + l.len() > MAX_RESULT_CHARS {
                    out.push_str("…（输出过长，已截断）\n");
                    break;
                }
                out.push_str(l);
                out.push('\n');
            }
            if content.len() >= head_limit {
                out.push_str(&format!("…（已达到 head_limit={head_limit}，结果可能更多）\n"));
            }
        }
    }
    if file_hits.is_empty() {
        out = "没有匹配。\n".into();
    }
    if timed_out {
        out.push_str("（搜索超时，结果可能不完整。请缩小搜索范围）\n");
    }
    let total: u64 = file_hits.iter().map(|f| f.2).sum();
    let mut o = Outcome::ok(out);
    o.summary = Some(format!("搜索 `{pattern}`（{} 个文件，{total} 处）", file_hits.len()));
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glob_root_split() {
        assert_eq!(split_glob_root("/a/b/**/*.rs"), (Some(PathBuf::from("/a/b")), "**/*.rs".into()));
        assert_eq!(split_glob_root("src/*.rs"), (None, "src/*.rs".into()));
        assert_eq!(split_glob_root("/a/b"), (Some(PathBuf::from("/a/b")), "**/*".into()));
    }
}
