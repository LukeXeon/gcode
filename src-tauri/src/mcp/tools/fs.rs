//! File tools: read, write, edit, multi_edit, ls.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use base64::Engine as _;
use parking_lot::Mutex;
use serde_json::Value;
use similar::TextDiff;

use super::{arg_bool, arg_i64, require_str, Outcome, ToolEnv, MAX_RESULT_CHARS};

/// Remembers which files the model has read (and their mtime) per session, so edits are
/// only applied to content the model has actually seen.
#[derive(Default)]
pub struct ReadTracker {
    inner: Mutex<HashMap<String, HashMap<PathBuf, Option<SystemTime>>>>,
}

impl ReadTracker {
    pub fn record(&self, sid: &str, path: &Path) {
        let mtime = fs::metadata(path).and_then(|m| m.modified()).ok();
        self.inner.lock().entry(sid.to_string()).or_default().insert(path.to_path_buf(), mtime);
    }

    pub fn check(&self, sid: &str, path: &Path) -> Result<(), String> {
        let guard = self.inner.lock();
        let Some(seen) = guard.get(sid).and_then(|m| m.get(path)) else {
            return Err("修改已有文件前必须先用 `read` 读取它。请先 read，再重新执行这次修改。".into());
        };
        let now = fs::metadata(path).and_then(|m| m.modified()).ok();
        if seen.is_some() && now.is_some() && *seen != now {
            return Err("这个文件在你上次读取之后被修改过（可能是用户或其他命令改的）。请重新 read 后再修改。".into());
        }
        Ok(())
    }

    pub fn forget_session(&self, sid: &str) {
        self.inner.lock().remove(sid);
    }
}

pub struct DiffStat {
    pub text: String,
    pub additions: u32,
    pub deletions: u32,
}

pub fn unified_diff(old: &str, new: &str, label: &str) -> DiffStat {
    let diff = TextDiff::from_lines(old, new);
    let mut additions = 0;
    let mut deletions = 0;
    for change in diff.iter_all_changes() {
        match change.tag() {
            similar::ChangeTag::Insert => additions += 1,
            similar::ChangeTag::Delete => deletions += 1,
            similar::ChangeTag::Equal => {}
        }
    }
    let text = diff
        .unified_diff()
        .context_radius(3)
        .header(&format!("a/{label}"), &format!("b/{label}"))
        .to_string();
    DiffStat { text, additions, deletions }
}

const IMAGE_EXTS: &[(&str, &str)] = &[
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("jpeg", "image/jpeg"),
    ("gif", "image/gif"),
    ("webp", "image/webp"),
];

fn looks_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(8192).any(|b| *b == 0)
}

