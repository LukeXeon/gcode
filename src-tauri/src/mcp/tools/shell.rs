//! `bash`, `bash_output`, `bash_kill` and the background job manager.
//!
//! Gemini gives a tool call about 20 s, so `bash` waits at most ~12 s and then hands the
//! model a job id; the command keeps running and `bash_output` continues the wait.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use once_cell::sync::OnceCell;
use parking_lot::Mutex;
use serde_json::Value;
use tokio::io::AsyncReadExt;
use tokio::sync::Notify;

use super::{arg_bool, arg_i64, arg_str, require_str, truncate_middle, Outcome, ToolEnv};
use crate::core::types::{now_ms, JobInfo, JobStatus};
use crate::mcp::host::ToolHost;

const FOREGROUND_WAIT: Duration = Duration::from_secs(12);
const MAX_WAIT: Duration = Duration::from_secs(12);
const BUF_CAP: usize = 4 * 1024 * 1024;
const MODEL_OUTPUT_CHARS: usize = 30_000;

struct JobState {
    status: JobStatus,
    exit_code: Option<i32>,
    ended_at: Option<i64>,
    /// Output bytes; when it grows past BUF_CAP the front is dropped.
    data: Vec<u8>,
    dropped: usize,
    /// Absolute offset up to which the model has seen output.
    model_cursor: usize,
    pending_ui: String,
}

pub struct Job {
    pub id: String,
    pub sid: String,
    pub command: String,
    pub cwd: PathBuf,
    pub started_at: i64,
    pub background: bool,
    pgid: Mutex<Option<i32>>,
    state: Mutex<JobState>,
    notify: Notify,
}

impl Job {
    pub fn info(&self) -> JobInfo {
        let s = self.state.lock();
        JobInfo {
            job_id: self.id.clone(),
            session_id: self.sid.clone(),
            command: self.command.clone(),
            cwd: self.cwd.to_string_lossy().into_owned(),
            status: s.status,
            exit_code: s.exit_code,
            started_at: self.started_at,
            ended_at: s.ended_at,
            output_bytes: (s.dropped + s.data.len()) as u64,
        }
    }

    fn running(&self) -> bool {
        self.state.lock().status == JobStatus::Running
    }

    fn append(&self, bytes: &[u8]) {
        let mut s = self.state.lock();
        s.data.extend_from_slice(bytes);
        s.pending_ui.push_str(&String::from_utf8_lossy(bytes));
        if s.data.len() > BUF_CAP {
            let drop_n = s.data.len() - BUF_CAP * 3 / 4;
            s.data.drain(..drop_n);
            s.dropped += drop_n;
        }
    }

    /// Output since `from` (absolute offset), lossily decoded.
    fn output_from(&self, from: usize) -> (String, bool) {
        let s = self.state.lock();
        let lost = from < s.dropped;
        let start = from.saturating_sub(s.dropped).min(s.data.len());
        (String::from_utf8_lossy(&s.data[start..]).into_owned(), lost)
    }

    fn total_len(&self) -> usize {
        let s = self.state.lock();
        s.dropped + s.data.len()
    }

    fn kill(&self) {
        if let Some(pg) = *self.pgid.lock() {
            unsafe {
                libc::killpg(pg, libc::SIGTERM);
            }
            let pg2 = pg;
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(2));
                unsafe {
                    libc::killpg(pg2, libc::SIGKILL);
                }
            });
        }
    }
}

pub struct JobManager {
    jobs: Mutex<HashMap<String, Arc<Job>>>,
    counter: AtomicU64,
    env: OnceCell<Vec<(String, String)>>,
    pub default_timeout_secs: AtomicU64,
}

impl Default for JobManager {
    fn default() -> Self {
        JobManager {
            jobs: Mutex::new(HashMap::new()),
            counter: AtomicU64::new(0),
            env: OnceCell::new(),
            default_timeout_secs: AtomicU64::new(600),
        }
    }
}

static ANSI_RE: once_cell::sync::Lazy<regex::Regex> =
    once_cell::sync::Lazy::new(|| regex::Regex::new(r"\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07]*(\x07|\x1b\\)|\r").unwrap());

pub fn strip_ansi(s: &str) -> String {
    ANSI_RE.replace_all(s, "").into_owned()
}

