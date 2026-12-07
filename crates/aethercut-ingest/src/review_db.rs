//! Persistent SQLite-WAL store for Human Review Comments & Transcripts
//! shared between the Firefox Web-Inspector (M7) and MCP `review.*` tools.

use aethercut_inference::Transcript;
use aethercut_ir::Tick;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use std::path::Path;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewComment {
    pub id: String,
    pub tick: Tick,
    /// Normalized canvas X coordinate `[0.0..1.0]`.
    pub x_norm: f32,
    /// Normalized canvas Y coordinate `[0.0..1.0]`.
    pub y_norm: f32,
    pub text: String,
    pub author: String,
    pub resolved: bool,
    pub created_unix_ms: i64,
}

pub struct IngestDb {
    conn: Connection,
}

impl IngestDb {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, rusqlite::Error> {
        if let Some(parent) = path.as_ref().parent() {
            if !parent.as_os_str().is_empty() {
                let _ = std::fs::create_dir_all(parent);
            }
        }
        let conn = Connection::open(path)?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Self, rusqlite::Error> {
        let conn = Connection::open_in_memory()?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> Result<Self, rusqlite::Error> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS review_comments (
                id TEXT PRIMARY KEY,
                tick INTEGER NOT NULL,
                x_norm REAL NOT NULL,
                y_norm REAL NOT NULL,
                text TEXT NOT NULL,
                author TEXT NOT NULL,
                resolved INTEGER NOT NULL DEFAULT 0,
                created_unix_ms INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS transcripts (
                asset_id TEXT PRIMARY KEY,
                json TEXT NOT NULL
            );",
        )?;
        Ok(Self { conn })
    }

    pub fn add_comment(
        &self,
        tick: Tick,
        x_norm: f32,
        y_norm: f32,
        text: &str,
        author: &str,
    ) -> Result<ReviewComment, rusqlite::Error> {
        let id = Uuid::new_v4().to_string();
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let c = ReviewComment {
            id: id.clone(),
            tick,
            x_norm: x_norm.clamp(0.0, 1.0),
            y_norm: y_norm.clamp(0.0, 1.0),
            text: text.to_string(),
            author: author.to_string(),
            resolved: false,
            created_unix_ms: now_ms,
        };
        self.conn.execute(
            "INSERT INTO review_comments (id, tick, x_norm, y_norm, text, author, resolved, created_unix_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, ?7)",
            params![c.id, c.tick, c.x_norm, c.y_norm, c.text, c.author, c.created_unix_ms],
        )?;
        Ok(c)
    }

    pub fn list_comments(&self, only_open: bool) -> Result<Vec<ReviewComment>, rusqlite::Error> {
        let sql = if only_open {
            "SELECT id, tick, x_norm, y_norm, text, author, resolved, created_unix_ms
             FROM review_comments WHERE resolved = 0 ORDER BY tick ASC, created_unix_ms ASC"
        } else {
            "SELECT id, tick, x_norm, y_norm, text, author, resolved, created_unix_ms
             FROM review_comments ORDER BY tick ASC, created_unix_ms ASC"
        };
        let mut stmt = self.conn.prepare(sql)?;
        let rows = stmt.query_map([], |r| {
            Ok(ReviewComment {
                id: r.get(0)?,
                tick: r.get(1)?,
                x_norm: r.get(2)?,
                y_norm: r.get(3)?,
                text: r.get(4)?,
                author: r.get(5)?,
                resolved: r.get::<_, i32>(6)? != 0,
                created_unix_ms: r.get(7)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn resolve_comment(&self, id: &str) -> Result<bool, rusqlite::Error> {
        let changed = self.conn.execute(
            "UPDATE review_comments SET resolved = 1 WHERE id = ?1",
            params![id],
        )?;
        Ok(changed > 0)
    }

    pub fn save_transcript(&self, tr: &Transcript) -> Result<(), rusqlite::Error> {
        let json = serde_json::to_string(tr).unwrap_or_default();
        self.conn.execute(
            "INSERT INTO transcripts (asset_id, json) VALUES (?1, ?2)
             ON CONFLICT(asset_id) DO UPDATE SET json = excluded.json",
            params![tr.asset_id, json],
        )?;
        Ok(())
    }

    pub fn load_transcript(&self, asset_id: &str) -> Result<Option<Transcript>, rusqlite::Error> {
        let mut stmt = self
            .conn
            .prepare("SELECT json FROM transcripts WHERE asset_id = ?1")?;
        let mut rows = stmt.query(params![asset_id])?;
        if let Some(row) = rows.next()? {
            let s: String = row.get(0)?;
            Ok(serde_json::from_str(&s).ok())
        } else {
            Ok(None)
        }
    }
}