pub fn read(env: &ToolEnv, args: &Value) -> Outcome {
    let path = match require_str(args, "file_path") {
        Ok(p) => env.resolve(p),
        Err(e) => return Outcome::err(e),
    };
    let rel = env.rel(&path);
    let meta = match fs::metadata(&path) {
        Ok(m) => m,
        Err(_) => return Outcome::err(format!("文件不存在：{}", path.display())),
    };
    if meta.is_dir() {
        return Outcome::err(format!("{} 是目录，请用 ls 查看。", path.display()));
    }
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    if let Some((_, mime)) = IMAGE_EXTS.iter().find(|(e, _)| *e == ext) {
        if meta.len() > 8 * 1024 * 1024 {
            return Outcome::err("图片超过 8 MB，无法读取。");
        }
        return match fs::read(&path) {
            Ok(bytes) => {
                env.reads.record(&env.ctx.sid, &path);
                let mut o = Outcome::ok(format!("图片 {}（{} 字节）", path.display(), bytes.len()));
                o.images.push((base64::engine::general_purpose::STANDARD.encode(&bytes), mime.to_string()));
                o.summary = Some(format!("读取图片 {rel}"));
                o.file_path = Some(path.to_string_lossy().into_owned());
                o
            }
            Err(e) => Outcome::err(format!("读取失败：{e}")),
        };
    }
    let bytes = match fs::read(&path) {
        Ok(b) => b,
        Err(e) => return Outcome::err(format!("读取失败：{e}")),
    };
    if looks_binary(&bytes) {
        return Outcome::err(format!(
            "{} 看起来是二进制文件（{} 字节），不能按文本读取。需要时可以用 bash 运行 xxd/file/otool 等命令查看。",
            path.display(),
            bytes.len()
        ));
    }
    env.reads.record(&env.ctx.sid, &path);
    let text = String::from_utf8_lossy(&bytes);
    if text.is_empty() {
        let mut o = Outcome::ok("（文件为空）");
        o.summary = Some(format!("读取 {rel}（空文件）"));
        return o;
    }
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let total = lines.len();
    let offset = arg_i64(args, "offset").unwrap_or(1).max(1) as usize;
    let limit = arg_i64(args, "limit").unwrap_or(2000).clamp(1, 5000) as usize;
    if offset > total {
        return Outcome::err(format!("offset={offset} 超出文件行数（共 {total} 行）。"));
    }
    let mut out = String::new();
    let mut last = offset - 1;
    for (i, line) in lines.iter().enumerate().skip(offset - 1).take(limit) {
        let line = line.trim_end_matches('\n').trim_end_matches('\r');
        let shown: String = if line.chars().count() > 2000 {
            format!("{}…（该行过长，已截断）", line.chars().take(2000).collect::<String>())
        } else {
            line.to_string()
        };
        let entry = format!("{:>6}\t{}\n", i + 1, shown);
        if out.len() + entry.len() > MAX_RESULT_CHARS {
            break;
        }
        out.push_str(&entry);
        last = i + 1;
    }
    if last < total {
        out.push_str(&format!(
            "\n（共 {total} 行，本次显示第 {offset}–{last} 行。继续读取请设置 offset={}）\n",
            last + 1
        ));
    }
    let mut o = Outcome::ok(out);
    o.summary = Some(if offset == 1 && last == total {
        format!("读取 {rel}（{total} 行）")
    } else {
        format!("读取 {rel}（第 {offset}–{last} 行，共 {total} 行）")
    });
    o.file_path = Some(path.to_string_lossy().into_owned());
    o
}

/// Fast, zero-network syntax diagnostics run right after `write`/`edit` so the model
/// catches broken JSON or shell scripts on the spot without burning an extra tool turn.
fn quick_syntax_diagnostic(path: &Path, content: &str) -> Option<String> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    match ext.as_str() {
        "json" => serde_json::from_str::<Value>(content)
            .err()
            .map(|e| format!("JSON 语法错误：{e}")),
        "sh" | "bash" => {
            let out = std::process::Command::new("/bin/bash")
                .arg("-n")
                .arg(path)
                .output()
                .ok()?;
            if out.status.success() {
                None
            } else {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                (!err.is_empty()).then(|| format!("Shell 语法错误：\n{err}"))
            }
        }
        _ => None,
    }
}

fn write_file(env: &ToolEnv, path: &Path, content: &str) -> Result<(), String> {
    env.host.checkpoint(&env.ctx, path);
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("创建目录失败：{e}"))?;
    }
    fs::write(path, content).map_err(|e| format!("写入失败：{e}"))?;
    env.reads.record(&env.ctx.sid, path);
    env.host.file_changed(&env.ctx, path);
    Ok(())
}

pub fn write(env: &ToolEnv, args: &Value) -> Outcome {
    let path = match require_str(args, "file_path") {
        Ok(p) => env.resolve(p),
        Err(e) => return Outcome::err(e),
    };
    let content = match require_str(args, "content") {
        Ok(c) => c,
        Err(e) => return Outcome::err(e),
    };
    if path.is_dir() {
        return Outcome::err(format!("{} 是目录。", path.display()));
    }
    let rel = env.rel(&path);
    let old = if path.exists() {
        if let Err(e) = env.reads.check(&env.ctx.sid, &path) {
            return Outcome::err(e);
        }
        Some(fs::read_to_string(&path).unwrap_or_default())
    } else {
        None
    };
    if let Err(e) = write_file(env, &path, content) {
        return Outcome::err(e);
    }
    let lines = content.lines().count();
    let diff = unified_diff(old.as_deref().unwrap_or(""), content, &rel);
    let mut msg = match &old {
        Some(_) => format!("已覆盖 {}（{lines} 行，+{} -{}）。", path.display(), diff.additions, diff.deletions),
        None => format!("已新建 {}（{lines} 行）。", path.display()),
    };
    if let Some(diag) = quick_syntax_diagnostic(&path, content) {
        msg.push_str(&format!("\n\n【语法诊断警告】{diag}"));
    }
    let mut o = Outcome::ok(msg);
    o.summary = Some(match &old {
        Some(_) => format!("写入 {rel}（+{} -{}）", diff.additions, diff.deletions),
        None => format!("新建 {rel}（{lines} 行）"),
    });
    o.diff = Some(diff.text);
    o.file_path = Some(path.to_string_lossy().into_owned());
    o
}

