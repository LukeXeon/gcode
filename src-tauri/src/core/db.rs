//! SQLite persistence for sessions, turns, timeline items and file checkpoints.

use std::path::Path;

use anyhow::{Context, Result};
use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension, Row};
use rusqlite_migration::{Migrations, M};

use super::types::*;

const MIGRATIONS: &[&str] = &[r#"
CREATE TABLE sessions (
  id TEXT PRIMARY KEY,
  title TEXT NOT NULL,
  workspace TEXT NOT NULL,
  gemini_chat_id TEXT,
  model TEXT,
  mode TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  archived INTEGER NOT NULL DEFAULT 0,
  cwd TEXT,
  todos TEXT NOT NULL DEFAULT '[]'
);
CREATE TABLE turns (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
  idx INTEGER NOT NULL,
  user_text TEXT NOT NULL,
  status TEXT NOT NULL,
  model TEXT,
  started_at INTEGER NOT NULL,
  ended_at INTEGER,
  final_markdown TEXT,
  gemini_title TEXT,
  error TEXT,
  rewound INTEGER NOT NULL DEFAULT 0,
  sent_text TEXT
);
CREATE INDEX turns_session ON turns(session_id, idx);
CREATE TABLE items (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
  turn_id INTEGER,
  kind TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  data TEXT NOT NULL
);
CREATE INDEX items_session ON items(session_id, id);
CREATE TABLE checkpoints (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
  turn_id INTEGER NOT NULL,
  path TEXT NOT NULL,
  existed INTEGER NOT NULL,
  content BLOB,
  created_at INTEGER NOT NULL
);
CREATE INDEX checkpoints_session ON checkpoints(session_id, path, id);
"#];

/// Raw session row; runtime fields (status, pending approvals) are filled in by the app.
#[derive(Clone, Debug)]
pub struct SessionRow {
    pub id: String,
    pub title: String,
    pub workspace: String,
    pub gemini_chat_id: Option<String>,
    pub model: Option<String>,
    pub mode: PermissionMode,
    pub created_at: i64,
    pub updated_at: i64,
    pub archived: bool,
    pub cwd: Option<String>,
    pub todos: Vec<TodoItem>,
    pub turn_count: u32,
}

#[derive(Clone, Debug)]
pub struct Checkpoint {
    pub id: i64,
    pub turn_id: i64,
    pub path: String,
    pub existed: bool,
    pub content: Option<Vec<u8>>,
}

pub struct Db {
    conn: Mutex<Connection>,
}

fn session_from_row(r: &Row) -> rusqlite::Result<SessionRow> {
    let todos: String = r.get("todos")?;
    Ok(SessionRow {
        id: r.get("id")?,
        title: r.get("title")?,
        workspace: r.get("workspace")?,
        gemini_chat_id: r.get("gemini_chat_id")?,
        model: r.get("model")?,
        mode: PermissionMode::parse(&r.get::<_, String>("mode")?),
        created_at: r.get("created_at")?,
        updated_at: r.get("updated_at")?,
        archived: r.get::<_, i64>("archived")? != 0,
        cwd: r.get("cwd")?,
        todos: serde_json::from_str(&todos).unwrap_or_default(),
        turn_count: r.get::<_, i64>("turn_count").unwrap_or(0) as u32,
    })
}

fn turn_from_row(r: &Row) -> rusqlite::Result<TurnInfo> {
    Ok(TurnInfo {
        id: r.get("id")?,
        session_id: r.get("session_id")?,
        index: r.get::<_, i64>("idx")? as u32,
        user_text: r.get("user_text")?,
        status: TurnStatus::parse(&r.get::<_, String>("status")?),
        model: r.get("model")?,
        started_at: r.get("started_at")?,
        ended_at: r.get("ended_at")?,
        final_markdown: r.get("final_markdown")?,
        gemini_title: r.get("gemini_title")?,
        error: r.get("error")?,
        rewound: r.get::<_, i64>("rewound")? != 0,
    })
}

fn item_from_row(r: &Row) -> rusqlite::Result<Option<TimelineItem>> {
    let data: String = r.get("data")?;
    let Ok(data) = serde_json::from_str::<ItemData>(&data) else {
        return Ok(None);
    };
    Ok(Some(TimelineItem {
        id: r.get("id")?,
        session_id: r.get("session_id")?,
        turn_id: r.get("turn_id")?,
        created_at: r.get("created_at")?,
        data,
    }))
}

const SESSION_SELECT: &str = "SELECT s.*, (SELECT COUNT(*) FROM turns t WHERE t.session_id = s.id) AS turn_count FROM sessions s";

impl Db {
    pub fn open(path: &Path) -> Result<Db> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut conn = Connection::open(path).with_context(|| format!("打开数据库 {}", path.display()))?;
        Self::init(&mut conn)?;
        Ok(Db { conn: Mutex::new(conn) })
    }

    pub fn open_in_memory() -> Result<Db> {
        let mut conn = Connection::open_in_memory()?;
        Self::init(&mut conn)?;
        Ok(Db { conn: Mutex::new(conn) })
    }

    fn init(conn: &mut Connection) -> Result<()> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        let migrations = Migrations::new(MIGRATIONS.iter().map(|s| M::up(s)).collect());
        migrations.to_latest(conn).context("数据库迁移失败")?;
        Ok(())
    }

    // ---- sessions ----

    pub fn insert_session(&self, s: &SessionRow) -> Result<()> {
        self.conn.lock().execute(
            "INSERT INTO sessions (id, title, workspace, gemini_chat_id, model, mode, created_at, updated_at, archived, cwd, todos)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                s.id,
                s.title,
                s.workspace,
                s.gemini_chat_id,
                s.model,
                s.mode.as_str(),
                s.created_at,
                s.updated_at,
                s.archived as i64,
                s.cwd,
                serde_json::to_string(&s.todos)?
            ],
        )?;
        Ok(())
    }

    pub fn get_session(&self, id: &str) -> Result<Option<SessionRow>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare_cached(&format!("{SESSION_SELECT} WHERE s.id = ?1"))?;
        Ok(stmt.query_row([id], session_from_row).optional()?)
    }

    pub fn find_session_by_chat(&self, chat_id: &str) -> Result<Option<SessionRow>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare_cached(&format!("{SESSION_SELECT} WHERE s.gemini_chat_id = ?1"))?;
        Ok(stmt.query_row([chat_id], session_from_row).optional()?)
    }

    pub fn list_sessions(&self) -> Result<Vec<SessionRow>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare_cached(&format!("{SESSION_SELECT} ORDER BY s.updated_at DESC"))?;
        let rows = stmt.query_map([], session_from_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn update_session(&self, s: &SessionRow) -> Result<()> {
        self.conn.lock().execute(
            "UPDATE sessions SET title=?2, workspace=?3, gemini_chat_id=?4, model=?5, mode=?6, updated_at=?7, archived=?8, cwd=?9, todos=?10 WHERE id=?1",
            params![
                s.id,
                s.title,
                s.workspace,
                s.gemini_chat_id,
                s.model,
                s.mode.as_str(),
                s.updated_at,
                s.archived as i64,
                s.cwd,
                serde_json::to_string(&s.todos)?
            ],
        )?;
        Ok(())
    }

    pub fn touch_session(&self, id: &str) -> Result<()> {
        self.conn
            .lock()
            .execute("UPDATE sessions SET updated_at=?2 WHERE id=?1", params![id, now_ms()])?;
        Ok(())
    }

    pub fn delete_session(&self, id: &str) -> Result<()> {
        self.conn.lock().execute("DELETE FROM sessions WHERE id=?1", [id])?;
        Ok(())
    }

    // ---- turns ----

    pub fn insert_turn(&self, session_id: &str, user_text: &str, model: Option<&str>) -> Result<TurnInfo> {
        let conn = self.conn.lock();
        let idx: i64 = conn.query_row(
            "SELECT COALESCE(MAX(idx), 0) + 1 FROM turns WHERE session_id=?1",
            [session_id],
            |r| r.get(0),
        )?;
        let now = now_ms();
        conn.execute(
            "INSERT INTO turns (session_id, idx, user_text, status, model, started_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![session_id, idx, user_text, TurnStatus::Queued.as_str(), model, now],
        )?;
        let id = conn.last_insert_rowid();
        Ok(TurnInfo {
            id,
            session_id: session_id.to_string(),
            index: idx as u32,
            user_text: user_text.to_string(),
            status: TurnStatus::Queued,
            model: model.map(str::to_string),
            started_at: now,
            ended_at: None,
            final_markdown: None,
            gemini_title: None,
            error: None,
            rewound: false,
        })
    }

    pub fn update_turn(&self, t: &TurnInfo) -> Result<()> {
        self.conn.lock().execute(
            "UPDATE turns SET status=?2, model=?3, ended_at=?4, final_markdown=?5, gemini_title=?6, error=?7, rewound=?8 WHERE id=?1",
            params![
                t.id,
                t.status.as_str(),
                t.model,
                t.ended_at,
                t.final_markdown,
                t.gemini_title,
                t.error,
                t.rewound as i64
            ],
        )?;
        Ok(())
    }

    pub fn set_turn_sent_text(&self, id: i64, text: &str) -> Result<()> {
        self.conn.lock().execute("UPDATE turns SET sent_text=?2 WHERE id=?1", params![id, text])?;
        Ok(())
    }

    pub fn set_turn_started_at(&self, id: i64, started_at: i64) -> Result<()> {
        self.conn.lock().execute("UPDATE turns SET started_at=?2 WHERE id=?1", params![id, started_at])?;
        Ok(())
    }

    pub fn delete_turn(&self, id: i64) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute("DELETE FROM items WHERE turn_id=?1", [id])?;
        conn.execute("DELETE FROM turns WHERE id=?1", [id])?;
        Ok(())
    }

    pub fn get_turn_sent_text(&self, id: i64) -> Result<Option<String>> {
        let conn = self.conn.lock();
        Ok(conn.query_row("SELECT sent_text FROM turns WHERE id=?1", [id], |r| r.get(0)).optional()?.flatten())
    }

    /// Whether GCode has already sent a message (with the full session header) in this session.
    pub fn session_has_sent(&self, session_id: &str) -> Result<bool> {
        let conn = self.conn.lock();
        let n: i64 = conn.query_row(
            "SELECT COUNT(*) FROM turns WHERE session_id=?1 AND sent_text IS NOT NULL",
            [session_id],
            |r| r.get(0),
        )?;
        Ok(n > 0)
    }

    pub fn set_turns_rewound_from(&self, session_id: &str, min_idx: u32) -> Result<()> {
        self.conn.lock().execute(
            "UPDATE turns SET rewound=1 WHERE session_id=?1 AND idx>=?2",
            params![session_id, min_idx as i64],
        )?;
        Ok(())
    }

    pub fn get_turn(&self, id: i64) -> Result<Option<TurnInfo>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare_cached("SELECT * FROM turns WHERE id=?1")?;
        Ok(stmt.query_row([id], turn_from_row).optional()?)
    }

    pub fn list_turns(&self, session_id: &str) -> Result<Vec<TurnInfo>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare_cached("SELECT * FROM turns WHERE session_id=?1 ORDER BY idx")?;
        let rows = stmt.query_map([session_id], turn_from_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Turns left in an active state by a previous run (crash, quit mid-turn).
    pub fn list_active_turns(&self) -> Result<Vec<TurnInfo>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare_cached(
            "SELECT * FROM turns WHERE status IN ('queued','sending','running','awaitingApproval') ORDER BY id",
        )?;
        let rows = stmt.query_map([], turn_from_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    // ---- items ----

    pub fn insert_item(&self, session_id: &str, turn_id: Option<i64>, data: &ItemData) -> Result<TimelineItem> {
        let conn = self.conn.lock();
        let now = now_ms();
        conn.execute(
            "INSERT INTO items (session_id, turn_id, kind, created_at, data) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![session_id, turn_id, data.kind(), now, serde_json::to_string(data)?],
        )?;
        Ok(TimelineItem {
            id: conn.last_insert_rowid(),
            session_id: session_id.to_string(),
            turn_id,
            created_at: now,
            data: data.clone(),
        })
    }

    pub fn update_item(&self, item: &TimelineItem) -> Result<()> {
        self.conn.lock().execute(
            "UPDATE items SET data=?2, kind=?3 WHERE id=?1",
            params![item.id, serde_json::to_string(&item.data)?, item.data.kind()],
        )?;
        Ok(())
    }

    pub fn get_item(&self, id: i64) -> Result<Option<TimelineItem>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare_cached("SELECT * FROM items WHERE id=?1")?;
        Ok(stmt.query_row([id], item_from_row).optional()?.flatten())
    }

    pub fn list_items(&self, session_id: &str) -> Result<Vec<TimelineItem>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare_cached("SELECT * FROM items WHERE session_id=?1 ORDER BY id")?;
        let rows = stmt.query_map([session_id], item_from_row)?;
        let mut out = Vec::new();
        for r in rows {
            if let Some(item) = r? {
                out.push(item);
            }
        }
        Ok(out)
    }

    pub fn list_items_of_kind(&self, session_id: &str, kind: &str) -> Result<Vec<TimelineItem>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare_cached("SELECT * FROM items WHERE session_id=?1 AND kind=?2 ORDER BY id")?;
        let rows = stmt.query_map(params![session_id, kind], item_from_row)?;
        let mut out = Vec::new();
        for r in rows {
            if let Some(item) = r? {
                out.push(item);
            }
        }
        Ok(out)
    }

    // ---- checkpoints ----

    pub fn insert_checkpoint(
        &self,
        session_id: &str,
        turn_id: i64,
        path: &str,
        content: Option<&[u8]>,
    ) -> Result<i64> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO checkpoints (session_id, turn_id, path, existed, content, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![session_id, turn_id, path, content.is_some() as i64, content, now_ms()],
        )?;
        Ok(conn.last_insert_rowid())
    }

    /// Whether `path` already has a checkpoint in this turn (only the first pre-image matters).
    pub fn has_checkpoint(&self, session_id: &str, turn_id: i64, path: &str) -> Result<bool> {
        let conn = self.conn.lock();
        let n: i64 = conn.query_row(
            "SELECT COUNT(*) FROM checkpoints WHERE session_id=?1 AND turn_id=?2 AND path=?3",
            params![session_id, turn_id, path],
            |r| r.get(0),
        )?;
        Ok(n > 0)
    }

    pub fn list_checkpoints(&self, session_id: &str) -> Result<Vec<Checkpoint>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare_cached(
            "SELECT id, turn_id, path, existed, content FROM checkpoints WHERE session_id=?1 ORDER BY id",
        )?;
        let rows = stmt.query_map([session_id], |r| {
            Ok(Checkpoint {
                id: r.get(0)?,
                turn_id: r.get(1)?,
                path: r.get(2)?,
                existed: r.get::<_, i64>(3)? != 0,
                content: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn delete_checkpoints_from(&self, session_id: &str, min_turn_id: i64, path: Option<&str>) -> Result<()> {
        let conn = self.conn.lock();
        match path {
            Some(p) => conn.execute(
                "DELETE FROM checkpoints WHERE session_id=?1 AND turn_id>=?2 AND path=?3",
                params![session_id, min_turn_id, p],
            )?,
            None => conn.execute(
                "DELETE FROM checkpoints WHERE session_id=?1 AND turn_id>=?2",
                params![session_id, min_turn_id],
            )?,
        };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_session(id: &str) -> SessionRow {
        SessionRow {
            id: id.into(),
            title: "t".into(),
            workspace: "/tmp/w".into(),
            gemini_chat_id: None,
            model: None,
            mode: PermissionMode::Ask,
            created_at: 1,
            updated_at: 1,
            archived: false,
            cwd: None,
            todos: vec![],
            turn_count: 0,
        }
    }

    #[test]
    fn session_turn_item_roundtrip() {
        let db = Db::open_in_memory().unwrap();
        db.insert_session(&sample_session("s_1")).unwrap();
        let t = db.insert_turn("s_1", "hello", Some("Neon")).unwrap();
        assert_eq!(t.index, 1);
        let t2 = db.insert_turn("s_1", "again", None).unwrap();
        assert_eq!(t2.index, 2);
        let item = db
            .insert_item("s_1", Some(t.id), &ItemData::UserMessage { text: "hello".into(), images: vec![] })
            .unwrap();
        let items = db.list_items("s_1").unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, item.id);
        let s = db.get_session("s_1").unwrap().unwrap();
        assert_eq!(s.turn_count, 2);
        assert_eq!(db.list_active_turns().unwrap().len(), 2);
    }

    #[test]
    fn checkpoints_and_cascade() {
        let db = Db::open_in_memory().unwrap();
        db.insert_session(&sample_session("s_2")).unwrap();
        let t = db.insert_turn("s_2", "x", None).unwrap();
        db.insert_checkpoint("s_2", t.id, "/tmp/a", Some(b"old")).unwrap();
        db.insert_checkpoint("s_2", t.id, "/tmp/b", None).unwrap();
        assert!(db.has_checkpoint("s_2", t.id, "/tmp/a").unwrap());
        let cps = db.list_checkpoints("s_2").unwrap();
        assert_eq!(cps.len(), 2);
        assert!(!cps[1].existed);
        db.delete_session("s_2").unwrap();
        assert!(db.list_checkpoints("s_2").unwrap().is_empty());
    }
}
