//! Registers GCode's MCP endpoint with Gemini via `~/.gemini/config/mcp_config.json`.
//!
//! The file is shared with the Antigravity CLI, so only the `gcode` entry is touched and the
//! original is backed up before the first change.

use std::path::PathBuf;

use anyhow::{Context, Result};
use serde_json::{json, Map, Value};

use crate::core::paths::home_dir;
use crate::core::prompt::SERVER_NAME;
use crate::core::settings::{atomic_write, gcode_dir};

pub fn mcp_config_path() -> PathBuf {
    home_dir().join(".gemini").join("config").join("mcp_config.json")
}

pub fn desired_entry(port: u16, token: &str, description: &str) -> Value {
    json!({
        "serverUrl": format!("http://127.0.0.1:{port}/mcp"),
        "headers": { "Authorization": format!("Bearer {token}") },
        "description": description,
    })
}

fn read_config() -> Result<Map<String, Value>> {
    let p = mcp_config_path();
    let text = match std::fs::read_to_string(&p) {
        Ok(t) => t,
        Err(_) => return Ok(Map::new()),
    };
    if text.trim().is_empty() {
        return Ok(Map::new());
    }
    match serde_json::from_str::<Value>(&text) {
        Ok(Value::Object(m)) => Ok(m),
        Ok(_) | Err(_) => {
            // Never overwrite a file we cannot parse without keeping a copy.
            backup("unparseable")?;
            Ok(Map::new())
        }
    }
}

fn backup(tag: &str) -> Result<()> {
    let p = mcp_config_path();
    if !p.exists() {
        return Ok(());
    }
    let dir = gcode_dir().join("backups");
    std::fs::create_dir_all(&dir)?;
    let name = format!("mcp_config.{}.{}.json", tag, chrono::Local::now().format("%Y%m%d-%H%M%S"));
    std::fs::copy(&p, dir.join(name)).context("备份 mcp_config.json 失败")?;
    Ok(())
}

/// Make sure the `gcode` entry matches. Returns true when the file changed
/// (Gemini must then be restarted to pick up the new tool list).
pub fn ensure_registered(port: u16, token: &str, description: &str) -> Result<bool> {
    let mut root = read_config()?;
    let want = desired_entry(port, token, description);
    let servers = root.entry("mcpServers").or_insert_with(|| Value::Object(Map::new()));
    if !servers.is_object() {
        *servers = Value::Object(Map::new());
    }
    let servers = servers.as_object_mut().unwrap();
    if servers.get(SERVER_NAME) == Some(&want) {
        return Ok(false);
    }
    let backups = gcode_dir().join("backups");
    let first_change = !backups.exists() || std::fs::read_dir(&backups).map(|mut d| d.next().is_none()).unwrap_or(true);
    if first_change {
        backup("original")?;
    }
    servers.insert(SERVER_NAME.to_string(), want);
    let text = serde_json::to_string_pretty(&Value::Object(root))?;
    atomic_write(&mcp_config_path(), text.as_bytes(), Some(0o600))?;
    Ok(true)
}

pub fn is_registered(port: u16) -> bool {
    read_config()
        .ok()
        .and_then(|m| m.get("mcpServers")?.get(SERVER_NAME)?.get("serverUrl")?.as_str().map(str::to_string))
        .map(|u| u == format!("http://127.0.0.1:{port}/mcp"))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entry_shape() {
        let e = desired_entry(47821, "abc", "desc");
        assert_eq!(e["serverUrl"], "http://127.0.0.1:47821/mcp");
        assert_eq!(e["headers"]["Authorization"], "Bearer abc");
    }
}