struct EditSpec {
    old: String,
    new: String,
    all: bool,
}

/// Split text into lines preserving line endings (`\r\n` or `\n`).
fn split_lines_keep_eol(s: &str) -> Vec<&str> {
    if s.is_empty() {
        return vec![];
    }
    s.split_inclusive('\n').collect()
}

fn strip_eol(line: &str) -> &str {
    line.strip_suffix("\r\n").or_else(|| line.strip_suffix('\n')).unwrap_or(line)
}

fn common_indent(lines: &[&str]) -> String {
    let mut min_ws: Option<&str> = None;
    for l in lines {
        let bare = strip_eol(l);
        if bare.trim().is_empty() {
            continue;
        }
        let ws_len = bare.len() - bare.trim_start_matches([' ', '\t']).len();
        let ws = &bare[..ws_len];
        min_ws = match min_ws {
            None => Some(ws),
            Some(cur) => {
                let common_len = cur
                    .bytes()
                    .zip(ws.bytes())
                    .take_while(|(a, b)| a == b)
                    .count();
                Some(&cur[..common_len])
            }
        };
    }
    min_ws.unwrap_or("").to_string()
}

/// Level 2 fallback (OpenCode-style): match ignoring trailing horizontal whitespace on each line.
fn replace_trimmed_end(content: &str, old: &str, new: &str, all: bool) -> Option<Result<String, String>> {
    let c_lines = split_lines_keep_eol(content);
    let o_lines = split_lines_keep_eol(old);
    if o_lines.is_empty() || o_lines.len() > c_lines.len() {
        return None;
    }
    let o_norm: Vec<&str> = o_lines.iter().map(|l| strip_eol(l).trim_end()).collect();
    let mut matches = Vec::new();
    let mut i = 0;
    while i + o_lines.len() <= c_lines.len() {
        let hit = o_norm
            .iter()
            .enumerate()
            .all(|(k, want)| strip_eol(c_lines[i + k]).trim_end() == *want);
        if hit {
            matches.push(i);
            i += o_lines.len();
        } else {
            i += 1;
        }
    }
    if matches.is_empty() {
        return None;
    }
    if matches.len() > 1 && !all {
        return Some(Err(format!(
            "old_string 在文件中出现了 {} 次（忽略行尾空白后）。请在 old_string 里多带一些上下文使其唯一，或者设置 replace_all=true 替换全部。",
            matches.len()
        )));
    }
    let eol = if content.contains("\r\n") { "\r\n" } else { "\n" };
    let new_has_eol = new.ends_with('\n');
    let mut out = String::with_capacity(content.len());
    let mut cursor = 0;
    let to_apply: &[usize] = if all { &matches } else { &matches[..1] };
    for &start in to_apply {
        for l in &c_lines[cursor..start] {
            out.push_str(l);
        }
        let last_matched = c_lines[start + o_lines.len() - 1];
        let matched_had_eol = last_matched.ends_with('\n');
        out.push_str(new);
        if matched_had_eol && !new_has_eol {
            out.push_str(eol);
        }
        cursor = start + o_lines.len();
    }
    for l in &c_lines[cursor..] {
        out.push_str(l);
    }
    Some(Ok(out))
}

