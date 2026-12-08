//! Checkpoint-based change tracking: changed-file list, diffs, rewind and revert, plus the
//! fuzzy file search used for @-mentions.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::Result;
use parking_lot::Mutex;

use crate::core::db::{Checkpoint, Db};
use crate::core::paths;
use crate::core::types::{ChangeKind, ChangedFile};
use crate::mcp::tools::fs::unified_diff;

fn read_text(p: &Path) -> Option<String> {
    let bytes = std::fs::read(p).ok()?;
    if bytes.iter().take(8192).any(|b| *b == 0) {
        return None;
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// First checkpoint (the pre-image) per path, plus the last turn that touched it.
fn first_images(cps: &[Checkpoint]) -> BTreeMap<String, (&Checkpoint, i64)> {
    let mut m: BTreeMap<String, (&Checkpoint, i64)> = BTreeMap::new();
    for c in cps {
        m.entry(c.path.clone()).and_modify(|e| e.1 = e.1.max(c.turn_id)).or_insert((c, c.turn_id));
    }
    m
}

pub fn changed_files(db: &Db, sid: &str, workspace: &Path) -> Result<Vec<ChangedFile>> {
    let cps = db.list_checkpoints(sid)?;
    let mut out = Vec::new();
    for (path, (cp, last_turn)) in first_images(&cps) {
        let p = PathBuf::from(&path);
        let exists = p.exists();
        let kind = match (cp.existed, exists) {
            (false, true) => ChangeKind::Added,
            (true, false) => ChangeKind::Deleted,
            (false, false) => continue,
            (true, true) => ChangeKind::Modified,
        };
        let old = cp.content.as_deref().map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default();
        let new = if exists { read_text(&p).unwrap_or_default() } else { String::new() };
        if kind == ChangeKind::Modified && old == new {
            continue;
        }
        let d = unified_diff(&old, &new, &paths::display_rel(&p, workspace));
        out.push(ChangedFile { path, kind, additions: d.additions, deletions: d.deletions, last_turn_id: last_turn });
    }
    Ok(out)
}

pub fn file_diff(db: &Db, sid: &str, workspace: &Path, path: &str) -> Result<String> {
    let cps = db.list_checkpoints(sid)?;
    let Some(cp) = cps.iter().find(|c| c.path == path) else {
        return Ok(String::new());
    };
    let old = cp.content.as_deref().map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default();
    let new = read_text(Path::new(path)).unwrap_or_default();
    Ok(unified_diff(&old, &new, &paths::display_rel(Path::new(path), workspace)).text)
}

fn restore(cp: &Checkpoint) -> Result<()> {
    let p = Path::new(&cp.path);
    if cp.existed {
        if let Some(dir) = p.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(p, cp.content.as_deref().unwrap_or_default())?;
    } else if p.exists() {
        std::fs::remove_file(p)?;
    }
    Ok(())
}

/// Restore every file touched in turns with id >= `from_turn_id` to its state before that turn.
pub fn rewind(db: &Db, sid: &str, from_turn_id: i64) -> Result<Vec<String>> {
    let cps: Vec<Checkpoint> = db.list_checkpoints(sid)?.into_iter().filter(|c| c.turn_id >= from_turn_id).collect();
    let mut restored = Vec::new();
    for (path, (cp, _)) in first_images(&cps) {
        restore(cp)?;
        restored.push(path);
    }
    db.delete_checkpoints_from(sid, from_turn_id, None)?;
    Ok(restored)
}

pub fn revert_file(db: &Db, sid: &str, path: &str) -> Result<()> {
    let cps = db.list_checkpoints(sid)?;
    let Some(cp) = cps.iter().find(|c| c.path == path) else {
        anyhow::bail!("本会话没有修改过这个文件");
    };
    restore(cp)?;
    db.delete_checkpoints_from(sid, i64::MIN, Some(path))?;
    Ok(())
}

/// Cached file lists per workspace for @-mention search.
#[derive(Default)]
pub struct FileIndex {
    cache: Mutex<HashMap<PathBuf, (Instant, std::sync::Arc<Vec<String>>)>>,
}

impl FileIndex {
    fn list(&self, root: &Path) -> std::sync::Arc<Vec<String>> {
        if let Some((t, v)) = self.cache.lock().get(root) {
            if t.elapsed() < Duration::from_secs(20) {
                return v.clone();
            }
        }
        let mut files = Vec::new();
        let walker = ignore::WalkBuilder::new(root)
            .hidden(false)
            .git_ignore(true)
            .filter_entry(|e| e.file_name() != ".git" && e.file_name() != "node_modules")
            .build();
        for e in walker.flatten() {
            if e.depth() == 0 {
                continue;
            }
            if let Ok(rel) = e.path().strip_prefix(root) {
                let mut s = rel.to_string_lossy().into_owned();
                if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                    s.push('/');
                }
                files.push(s);
            }
            if files.len() > 50_000 {
                break;
            }
        }
        let v = std::sync::Arc::new(files);
        self.cache.lock().insert(root.to_path_buf(), (Instant::now(), v.clone()));
        v
    }

    pub fn search(&self, root: &Path, query: &str, limit: usize) -> Vec<String> {
        use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
        use nucleo_matcher::{Config, Matcher, Utf32Str};
        let files = self.list(root);
        if query.trim().is_empty() {
            return files.iter().filter(|f| !f.contains('/') || f.matches('/').count() == 1 && f.ends_with('/')).take(limit).cloned().collect();
        }
        let mut matcher = Matcher::new(Config::DEFAULT.match_paths());
        let pattern = Pattern::parse(query, CaseMatching::Smart, Normalization::Smart);
        let mut buf = Vec::new();
        let mut scored: Vec<(u32, &String)> = files
            .iter()
            .filter_map(|f| pattern.score(Utf32Str::new(f, &mut buf), &mut matcher).map(|s| (s, f)))
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.len().cmp(&b.1.len())));
        scored.into_iter().take(limit).map(|(_, f)| f.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::db::SessionRow;
    use crate::core::types::PermissionMode;

    #[test]
    fn rewind_and_changes() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let db = Db::open_in_memory().unwrap();
        db.insert_session(&SessionRow {
            id: "s".into(),
            title: "t".into(),
            workspace: ws.to_string_lossy().into(),
            gemini_chat_id: None,
            model: None,
            mode: PermissionMode::Ask,
            created_at: 0,
            updated_at: 0,
            archived: false,
            cwd: None,
            todos: vec![],
            turn_count: 0,
        })
        .unwrap();
        let t1 = db.insert_turn("s", "a", None).unwrap();
        let t2 = db.insert_turn("s", "b", None).unwrap();
        let a = ws.join("a.txt");
        let b = ws.join("b.txt");
        std::fs::write(&a, "one\n").unwrap();
        // turn 1 modifies a, turn 2 creates b and modifies a again
        db.insert_checkpoint("s", t1.id, &a.to_string_lossy(), Some(b"one\n")).unwrap();
        std::fs::write(&a, "two\n").unwrap();
        db.insert_checkpoint("s", t2.id, &a.to_string_lossy(), Some(b"two\n")).unwrap();
        db.insert_checkpoint("s", t2.id, &b.to_string_lossy(), None).unwrap();
        std::fs::write(&a, "three\n").unwrap();
        std::fs::write(&b, "new\n").unwrap();
        let ch = changed_files(&db, "s", ws).unwrap();
        assert_eq!(ch.len(), 2);
        let restored = rewind(&db, "s", t2.id).unwrap();
        assert_eq!(restored.len(), 2);
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "two\n");
        assert!(!b.exists());
        revert_file(&db, "s", &a.to_string_lossy()).unwrap();
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "one\n");
    }

    #[test]
    fn fuzzy_search() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src/components")).unwrap();
        std::fs::write(dir.path().join("src/components/Timeline.tsx"), "").unwrap();
        std::fs::write(dir.path().join("README.md"), "").unwrap();
        let idx = FileIndex::default();
        let r = idx.search(dir.path(), "timel", 5);
        assert_eq!(r.first().map(String::as_str), Some("src/components/Timeline.tsx"));
    }
}