/// The user's interactive zsh environment (PATH from .zshrc, nvm, cargo, brew…).
fn resolve_login_env() -> Vec<(String, String)> {
    let shell = std::env::var("SHELL").ok().filter(|s| s.ends_with("zsh") || s.ends_with("bash")).unwrap_or_else(|| "/bin/zsh".into());
    let marker = "__GCODE_ENV_BEGIN__";
    let child = std::process::Command::new(&shell)
        .args(["-ilc", &format!("printf '{marker}'; env -0")])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let mut vars: Vec<(String, String)> = Vec::new();
    if let Ok(mut child) = child {
        let started = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if started.elapsed() < Duration::from_secs(8) => std::thread::sleep(Duration::from_millis(50)),
                _ => {
                    let _ = child.kill();
                    break;
                }
            }
        }
        let mut out = Vec::new();
        if let Some(mut so) = child.stdout.take() {
            use std::io::Read;
            let _ = so.read_to_end(&mut out);
        }
        let text = String::from_utf8_lossy(&out);
        if let Some(i) = text.find(marker) {
            for kv in text[i + marker.len()..].split('\0') {
                if let Some((k, v)) = kv.split_once('=') {
                    if !k.is_empty() && !k.contains('\n') {
                        vars.push((k.to_string(), v.to_string()));
                    }
                }
            }
        }
    }
    if !vars.iter().any(|(k, _)| k == "PATH") {
        let home = crate::core::paths::home_dir();
        let path = [
            "/opt/homebrew/bin".to_string(),
            "/opt/homebrew/sbin".into(),
            "/usr/local/bin".into(),
            format!("{}/.cargo/bin", home.display()),
            format!("{}/.local/bin", home.display()),
            "/usr/bin".into(),
            "/bin".into(),
            "/usr/sbin".into(),
            "/sbin".into(),
        ]
        .join(":");
        vars = std::env::vars().filter(|(k, _)| k != "PATH").collect();
        vars.push(("PATH".into(), path));
    }
    // Drop variables that only make sense for the probing shell.
    vars.retain(|(k, _)| !matches!(k.as_str(), "SHLVL" | "_" | "OLDPWD" | "PWD" | "TERM_SESSION_ID"));
    for (k, v) in [
        ("TERM", "dumb"),
        ("NO_COLOR", "1"),
        ("CLICOLOR", "0"),
        ("PAGER", "cat"),
        ("GIT_PAGER", "cat"),
        ("GIT_TERMINAL_PROMPT", "0"),
        ("GCODE", "1"),
    ] {
        vars.retain(|(kk, _)| kk != k);
        vars.push((k.into(), v.into()));
    }
    vars
}

fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

impl JobManager {
    pub fn warm_up(self: &Arc<Self>) {
        let me = self.clone();
        std::thread::spawn(move || {
            let _ = me.env.get_or_init(resolve_login_env);
        });
    }

    fn env(&self) -> &Vec<(String, String)> {
        self.env.get_or_init(resolve_login_env)
    }

    pub fn list(&self, sid: &str) -> Vec<JobInfo> {
        let mut v: Vec<JobInfo> = self.jobs.lock().values().filter(|j| j.sid == sid).map(|j| j.info()).collect();
        v.sort_by_key(|j| j.started_at);
        v
    }

    pub fn get(&self, id: &str) -> Option<Arc<Job>> {
        self.jobs.lock().get(id).cloned()
    }

    pub fn full_output(&self, id: &str) -> Option<String> {
        let j = self.get(id)?;
        let (s, lost) = j.output_from(0);
        Some(if lost { format!("…（前面的输出过长，已丢弃）…\n{s}") } else { s })
    }

    pub fn kill(&self, id: &str) -> bool {
        match self.get(id) {
            Some(j) if j.running() => {
                j.kill();
                true
            }
            _ => false,
        }
    }

    pub fn kill_session(&self, sid: &str) {
        for j in self.jobs.lock().values().filter(|j| j.sid == sid) {
            if j.running() {
                j.kill();
            }
        }
    }

    pub fn kill_all(&self) {
        for j in self.jobs.lock().values() {
            if j.running() {
                j.kill();
            }
        }
    }

