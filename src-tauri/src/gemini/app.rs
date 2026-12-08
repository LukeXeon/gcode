//! Gemini.app process control: locate, launch hidden, hide/unhide, quit.
//!
//! Process discovery uses libproc (executable path) instead of NSRunningApplication's lists,
//! which are only refreshed on the main run loop and go stale on the driver thread.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::{Duration, Instant};

use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication};

use super::ax::El;

pub const BUNDLE_ID: &str = "com.google.GeminiMacOS";

static LAST_PID: AtomicI32 = AtomicI32::new(0);

pub fn app_path() -> Option<PathBuf> {
    let default = PathBuf::from("/Applications/Gemini.app");
    if default.join("Contents/Info.plist").exists() {
        return Some(default);
    }
    let home = crate::core::paths::home_dir().join("Applications/Gemini.app");
    if home.join("Contents/Info.plist").exists() {
        return Some(home);
    }
    // Fall back to Spotlight.
    let out = Command::new("/usr/bin/mdfind")
        .arg(format!("kMDItemCFBundleIdentifier == '{BUNDLE_ID}'"))
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(PathBuf::from)
        .find(|p| p.extension().map(|e| e == "app").unwrap_or(false) && p.join("Contents/Info.plist").exists())
}

pub fn version(app: &Path) -> Option<String> {
    let v = plist::Value::from_file(app.join("Contents/Info.plist")).ok()?;
    v.as_dictionary()?.get("CFBundleShortVersionString")?.as_string().map(str::to_string)
}

fn executable(app: &Path) -> PathBuf {
    let name = plist::Value::from_file(app.join("Contents/Info.plist"))
        .ok()
        .and_then(|v| v.as_dictionary()?.get("CFBundleExecutable")?.as_string().map(str::to_string))
        .unwrap_or_else(|| "Gemini".into());
    app.join("Contents/MacOS").join(name)
}

fn pid_path(pid: i32) -> Option<String> {
    let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let n = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr() as *mut libc::c_void, buf.len() as u32) };
    if n <= 0 {
        return None;
    }
    buf.truncate(n as usize);
    String::from_utf8(buf).ok()
}

fn alive(pid: i32) -> bool {
    pid > 0 && unsafe { libc::kill(pid, 0) } == 0
}

fn scan(exe: &Path) -> Option<i32> {
    let want = exe.to_string_lossy();
    let mut pids = vec![0i32; 8192];
    let n = unsafe { libc::proc_listallpids(pids.as_mut_ptr() as *mut libc::c_void, (pids.len() * 4) as i32) };
    if n <= 0 {
        return None;
    }
    pids.truncate(n as usize);
    pids.into_iter().filter(|p| *p > 0).find(|p| pid_path(*p).as_deref() == Some(&*want))
}

/// PID of the running Gemini main process.
pub fn pid() -> Option<i32> {
    let app = app_path()?;
    let exe = executable(&app);
    let last = LAST_PID.load(Ordering::Relaxed);
    if alive(last) && pid_path(last).map(|p| Path::new(&p) == exe).unwrap_or(false) {
        return Some(last);
    }
    let found = scan(&exe);
    LAST_PID.store(found.unwrap_or(0), Ordering::Relaxed);
    found
}

pub fn is_running() -> bool {
    pid().is_some()
}

fn running_app() -> Option<objc2::rc::Retained<NSRunningApplication>> {
    NSRunningApplication::runningApplicationWithProcessIdentifier(pid()?)
}

pub fn is_hidden() -> bool {
    pid().and_then(|p| El::app(p).bool_attr("AXHidden")).unwrap_or(false)
}

pub fn hide() -> bool {
    match pid() {
        Some(p) => El::app(p).set_bool("AXHidden", true).is_ok() || running_app().map(|a| a.hide()).unwrap_or(false),
        None => false,
    }
}

pub fn unhide_and_activate() -> bool {
    let Some(p) = pid() else { return false };
    let _ = El::app(p).set_bool("AXHidden", false);
    match running_app() {
        Some(a) => {
            a.unhide();
            a.activateWithOptions(NSApplicationActivationOptions::ActivateAllWindows)
        }
        None => false,
    }
}

/// Launch Gemini in the background without activating it (`open -g -j`).
pub fn launch_hidden() -> Result<(), String> {
    let st = Command::new("/usr/bin/open")
        .args(["-g", "-j", "-b", BUNDLE_ID])
        .status()
        .map_err(|e| format!("无法启动 Gemini：{e}"))?;
    if !st.success() {
        return Err(format!("open 启动 Gemini 失败（{st}）"));
    }
    Ok(())
}

pub fn open_url_background(url: &str) -> Result<(), String> {
    let st = Command::new("/usr/bin/open")
        .args(["-g", url])
        .status()
        .map_err(|e| format!("open 失败：{e}"))?;
    if st.success() {
        Ok(())
    } else {
        Err(format!("open {url} 失败"))
    }
}

/// Quit Gemini politely; force it after `grace`.
pub fn quit(grace: Duration) -> bool {
    let Some(p) = pid() else { return true };
    match running_app() {
        Some(a) => {
            a.terminate();
        }
        None => unsafe {
            libc::kill(p, libc::SIGTERM);
        },
    }
    let start = Instant::now();
    while start.elapsed() < grace {
        if !alive(p) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    match running_app() {
        Some(a) => {
            a.forceTerminate();
        }
        None => unsafe {
            libc::kill(p, libc::SIGKILL);
        },
    }
    std::thread::sleep(Duration::from_millis(500));
    !alive(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_process_path_resolves() {
        let me = std::process::id() as i32;
        assert!(alive(me));
        assert!(pid_path(me).is_some());
    }
}
