//! Path helpers: resolve model-supplied paths against a session cwd and test workspace containment.

use std::path::{Component, Path, PathBuf};

pub fn home_dir() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"))
}

pub fn expand_tilde(p: &str) -> PathBuf {
    if p == "~" {
        return home_dir();
    }
    if let Some(rest) = p.strip_prefix("~/") {
        return home_dir().join(rest);
    }
    PathBuf::from(p)
}

/// Lexically normalize: remove `.`, resolve `..`, without touching the filesystem.
pub fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    if out.as_os_str().is_empty() {
        out.push("/");
    }
    out
}

/// Resolve a path the model gave us. Relative paths are taken relative to `cwd`.
pub fn resolve(input: &str, cwd: &Path) -> PathBuf {
    let trimmed = input.trim();
    let p = expand_tilde(trimmed);
    let abs = if p.is_absolute() { p } else { cwd.join(p) };
    normalize(&abs)
}

/// Canonicalize the deepest existing ancestor so symlinks (e.g. /tmp → /private/tmp) compare correctly.
pub fn canonical_best_effort(p: &Path) -> PathBuf {
    if let Ok(c) = p.canonicalize() {
        return c;
    }
    let mut tail = Vec::new();
    let mut cur = p.to_path_buf();
    while let Some(parent) = cur.parent().map(Path::to_path_buf) {
        if let Some(name) = cur.file_name() {
            tail.push(name.to_os_string());
        }
        if let Ok(c) = parent.canonicalize() {
            let mut out = c;
            for n in tail.iter().rev() {
                out.push(n);
            }
            return out;
        }
        cur = parent;
    }
    p.to_path_buf()
}

pub fn is_inside(path: &Path, root: &Path) -> bool {
    let p = canonical_best_effort(path);
    let r = canonical_best_effort(root);
    p.starts_with(&r)
}

/// Display a path relative to the workspace when possible.
pub fn display_rel(path: &Path, root: &Path) -> String {
    match path.strip_prefix(root) {
        Ok(rel) if !rel.as_os_str().is_empty() => rel.to_string_lossy().into_owned(),
        _ => {
            let home = home_dir();
            match path.strip_prefix(&home) {
                Ok(rel) => format!("~/{}", rel.to_string_lossy()),
                Err(_) => path.to_string_lossy().into_owned(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_relative_and_dots() {
        let cwd = Path::new("/a/b");
        assert_eq!(resolve("c/../d.txt", cwd), PathBuf::from("/a/b/d.txt"));
        assert_eq!(resolve("/x/./y", cwd), PathBuf::from("/x/y"));
        assert_eq!(resolve("../../..", cwd), PathBuf::from("/"));
    }

    #[test]
    fn inside_checks() {
        assert!(is_inside(Path::new("/a/b/c"), Path::new("/a/b")));
        assert!(!is_inside(Path::new("/a/bc"), Path::new("/a/b")));
    }
}