    pub fn spawn(
        self: &Arc<Self>,
        host: Arc<dyn ToolHost>,
        sid: &str,
        command: &str,
        cwd: &Path,
        timeout: Duration,
        background: bool,
    ) -> Result<Arc<Job>, String> {
        let n = self.counter.fetch_add(1, Ordering::SeqCst) + 1;
        let id = format!("j{n}");
        let cwd_file = std::env::temp_dir().join(format!("gcode-cwd-{}-{id}", std::process::id()));
        let script = format!(
            "cd -- {} 2>/dev/null || true\n{}\n__gcode_ec=$?\npwd -P > {} 2>/dev/null\nexit $__gcode_ec\n",
            sh_quote(&cwd.to_string_lossy()),
            command,
            sh_quote(&cwd_file.to_string_lossy())
        );
        let mut cmd = tokio::process::Command::new("/bin/zsh");
        cmd.arg("-c")
            .arg(&script)
            .env_clear()
            .envs(self.env().iter().cloned())
            .current_dir(if cwd.is_dir() { cwd.to_path_buf() } else { crate::core::paths::home_dir() })
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .kill_on_drop(false);
        let mut child = cmd.spawn().map_err(|e| format!("无法启动 zsh：{e}"))?;
        let job = Arc::new(Job {
            id: id.clone(),
            sid: sid.to_string(),
            command: command.to_string(),
            cwd: cwd.to_path_buf(),
            started_at: now_ms(),
            background,
            pgid: Mutex::new(child.id().map(|p| p as i32)),
            state: Mutex::new(JobState {
                status: JobStatus::Running,
                exit_code: None,
                ended_at: None,
                data: Vec::new(),
                dropped: 0,
                model_cursor: 0,
                pending_ui: String::new(),
            }),
            notify: Notify::new(),
        });
        self.jobs.lock().insert(id.clone(), job.clone());
        host.jobs_changed(sid, self.list(sid));

        let mut readers = Vec::new();
        for stream in [child.stdout.take().map(|s| Box::new(s) as Box<dyn tokio::io::AsyncRead + Unpin + Send>), child.stderr.take().map(|s| Box::new(s) as Box<dyn tokio::io::AsyncRead + Unpin + Send>)].into_iter().flatten() {
            let j = job.clone();
            readers.push(tokio::spawn(async move {
                let mut stream = stream;
                let mut buf = vec![0u8; 8192];
                loop {
                    match stream.read(&mut buf).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            j.append(&buf[..n]);
                            j.notify.notify_waiters();
                        }
                    }
                }
            }));
        }

        // UI output flusher.
        {
            let j = job.clone();
            let host = host.clone();
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_millis(150)).await;
                    let (chunk, done) = {
                        let mut s = j.state.lock();
                        (std::mem::take(&mut s.pending_ui), s.status != JobStatus::Running)
                    };
                    if !chunk.is_empty() {
                        host.job_output(&j.sid, &j.id, &chunk);
                    }
                    if done {
                        break;
                    }
                }
            });
        }

        // Waiter: exit status, timeout, cwd tracking.
        {
            let j = job.clone();
            let me = self.clone();
            tokio::spawn(async move {
                let status = tokio::select! {
                    s = child.wait() => s.ok(),
                    _ = tokio::time::sleep(timeout) => {
                        j.kill();
                        {
                            let mut s = j.state.lock();
                            s.status = JobStatus::TimedOut;
                        }
                        child.wait().await.ok()
                    }
                };
                for r in readers {
                    let _ = tokio::time::timeout(Duration::from_secs(2), r).await;
                }
                {
                    let mut s = j.state.lock();
                    if s.status == JobStatus::Running {
                        s.status = match status.and_then(|st| st.code()) {
                            Some(_) => JobStatus::Exited,
                            None => JobStatus::Killed,
                        };
                    }
                    s.exit_code = status.and_then(|st| st.code()).or_else(|| {
                        use std::os::unix::process::ExitStatusExt;
                        status.and_then(|st| st.signal()).map(|sig| 128 + sig)
                    });
                    s.ended_at = Some(now_ms());
                }
                if !j.background {
                    if let Ok(new_cwd) = std::fs::read_to_string(&cwd_file) {
                        let p = PathBuf::from(new_cwd.trim());
                        if p.is_dir() {
                            host.set_cwd(&j.sid, &p);
                        }
                    }
                }
                let _ = std::fs::remove_file(&cwd_file);
                j.notify.notify_waiters();
                host.jobs_changed(&j.sid, me.list(&j.sid));
            });
        }
        Ok(job)
    }
}

/// Wait until the job ends or `dur` elapses.
async fn wait_job(job: &Job, dur: Duration) {
    let deadline = tokio::time::Instant::now() + dur;
    while job.running() {
        let notified = job.notify.notified();
        if !job.running() {
            break;
        }
        if tokio::time::timeout_at(deadline, notified).await.is_err() {
            break;
        }
    }
}

fn status_line(job: &Job) -> String {
    let s = job.state.lock();
    match s.status {
        JobStatus::Running => {
            let secs = (now_ms() - job.started_at) / 1000;
            format!("命令仍在运行（job_id={}，已运行 {secs} 秒）。", job.id)
        }
        JobStatus::Exited => format!("退出码：{}", s.exit_code.unwrap_or(-1)),
        JobStatus::Killed => format!("命令已被结束（退出码 {}）。", s.exit_code.unwrap_or(-1)),
        JobStatus::TimedOut => "命令超过 timeout_seconds 上限，已被结束。".into(),
    }
}