/// Level 3 fallback (OpenCode-style): indentation-flexible unique block match for multi-line edits.
/// Re-indents `new` to match the target block's original base indentation.
fn replace_indent_flexible(content: &str, old: &str, new: &str) -> Option<String> {
    let o_lines = split_lines_keep_eol(old);
    let non_empty_count = o_lines.iter().filter(|l| !strip_eol(l).trim().is_empty()).count();
    if o_lines.len() < 2 || non_empty_count < 2 {
        return None;
    }
    let c_lines = split_lines_keep_eol(content);
    if o_lines.len() > c_lines.len() {
        return None;
    }
    let o_base = common_indent(&o_lines);
    let o_rel: Vec<&str> = o_lines
        .iter()
        .map(|l| {
            let b = strip_eol(l);
            b.strip_prefix(o_base.as_str()).unwrap_or(b).trim_end()
        })
        .collect();
    let mut hits: Vec<(usize, String)> = Vec::new();
    for i in 0..=c_lines.len() - o_lines.len() {
        let window = &c_lines[i..i + o_lines.len()];
        let w_base = common_indent(window);
        let ok = window.iter().enumerate().all(|(k, l)| {
            let b = strip_eol(l);
            b.strip_prefix(w_base.as_str()).unwrap_or(b).trim_end() == o_rel[k]
        });
        if ok {
            hits.push((i, w_base));
            if hits.len() > 1 {
                return None; // Ambiguous — refuse fuzzy indent match.
            }
        }
    }
    let (start, target_base) = hits.into_iter().next()?;
    let eol = if content.contains("\r\n") { "\r\n" } else { "\n" };
    let n_lines = split_lines_keep_eol(new);
    let n_base = common_indent(&n_lines);
    let mut reindented = String::new();
    for (idx, l) in n_lines.iter().enumerate() {
        let bare = strip_eol(l);
        if !bare.trim().is_empty() {
            reindented.push_str(&target_base);
            reindented.push_str(bare.strip_prefix(n_base.as_str()).unwrap_or(bare));
        }
        let is_last = idx + 1 == n_lines.len();
        let last_had_eol = c_lines[start + o_lines.len() - 1].ends_with('\n');
        if !is_last || l.ends_with('\n') || last_had_eol {
            reindented.push_str(eol);
        }
    }
    let mut out = String::with_capacity(content.len());
    for l in &c_lines[..start] {
        out.push_str(l);
    }
    out.push_str(&reindented);
    for l in &c_lines[start + o_lines.len()..] {
        out.push_str(l);
    }
    Some(out)
}

/// Apply one replacement to `content`, returning the new content.
fn apply_edit(content: &str, spec: &EditSpec) -> Result<String, String> {
    if spec.old.is_empty() {
        return Err("old_string 不能为空。新建文件请用 write。".into());
    }
    if spec.old == spec.new {
        return Err("old_string 和 new_string 相同，无需修改。".into());
    }
    let mut old = spec.old.clone();
    let mut new = spec.new.clone();
    let mut count = content.matches(&old).count();
    if count == 0 && content.contains("\r\n") && !old.contains("\r\n") {
        // The model usually writes LF; retry against a CRLF file.
        old = old.replace('\n', "\r\n");
        new = new.replace('\n', "\r\n");
        count = content.matches(&old).count();
    }
    if count > 0 {
        if count > 1 && !spec.all {
            return Err(format!(
                "old_string 在文件中出现了 {count} 次。请在 old_string 里多带一些上下文使其唯一，或者设置 replace_all=true 替换全部。"
            ));
        }
        return Ok(if spec.all { content.replace(&old, &new) } else { content.replacen(&old, &new, 1) });
    }
    // Level 2: ignore trailing whitespace differences per line.
    if let Some(res) = replace_trimmed_end(content, &old, &new, spec.all) {
        return res;
    }
    // Level 3: indentation-flexible unique block match for multi-line edits.
    if !spec.all {
        if let Some(updated) = replace_indent_flexible(content, &old, &new) {
            return Ok(updated);
        }
    }
    let first = spec.old.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
    let hint = if first.is_empty() {
        String::new()
    } else {
        let hits: Vec<String> = content
            .lines()
            .enumerate()
            .filter(|(_, l)| l.trim() == first || (first.len() > 8 && l.contains(first)))
            .take(3)
            .map(|(i, l)| format!("  第 {} 行：{}", i + 1, l))
            .collect();
        if hits.is_empty() {
            String::new()
        } else {
            format!("\n与 old_string 第一行相近的位置（注意缩进和空白是否一致）：\n{}", hits.join("\n"))
        }
    };
    Err(format!("在文件中找不到 old_string。请重新 read 文件，确认原文（包括缩进、空白和换行）后再试。{hint}"))
}

/// A few numbered lines around the first changed region of `new`, so the model sees the result.
fn snippet_around_change(old: &str, new: &str) -> String {
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    let first = old_lines.iter().zip(new_lines.iter()).position(|(a, b)| a != b).unwrap_or(old_lines.len().min(new_lines.len()));
    let tail_same = old_lines.iter().rev().zip(new_lines.iter().rev()).take_while(|(a, b)| a == b).count();
    let last_new = new_lines.len().saturating_sub(tail_same).max(first + 1);
    let start = first.saturating_sub(3);
    let end = (last_new + 3).min(new_lines.len());
    let mut out = String::new();
    for (i, l) in new_lines.iter().enumerate().take(end).skip(start) {
        out.push_str(&format!("{:>6}\t{}\n", i + 1, l));
        if out.len() > 6000 {
            out.push_str("      \t…\n");
            break;
        }
    }
    out
}

