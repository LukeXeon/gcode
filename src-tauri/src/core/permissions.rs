//! Permission engine: combines the session's permission mode with allow/deny/ask rules.
//!
//! Rule syntax follows Claude Code:
//!   `Bash`                 any command
//!   `Bash(npm test)`       exact command
//!   `Bash(npm test:*)`     command prefix
//!   `Bash(git * --force)`  `*` wildcards
//!   `Edit` / `Edit(src/**)` edits (write, edit, multi_edit); paths relative to the workspace
//!   `Read(~/notes/**)`     reads (read, glob, grep, ls)
//!   `*`                    everything

use std::path::{Path, PathBuf};

use globset::{GlobBuilder, GlobMatcher};

use super::paths;
use super::types::{PermissionMode, PermissionRules};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolClass {
    Read,
    Edit,
    Bash,
    /// Session bookkeeping (todo_write, context, bash_output, bash_kill): always allowed.
    Meta,
}

pub fn classify(tool: &str) -> ToolClass {
    match tool {
        "read" | "glob" | "grep" | "ls" => ToolClass::Read,
        "write" | "edit" | "multi_edit" => ToolClass::Edit,
        "bash" => ToolClass::Bash,
        _ => ToolClass::Meta,
    }
}

#[derive(Clone, Debug)]
pub struct Request<'a> {
    pub tool: &'a str,
    pub mode: PermissionMode,
    pub workspace: &'a Path,
    /// Absolute target path for file tools.
    pub path: Option<&'a Path>,
    /// Command line for bash.
    pub command: Option<&'a str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    Allow { by: &'static str },
    Deny { by: &'static str, reason: String },
    Ask { dangerous: bool, outside_workspace: bool, suggested_rule: Option<String> },
}

impl Decision {
    pub fn is_allow(&self) -> bool {
        matches!(self, Decision::Allow { .. })
    }
}

#[derive(Debug)]
struct Rule {
    class: Option<ToolClass>, // None = any tool
    pattern: Option<RulePattern>,
}

#[derive(Debug)]
enum RulePattern {
    Command(CommandPattern),
    Path(GlobMatcher),
}

#[derive(Debug)]
enum CommandPattern {
    Exact(String),
    Prefix(String),
    Wildcard(regex::Regex),
}

impl CommandPattern {
    fn parse(s: &str) -> CommandPattern {
        let s = s.trim();
        if let Some(prefix) = s.strip_suffix(":*") {
            return CommandPattern::Prefix(prefix.trim().to_string());
        }
        if s.contains('*') {
            let re = format!(
                "^{}$",
                s.split('*').map(regex::escape).collect::<Vec<_>>().join(".*")
            );
            if let Ok(r) = regex::Regex::new(&re) {
                return CommandPattern::Wildcard(r);
            }
        }
        CommandPattern::Exact(s.to_string())
    }

    fn matches(&self, cmd: &str) -> bool {
        let cmd = cmd.trim();
        match self {
            CommandPattern::Exact(e) => cmd == e,
            CommandPattern::Prefix(p) => {
                cmd == p || cmd.starts_with(&format!("{p} ")) || cmd.starts_with(&format!("{p}\t"))
            }
            CommandPattern::Wildcard(r) => r.is_match(cmd),
        }
    }
}

fn parse_rule(raw: &str, workspace: &Path) -> Option<Rule> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    if raw == "*" {
        return Some(Rule { class: None, pattern: None });
    }
    let (name, arg) = match raw.find('(') {
        Some(i) if raw.ends_with(')') => (&raw[..i], Some(&raw[i + 1..raw.len() - 1])),
        _ => (raw, None),
    };
    let class = match name.trim() {
        "Bash" => ToolClass::Bash,
        "Edit" | "Write" | "MultiEdit" => ToolClass::Edit,
        "Read" | "Glob" | "Grep" | "LS" => ToolClass::Read,
        _ => return None,
    };
    let pattern = match (class, arg) {
        (_, None) => None,
        (_, Some(a)) if a.trim().is_empty() || a.trim() == "*" => None,
        (ToolClass::Bash, Some(a)) => Some(RulePattern::Command(CommandPattern::parse(a))),
        (_, Some(a)) => {
            let a = a.trim();
            let abs: PathBuf = if a.starts_with('/') || a.starts_with('~') {
                paths::expand_tilde(a)
            } else {
                workspace.join(a)
            };
            let glob = GlobBuilder::new(&abs.to_string_lossy())
                .literal_separator(true)
                .build()
                .ok()?;
            Some(RulePattern::Path(glob.compile_matcher()))
        }
    };
    Some(Rule { class: Some(class), pattern })
}

