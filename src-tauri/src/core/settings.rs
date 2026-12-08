//! Settings files.
//!
//! - `~/.gcode/settings.json`              global settings (UI, defaults, global permission rules)
//! - `<workspace>/.gcode/settings.json`    project permission rules (`{"permissions": {...}}`)
//! - `~/.gcode/mcp-token`                  bearer token for the local MCP endpoint (0600)

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use super::paths::home_dir;
use super::types::{PermissionRules, Settings};

pub fn gcode_dir() -> PathBuf {
    home_dir().join(".gcode")
}

pub fn settings_path() -> PathBuf {
    gcode_dir().join("settings.json")
}

pub fn db_path() -> PathBuf {
    gcode_dir().join("gcode.db")
}

pub fn logs_dir() -> PathBuf {
    gcode_dir().join("logs")
}

pub fn attachments_dir() -> PathBuf {
    gcode_dir().join("attachments")
}

pub fn tool_outputs_dir() -> PathBuf {
    gcode_dir().join("tool-outputs")
}

/// Write via a temp file + rename so a crash never leaves a truncated file.
pub fn atomic_write(path: &Path, bytes: &[u8], mode: Option<u32>) -> Result<()> {
    let dir = path.parent().context("路径没有父目录")?;
    fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(
        ".{}.tmp-{}",
        path.file_name().and_then(|s| s.to_str()).unwrap_or("file"),
        std::process::id()
    ));
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    if let Some(m) = mode {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(m))?;
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

pub fn load_settings() -> Settings {
    let p = settings_path();
    match fs::read(&p) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
            log::warn!("settings.json 解析失败，使用默认值: {e}");
            Settings::default()
        }),
        Err(_) => Settings::default(),
    }
}

pub fn save_settings(s: &Settings) -> Result<()> {
    atomic_write(&settings_path(), &serde_json::to_vec_pretty(s)?, Some(0o600))
}

#[derive(Serialize, Deserialize, Default, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct ProjectSettings {
    pub permissions: PermissionRules,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

pub fn project_settings_path(workspace: &Path) -> PathBuf {
    workspace.join(".gcode").join("settings.json")
}

pub fn load_project_settings(workspace: &Path) -> ProjectSettings {
    fs::read(project_settings_path(workspace))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Append an allow rule to the project settings (deduplicated).
pub fn add_project_allow_rule(workspace: &Path, rule: &str) -> Result<()> {
    let mut ps = load_project_settings(workspace);
    if !ps.permissions.allow.iter().any(|r| r == rule) {
        ps.permissions.allow.push(rule.to_string());
    }
    atomic_write(&project_settings_path(workspace), &serde_json::to_vec_pretty(&ps)?, None)
}

/// Load or create the MCP bearer token (256 bits, hex).
pub fn load_or_create_token() -> Result<String> {
    let p = gcode_dir().join("mcp-token");
    if let Ok(s) = fs::read_to_string(&p) {
        let t = s.trim().to_string();
        if t.len() >= 32 {
            return Ok(t);
        }
    }
    let bytes: [u8; 32] = rand::random();
    let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    atomic_write(&p, token.as_bytes(), Some(0o600))?;
    Ok(token)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_rules_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        add_project_allow_rule(dir.path(), "Bash(npm test:*)").unwrap();
        add_project_allow_rule(dir.path(), "Bash(npm test:*)").unwrap();
        let ps = load_project_settings(dir.path());
        assert_eq!(ps.permissions.allow, vec!["Bash(npm test:*)".to_string()]);
    }

    #[test]
    fn settings_defaults_fill_missing_fields() {
        let s: Settings = serde_json::from_str(r#"{"mcpPort": 5000}"#).unwrap();
        assert_eq!(s.mcp_port, 5000);
        assert!(s.quit_gemini_on_exit);
    }
}