/// Take output the model hasn't seen yet and advance its cursor.
fn take_model_output(job: &Job) -> String {
    let from = job.state.lock().model_cursor;
    let (text, lost) = job.output_from(from);
    job.state.lock().model_cursor = job.total_len();
    let clean = strip_ansi(&text);
    let mut out = truncate_middle(&clean, MODEL_OUTPUT_CHARS);
    if lost {
        out = format!("…（部分输出过长已丢弃）…\n{out}");
    }
    out
}

pub async fn bash(env: &ToolEnv, args: &Value) -> Outcome {
    let command = match require_str(args, "command") {
        Ok(c) if !c.trim().is_empty() => c.to_string(),
        Ok(_) => return Outcome::err("command 不能为空。"),
        Err(e) => return Outcome::err(e),
    };
    let default_timeout = env.jobs.default_timeout_secs.load(Ordering::Relaxed).max(30);
    let timeout = Duration::from_secs(arg_i64(args, "timeout_seconds").map(|t| t.clamp(5, 7200) as u64).unwrap_or(default_timeout));
    let background = arg_bool(args, "run_in_background").unwrap_or(false);
    let job = match env.jobs.spawn(env.host.clone(), &env.ctx.sid, &command, &env.ctx.cwd, timeout, background) {
        Ok(j) => j,
        Err(e) => return Outcome::err(e),
    };
    let wait = if background { Duration::from_millis(1500) } else { FOREGROUND_WAIT };
    wait_job(&job, wait).await;
    let running = job.running();
    let output = take_model_output(&job);
    let mut o = Outcome {
        job_id: Some(job.id.clone()),
        output: Some(job.output_from(0).0),
        ..Default::default()
    };
    if running {
        o.background = true;
        o.text = if background {
            format!(
                "已在后台启动（job_id={}）。到目前为止的输出：\n{}\n需要时用 bash_output(job_id=\"{}\") 查看输出，用 bash_kill 结束。",
                job.id,
                if output.is_empty() { "（暂无输出）".into() } else { output },
                job.id
            )
        } else {
            format!(
                "{}下面是到目前为止的输出。命令仍在后台继续运行，请调用 bash_output(job_id=\"{}\") 继续等待，不要重新启动这条命令。\n{}",
                status_line(&job),
                job.id,
                if output.is_empty() { "（暂无输出）".into() } else { output }
            )
        };
    } else {
        let code = job.state.lock().exit_code;
        o.exit_code = code;
        o.is_error = code.map(|c| c != 0).unwrap_or(true);
        o.text = format!("{}\n{}", status_line(&job), if output.is_empty() { "（无输出）".into() } else { output });
    }
    o
}

pub async fn bash_output(env: &ToolEnv, args: &Value) -> Outcome {
    let Some(id) = arg_str(args, "job_id") else { return Outcome::err("缺少 job_id") };
    let Some(job) = env.jobs.get(id).filter(|j| j.sid == env.ctx.sid) else {
        return Outcome::err(format!("找不到 job_id={id}（只能读取本会话启动的命令）。"));
    };
    let wait = args
        .get("wait_seconds")
        .and_then(Value::as_f64)
        .map(|s| Duration::from_secs_f64(s.clamp(0.0, MAX_WAIT.as_secs_f64())))
        .unwrap_or(Duration::from_secs(10));
    wait_job(&job, wait).await;
    let output = take_model_output(&job);
    let mut o = Outcome {
        job_id: Some(job.id.clone()),
        summary: Some(format!("读取 {} 的输出", job.id)),
        ..Default::default()
    };
    let running = job.running();
    o.background = running;
    o.exit_code = job.state.lock().exit_code;
    o.text = format!(
        "{}\n{}{}",
        status_line(&job),
        if output.is_empty() { "（没有新输出）".into() } else { output },
        if running { format!("\n可以继续调用 bash_output(job_id=\"{}\") 等待。", job.id) } else { String::new() }
    );
    o
}

pub async fn bash_kill(env: &ToolEnv, args: &Value) -> Outcome {
    let Some(id) = arg_str(args, "job_id") else { return Outcome::err("缺少 job_id") };
    let Some(job) = env.jobs.get(id).filter(|j| j.sid == env.ctx.sid) else {
        return Outcome::err(format!("找不到 job_id={id}。"));
    };
    if !job.running() {
        return Outcome::ok(format!("{} 已经结束。{}", id, status_line(&job)));
    }
    job.kill();
    wait_job(&job, Duration::from_secs(4)).await;
    Outcome::ok(format!("已发送结束信号。{}", status_line(&job)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ansi_is_stripped() {
        assert_eq!(strip_ansi("\x1b[31mred\x1b[0m ok\r"), "red ok");
    }

    #[test]
    fn quoting() {
        assert_eq!(sh_quote("a'b"), "'a'\\''b'");
    }
}