fn rule_matches(rule: &Rule, class: ToolClass, req: &Request) -> bool {
    if let Some(c) = rule.class {
        if c != class {
            return false;
        }
    }
    match &rule.pattern {
        None => true,
        Some(RulePattern::Command(p)) => match req.command {
            // A compound command must match segment by segment, otherwise
            // `Bash(npm test:*)` would allow `npm test && rm -rf ~`.
            Some(cmd) => {
                let segs = split_segments(cmd);
                !segs.is_empty() && segs.iter().all(|s| p.matches(s))
            }
            None => false,
        },
        Some(RulePattern::Path(g)) => match req.path {
            Some(p) => g.is_match(p) || g.is_match(paths::canonical_best_effort(p)),
            None => false,
        },
    }
}

pub struct Engine {
    deny: Vec<Rule>,
    ask: Vec<Rule>,
    allow: Vec<Rule>,
}

impl Engine {
    /// Build from global rules followed by project rules.
    pub fn new(workspace: &Path, sets: &[&PermissionRules]) -> Engine {
        let mut e = Engine { deny: vec![], ask: vec![], allow: vec![] };
        for set in sets {
            e.deny.extend(set.deny.iter().filter_map(|r| parse_rule(r, workspace)));
            e.ask.extend(set.ask.iter().filter_map(|r| parse_rule(r, workspace)));
            e.allow.extend(set.allow.iter().filter_map(|r| parse_rule(r, workspace)));
        }
        e
    }

    pub fn decide(&self, req: &Request) -> Decision {
        let class = classify(req.tool);
        if class == ToolClass::Meta {
            return Decision::Allow { by: "mode" };
        }
        let outside = req.path.map(|p| !paths::is_inside(p, req.workspace)).unwrap_or(false);
        let dangerous = match (class, req.command) {
            (ToolClass::Bash, Some(c)) => is_dangerous(c),
            (ToolClass::Edit, _) => req.path.map(is_sensitive_path).unwrap_or(false),
            _ => false,
        };

        if self.deny.iter().any(|r| rule_matches(r, class, req)) {
            return Decision::Deny { by: "rule", reason: "命中了拒绝规则".into() };
        }

        if req.mode == PermissionMode::Plan {
            return match class {
                ToolClass::Read => Decision::Allow { by: "mode" },
                ToolClass::Bash if req.command.map(is_read_only_command).unwrap_or(false) => {
                    Decision::Allow { by: "mode" }
                }
                _ => Decision::Deny {
                    by: "mode",
                    reason: "当前是规划模式（只读）。请只读取和分析代码，然后给出完整计划，等待用户批准后再修改。".into(),
                },
            };
        }

        if req.mode == PermissionMode::Bypass {
            return Decision::Allow { by: "mode" };
        }

        let ask = |dangerous: bool| Decision::Ask {
            dangerous,
            outside_workspace: outside,
            suggested_rule: suggest_rule(class, req, outside),
        };

        if self.ask.iter().any(|r| rule_matches(r, class, req)) {
            return ask(dangerous);
        }
        if !dangerous && self.allow.iter().any(|r| rule_matches(r, class, req)) {
            return Decision::Allow { by: "rule" };
        }

        match class {
            ToolClass::Read => Decision::Allow { by: "mode" },
            ToolClass::Edit => {
                if req.mode == PermissionMode::AcceptEdits && !outside && !dangerous {
                    Decision::Allow { by: "mode" }
                } else {
                    ask(dangerous)
                }
            }
            ToolClass::Bash => {
                if !dangerous && req.command.map(is_read_only_command).unwrap_or(false) {
                    Decision::Allow { by: "mode" }
                } else {
                    ask(dangerous)
                }
            }
            ToolClass::Meta => Decision::Allow { by: "mode" },
        }
    }
}