fn edit_common(env: &ToolEnv, args: &Value, specs: Vec<EditSpec>) -> Outcome {
    let path = match require_str(args, "file_path") {
        Ok(p) => env.resolve(p),
        Err(e) => return Outcome::err(e),
    };
    let rel = env.rel(&path);
    if !path.exists() {
        return Outcome::err(format!("文件不存在：{}。新建文件请用 write。", path.display()));
    }
    if let Err(e) = env.reads.check(&env.ctx.sid, &path) {
        return Outcome::err(e);
    }
    let original = match fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) => return Outcome::err(format!("读取失败（文件可能不是 UTF-8 文本）：{e}")),
    };
    let mut content = original.clone();
    let n = specs.len();
    for (i, spec) in specs.iter().enumerate() {
        match apply_edit(&content, spec) {
            Ok(c) => content = c,
            Err(e) => {
                return Outcome::err(if n > 1 { format!("第 {} 处修改失败，所有修改均未生效：{e}", i + 1) } else { e });
            }
        }
    }
    if let Err(e) = write_file(env, &path, &content) {
        return Outcome::err(e);
    }
    let diff = unified_diff(&original, &content, &rel);
    let mut msg = format!(
        "已修改 {}（+{} -{}）。修改后的相关片段：\n{}",
        path.display(),
        diff.additions,
        diff.deletions,
        snippet_around_change(&original, &content)
    );
    if let Some(diag) = quick_syntax_diagnostic(&path, &content) {
        msg.push_str(&format!("\n【语法诊断警告】{diag}"));
    }
    let mut o = Outcome::ok(msg);
    o.summary = Some(format!("编辑 {rel}（+{} -{}）", diff.additions, diff.deletions));
    o.diff = Some(diff.text);
    o.file_path = Some(path.to_string_lossy().into_owned());
    o
}

pub fn edit(env: &ToolEnv, args: &Value) -> Outcome {
    let (old, new) = match (require_str(args, "old_string"), require_str(args, "new_string")) {
        (Ok(o), Ok(n)) => (o.to_string(), n.to_string()),
        (Err(e), _) | (_, Err(e)) => return Outcome::err(e),
    };
    let all = arg_bool(args, "replace_all").unwrap_or(false);
    edit_common(env, args, vec![EditSpec { old, new, all }])
}

pub fn multi_edit(env: &ToolEnv, args: &Value) -> Outcome {
    let edits = match args.get("edits") {
        Some(Value::Array(a)) if !a.is_empty() => a,
        Some(Value::String(s)) => {
            // Some models send the array as a JSON string.
            return match serde_json::from_str::<Value>(s) {
                Ok(v) if v.is_array() => {
                    let mut a2 = args.clone();
                    a2["edits"] = v;
                    multi_edit(env, &a2)
                }
                _ => Outcome::err("edits 必须是非空数组。"),
            };
        }
        _ => return Outcome::err("edits 必须是非空数组。"),
    };
    let mut specs = Vec::new();
    for (i, e) in edits.iter().enumerate() {
        let (Some(old), Some(new)) = (e.get("old_string").and_then(Value::as_str), e.get("new_string").and_then(Value::as_str)) else {
            return Outcome::err(format!("第 {} 处修改缺少 old_string 或 new_string。", i + 1));
        };
        specs.push(EditSpec { old: old.into(), new: new.into(), all: arg_bool(e, "replace_all").unwrap_or(false) });
    }
    edit_common(env, args, specs)
}

pub fn ls(env: &ToolEnv, args: &Value) -> Outcome {
    let root = match require_str(args, "path") {
        Ok(p) => env.resolve(p),
        Err(e) => return Outcome::err(e),
    };
    if !root.is_dir() {
        return Outcome::err(format!("{} 不是目录或不存在。", root.display()));
    }
    let depth = arg_i64(args, "depth").unwrap_or(1).clamp(1, 4) as usize;
    let mut overrides = ignore::overrides::OverrideBuilder::new(&root);
    if let Some(Value::Array(ig)) = args.get("ignore") {
        for pat in ig.iter().filter_map(Value::as_str) {
            let _ = overrides.add(&format!("!{pat}"));
        }
    }
    let walker = ignore::WalkBuilder::new(&root)
        .max_depth(Some(depth))
        .hidden(false)
        .git_ignore(true)
        .git_global(true)
        .parents(true)
        .overrides(overrides.build().unwrap_or_else(|_| ignore::overrides::Override::empty()))
        .filter_entry(|e| e.file_name() != ".git" && e.file_name() != ".DS_Store")
        .sort_by_file_path(|a, b| a.cmp(b))
        .build();
    let mut entries: Vec<(PathBuf, bool)> = Vec::new();
    for e in walker.flatten() {
        if e.depth() == 0 {
            continue;
        }
        entries.push((e.path().to_path_buf(), e.file_type().map(|t| t.is_dir()).unwrap_or(false)));
        if entries.len() >= 1000 {
            break;
        }
    }
    // Directories first within each parent.
    entries.sort_by(|(a, ad), (b, bd)| {
        let pa = a.parent();
        let pb = b.parent();
        if pa == pb {
            bd.cmp(ad).then_with(|| a.cmp(b))
        } else {
            a.cmp(b)
        }
    });
    let mut out = format!("{}/\n", root.display());
    for (p, is_dir) in &entries {
        let rel = p.strip_prefix(&root).unwrap_or(p);
        let d = rel.components().count();
        let name = p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        out.push_str(&"  ".repeat(d));
        out.push_str(&name);
        if *is_dir {
            out.push('/');
        }
        out.push('\n');
    }
    if entries.len() >= 1000 {
        out.push_str("…（超过 1000 项，已截断。请指定更具体的子目录）\n");
    }
    if entries.is_empty() {
        out.push_str("（空目录）\n");
    }
    let mut o = Outcome::ok(out);
    o.summary = Some(format!("列出 {}（{} 项）", env.rel(&root), entries.len()));
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_rules() {
        let c = "a\nfoo\nb\nfoo\n";
        assert!(apply_edit(c, &EditSpec { old: "foo".into(), new: "bar".into(), all: false }).is_err());
        assert_eq!(apply_edit(c, &EditSpec { old: "foo".into(), new: "bar".into(), all: true }).unwrap(), "a\nbar\nb\nbar\n");
        assert_eq!(apply_edit(c, &EditSpec { old: "a\nfoo".into(), new: "x".into(), all: false }).unwrap(), "x\nb\nfoo\n");
        let crlf = "line1\r\nline2\r\n";
        assert_eq!(apply_edit(crlf, &EditSpec { old: "line1\nline2".into(), new: "l1\nl2".into(), all: false }).unwrap(), "l1\r\nl2\r\n");
        let e = apply_edit("    let x = 1;\n", &EditSpec { old: "let x = 2;".into(), new: "y".into(), all: false }).unwrap_err();
        assert!(e.contains("找不到"));
        // Level 2: trailing whitespace tolerance
        let trailing = "fn foo() {   \n    bar();\n}\n";
        assert_eq!(
            apply_edit(trailing, &EditSpec { old: "fn foo() {\n    bar();".into(), new: "fn foo() {\n    baz();".into(), all: false }).unwrap(),
            "fn foo() {\n    baz();\n}\n"
        );
        // Level 3: indentation-flexible unique block match preserves target indentation
        let indented = "mod a {\n    fn hi() {\n        println!(\"a\");\n    }\n}\n";
        assert_eq!(
            apply_edit(
                indented,
                &EditSpec {
                    old: "fn hi() {\n    println!(\"a\");\n}".into(),
                    new: "fn hi() {\n    println!(\"b\");\n}".into(),
                    all: false,
                }
            )
            .unwrap(),
            "mod a {\n    fn hi() {\n        println!(\"b\");\n    }\n}\n"
        );
    }

    #[test]
    fn diff_counts() {
        let d = unified_diff("a\nb\nc\n", "a\nB\nc\nd\n", "f.txt");
        assert_eq!((d.additions, d.deletions), (2, 1));
        assert!(d.text.contains("--- a/f.txt"));
    }

    #[test]
    fn snippet_shows_changed_lines() {
        let s = snippet_around_change("1\n2\n3\n4\n5\n6\n7\n8\n", "1\n2\n3\nX\n5\n6\n7\n8\n");
        assert!(s.contains("     4\tX"));
        assert!(s.contains("     1\t1"));
    }
}