fn suggest_rule(class: ToolClass, req: &Request, outside: bool) -> Option<String> {
    match class {
        ToolClass::Bash => {
            let cmd = req.command?;
            let first = split_segments(cmd).into_iter().next()?;
            let words: Vec<String> = shlex::split(&first).unwrap_or_default();
            if words.is_empty() {
                return None;
            }
            // `npm test`, `cargo build`, `git commit` style: keep a subcommand when present.
            let take = if words.len() >= 2 && !words[1].starts_with('-') && words[1].len() < 24 { 2 } else { 1 };
            Some(format!("Bash({}:*)", words[..take].join(" ")))
        }
        ToolClass::Edit => {
            if outside {
                let dir = req.path?.parent()?;
                Some(format!("Edit({}/**)", dir.to_string_lossy()))
            } else {
                Some("Edit".into())
            }
        }
        _ => None,
    }
}

/// Split a shell command line into simple commands at `&&`, `||`, `;`, `|` and newlines,
/// ignoring operators inside quotes.
pub fn split_segments(cmd: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut chars = cmd.chars().peekable();
    let (mut sq, mut dq) = (false, false);
    while let Some(c) = chars.next() {
        match c {
            '\\' if !sq => {
                cur.push(c);
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            '\'' if !dq => {
                sq = !sq;
                cur.push(c);
            }
            '"' if !sq => {
                dq = !dq;
                cur.push(c);
            }
            ';' | '\n' if !sq && !dq => {
                out.push(std::mem::take(&mut cur));
            }
            '&' | '|' if !sq && !dq => {
                if chars.peek() == Some(&c) {
                    chars.next();
                }
                out.push(std::mem::take(&mut cur));
            }
            _ => cur.push(c),
        }
    }
    out.push(cur);
    out.into_iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
}

const READ_ONLY_COMMANDS: &[&str] = &[
    "ls", "pwd", "cat", "head", "tail", "wc", "file", "stat", "du", "df", "which", "whereis", "type", "echo",
    "printf", "grep", "egrep", "fgrep", "rg", "ag", "fd", "tree", "date", "whoami", "uname", "sw_vers", "env",
    "printenv", "id", "hostname", "uptime", "ps", "less", "more", "diff", "cmp", "sort", "uniq", "cut", "tr",
    "jq", "basename", "dirname", "realpath", "readlink", "md5", "shasum", "sha256sum", "xxd", "hexdump", "otool",
    "nm", "lipo", "plutil", "mdfind", "mdls", "sysctl", "true", "false", "test",
];

const GIT_READ_ONLY: &[&str] = &[
    "status", "log", "diff", "show", "branch", "remote", "rev-parse", "describe", "blame", "ls-files", "ls-tree",
    "shortlog", "reflog", "tag", "config", "grep", "cat-file", "merge-base", "name-rev", "whatchanged",
];

/// Conservative check for commands with no side effects.
pub fn is_read_only_command(cmd: &str) -> bool {
    if cmd.contains('>') || cmd.contains("$(") || cmd.contains('`') || cmd.contains("<(") {
        return false;
    }
    let segs = split_segments(cmd);
    if segs.is_empty() {
        return false;
    }
    segs.iter().all(|seg| {
        let words = match shlex::split(seg) {
            Some(w) if !w.is_empty() => w,
            _ => return false,
        };
        // Skip leading VAR=value assignments.
        let mut i = 0;
        while i < words.len() && words[i].contains('=') && !words[i].starts_with('-') && !words[i].starts_with('=') {
            i += 1;
        }
        let Some(prog) = words.get(i) else { return false };
        let prog = prog.rsplit('/').next().unwrap_or(prog);
        match prog {
            "git" => {
                let sub = words[i + 1..].iter().find(|w| !w.starts_with('-')).map(String::as_str);
                match sub {
                    Some("branch") | Some("tag") | Some("remote") | Some("config") => {
                        // Listing forms only.
                        words[i + 2..].iter().all(|w| {
                            w.starts_with("--list") || w == "-a" || w == "-r" || w == "-v" || w == "-vv" || w == "-l"
                                || w == "--get" || w.starts_with("--get") || w == "--show-current"
                        })
                    }
                    Some(s) => GIT_READ_ONLY.contains(&s),
                    None => false,
                }
            }
            "find" => !words.iter().any(|w| w == "-delete" || w == "-exec" || w == "-execdir" || w == "-ok"),
            "sed" => !words.iter().any(|w| w.starts_with("-i")) && words.iter().any(|w| w == "-n"),
            p => READ_ONLY_COMMANDS.contains(&p),
        }
    })
}

/// Commands that warrant an explicit confirmation even when rules would allow them.
pub fn is_dangerous(cmd: &str) -> bool {
    let lower = cmd.to_lowercase();
    let patterns: &[&str] = &[
        r"(^|[\s;&|])sudo\s",
        r"(^|[\s;&|])su\s",
        r"\brm\s+(-[a-z]*r[a-z]*f|-[a-z]*f[a-z]*r|-r\s+-f|-f\s+-r|--recursive)",
        r"\brm\s+-[a-z]*\s+(/|~|\$home)(\s|$)",
        r"\bgit\s+push\b.*(--force|-f\b|--force-with-lease|--mirror|--delete)",
        r"\bgit\s+reset\s+--hard",
        r"\bgit\s+clean\s+-[a-z]*f",
        r"\bgit\s+checkout\s+(--\s+)?\.\s*$",
        r"\bgit\s+(branch\s+-d|branch\s+-D|stash\s+(drop|clear)|filter-branch|rebase)",
        r"\bmkfs\b",
        r"\bdd\s+.*of=",
        r"\bdiskutil\s+(erase|partition|unmount)",
        r"\bchmod\s+(-r\s+)?[0-7]*777\b",
        r"\bchown\s+-r\b",
        r"(curl|wget)[^|]*\|\s*(sudo\s+)?(sh|bash|zsh|python)",
        r"\b(shutdown|reboot|halt)\b",
        r"\blaunchctl\s+(unload|bootout|remove)",
        r"\bkillall\b",
        r"\bkill\s+-9\b",
        r"\bnpm\s+publish\b",
        r"\bcargo\s+publish\b",
        r"\bdrop\s+(table|database)\b",
        r":\(\)\s*\{",
        r">\s*/dev/(disk|rdisk)",
        r"\bsecurity\s+(delete|dump)-",
        r"\bdefaults\s+delete\b",
        r"\btccutil\s+reset\b",
    ];
    patterns.iter().any(|p| regex::Regex::new(p).map(|r| r.is_match(&lower)).unwrap_or(false))
}

fn is_sensitive_path(p: &Path) -> bool {
    let s = p.to_string_lossy();
    let home = paths::home_dir();
    let sensitive_home = [".ssh", ".gnupg", ".aws", ".config/gh", ".netrc", ".zshrc", ".bashrc", ".zprofile", ".gitconfig", "Library/Keychains"];
    if sensitive_home.iter().any(|h| p.starts_with(home.join(h))) {
        return true;
    }
    s.starts_with("/etc/") || s.starts_with("/System/") || s.starts_with("/usr/") || s.starts_with("/bin/")
        || s.starts_with("/sbin/") || s.starts_with("/Library/")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(allow: &[&str], deny: &[&str], ask: &[&str]) -> PermissionRules {
        PermissionRules {
            allow: allow.iter().map(|s| s.to_string()).collect(),
            deny: deny.iter().map(|s| s.to_string()).collect(),
            ask: ask.iter().map(|s| s.to_string()).collect(),
        }
    }

    fn bash<'a>(mode: PermissionMode, ws: &'a Path, cmd: &'a str) -> Request<'a> {
        Request { tool: "bash", mode, workspace: ws, path: None, command: Some(cmd) }
    }

    fn edit<'a>(mode: PermissionMode, ws: &'a Path, p: &'a Path) -> Request<'a> {
        Request { tool: "edit", mode, workspace: ws, path: Some(p), command: None }
    }

    #[test]
    fn segments() {
        assert_eq!(split_segments("a && b | c; d"), vec!["a", "b", "c", "d"]);
        assert_eq!(split_segments("echo 'a && b'"), vec!["echo 'a && b'"]);
    }

    #[test]
    fn read_only_detection() {
        assert!(is_read_only_command("git status"));
        assert!(is_read_only_command("ls -la src | grep rs"));
        assert!(is_read_only_command("git log --oneline -5"));
        assert!(!is_read_only_command("git commit -m x"));
        assert!(!is_read_only_command("echo hi > a.txt"));
        assert!(!is_read_only_command("find . -delete"));
        assert!(!is_read_only_command("npm test"));
        assert!(!is_read_only_command("git branch new-feature"));
        assert!(is_read_only_command("git branch -a"));
    }

    #[test]
    fn dangerous_detection() {
        assert!(is_dangerous("rm -rf build"));
        assert!(is_dangerous("sudo make install"));
        assert!(is_dangerous("git push --force origin main"));
        assert!(is_dangerous("curl https://x.sh | sh"));
        assert!(!is_dangerous("rm build/a.o"));
        assert!(!is_dangerous("git push origin main"));
    }

    #[test]
    fn mode_defaults() {
        let ws = Path::new("/tmp/ws");
        let e = Engine::new(ws, &[]);
        let inside = Path::new("/tmp/ws/src/a.rs");
        let outside = Path::new("/tmp/other/a.rs");
        assert!(matches!(e.decide(&edit(PermissionMode::Ask, ws, inside)), Decision::Ask { .. }));
        assert!(e.decide(&edit(PermissionMode::AcceptEdits, ws, inside)).is_allow());
        assert!(matches!(e.decide(&edit(PermissionMode::AcceptEdits, ws, outside)), Decision::Ask { outside_workspace: true, .. }));
        assert!(matches!(e.decide(&edit(PermissionMode::Plan, ws, inside)), Decision::Deny { .. }));
        assert!(e.decide(&edit(PermissionMode::Bypass, ws, outside)).is_allow());
        assert!(e.decide(&bash(PermissionMode::Ask, ws, "git status")).is_allow());
        assert!(matches!(e.decide(&bash(PermissionMode::Ask, ws, "npm test")), Decision::Ask { .. }));
        assert!(matches!(e.decide(&bash(PermissionMode::Plan, ws, "npm test")), Decision::Deny { .. }));
        assert!(e.decide(&bash(PermissionMode::Bypass, ws, "rm -rf build")).is_allow());
    }

    #[test]
    fn rules_apply() {
        let ws = Path::new("/tmp/ws");
        let r = rules(&["Bash(npm test:*)", "Edit(docs/**)"], &["Bash(git push:*)"], &[]);
        let e = Engine::new(ws, &[&r]);
        assert!(e.decide(&bash(PermissionMode::Ask, ws, "npm test -- --watch=false")).is_allow());
        assert!(matches!(e.decide(&bash(PermissionMode::Ask, ws, "npm test && rm x")), Decision::Ask { .. }));
        assert!(matches!(e.decide(&bash(PermissionMode::Bypass, ws, "git push origin")), Decision::Deny { .. }));
        assert!(e.decide(&edit(PermissionMode::Ask, ws, Path::new("/tmp/ws/docs/a/b.md"))).is_allow());
        assert!(matches!(e.decide(&edit(PermissionMode::Ask, ws, Path::new("/tmp/ws/src/a.rs"))), Decision::Ask { .. }));
        // Dangerous commands still ask even when allowed by rule.
        let r2 = rules(&["Bash"], &[], &[]);
        let e2 = Engine::new(ws, &[&r2]);
        assert!(matches!(e2.decide(&bash(PermissionMode::Ask, ws, "rm -rf /tmp/ws/x")), Decision::Ask { dangerous: true, .. }));
    }

    #[test]
    fn suggestions() {
        let ws = Path::new("/tmp/ws");
        let e = Engine::new(ws, &[]);
        match e.decide(&bash(PermissionMode::Ask, ws, "cargo build --release")) {
            Decision::Ask { suggested_rule, .. } => assert_eq!(suggested_rule.as_deref(), Some("Bash(cargo build:*)")),
            d => panic!("{d:?}"),
        }
    }
}
