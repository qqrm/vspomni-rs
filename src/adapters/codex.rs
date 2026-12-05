use anyhow::{Context, Result};
use jiff::Timestamp;
use rusqlite::{Connection, OpenFlags};
use std::path::PathBuf;

use crate::adapters::Adapter;
use crate::model::{Match, Session};

/// Codex adapter backed by `~/.codex/state_5.sqlite` (`threads` table).
pub struct CodexAdapter {
    db: PathBuf,
}

impl CodexAdapter {
    pub fn new(db: Option<PathBuf>) -> Result<Self> {
        let db = match db {
            Some(p) => p,
            None => dirs::home_dir()
                .context("cannot resolve home directory")?
                .join(".codex")
                .join("state_5.sqlite"),
        };
        Ok(Self { db })
    }

    fn open(&self) -> Result<Connection> {
        Connection::open_with_flags(&self.db, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .with_context(|| format!("opening Codex DB {}", self.db.display()))
    }
}

fn row_to_session(row: &rusqlite::Row<'_>) -> rusqlite::Result<Session> {
    let mut s = Session::new("codex", row.get::<_, String>("id")?);
    s.title = row
        .get::<_, Option<String>>("title")?
        .or_else(|| row.get::<_, Option<String>>("name").ok().flatten())
        .or_else(|| {
            row.get::<_, Option<String>>("first_user_message")
                .ok()
                .flatten()
        })
        .unwrap_or_else(|| "(untitled)".into());
    s.directory = row.get::<_, Option<String>>("cwd")?.unwrap_or_default();
    s.agent = "codex".into();
    s.model = row.get::<_, Option<String>>("model")?;
    let ts = row.get::<_, Option<i64>>("updated_at_ms")?.or_else(|| {
        row.get::<_, Option<i64>>("updated_at")
            .ok()
            .flatten()
            .map(|v| v * 1000)
    });
    s.time_updated = ts.and_then(|ms| Timestamp::from_millisecond(ms).ok());
    let created = row.get::<_, Option<i64>>("created_at_ms")?.or_else(|| {
        row.get::<_, Option<i64>>("created_at")
            .ok()
            .flatten()
            .map(|v| v * 1000)
    });
    s.time_created = created.and_then(|ms| Timestamp::from_millisecond(ms).ok());
    s.preview = row
        .get::<_, Option<String>>("first_user_message")?
        .or_else(|| row.get::<_, Option<String>>("preview").ok().flatten())
        .map(|v| v.chars().take(300).collect());
    Ok(s)
}

impl Adapter for CodexAdapter {
    fn name(&self) -> &str {
        "codex"
    }

    fn recent(&self, limit: usize) -> Result<Vec<Session>> {
        let con = self.open()?;
        let mut stmt = con.prepare(
            "SELECT id,title,name,first_user_message,preview,cwd,model,created_at,updated_at,created_at_ms,updated_at_ms
             FROM threads ORDER BY COALESCE(updated_at_ms, updated_at*1000) DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map([limit as i64], row_to_session)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    fn search(&self, query: &str, limit: usize) -> Result<Vec<Session>> {
        let con = self.open()?;
        let like = format!("%{query}%");
        let mut stmt = con.prepare(
            "SELECT id,title,name,first_user_message,preview,cwd,model,created_at,updated_at,created_at_ms,updated_at_ms
             FROM threads WHERE title LIKE ?1 OR first_user_message LIKE ?1 OR cwd LIKE ?1
             ORDER BY COALESCE(updated_at_ms, updated_at*1000) DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(rusqlite::params![like, limit as i64], |row| {
            let mut s = row_to_session(row)?;
            let preview = s.preview.clone().unwrap_or_default();
            s.matches.push(Match {
                kind: "thread".into(),
                seq: 0,
                time: None,
                preview: preview.chars().take(500).collect(),
            });
            Ok(s)
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::CodexAdapter;
    use crate::adapters::Adapter;
    use rusqlite::Connection;

    fn fixture_db() -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state_5.sqlite");
        let con = Connection::open(&path).expect("create db");
        con.execute_batch(
            "CREATE TABLE threads (
                id TEXT PRIMARY KEY,
                title TEXT,
                name TEXT,
                first_user_message TEXT,
                preview TEXT,
                cwd TEXT,
                model TEXT,
                created_at INTEGER,
                updated_at INTEGER,
                created_at_ms INTEGER,
                updated_at_ms INTEGER
            );
            INSERT INTO threads (id, title, name, first_user_message, preview, cwd, model, created_at, updated_at, created_at_ms, updated_at_ms)
            VALUES
                ('t1', 'Refactor parser', NULL, 'please refactor the parser', 'refactor preview', '/work/x', 'gpt-5', NULL, NULL, 1000, 2000),
                ('t2', NULL, 'Named thread', 'deploy instructions here', NULL, '/work/y', NULL, 1, 3, NULL, NULL);",
        )
        .expect("seed");
        drop(con);
        (dir, path)
    }

    #[test]
    fn recent_orders_by_ms_or_seconds_timestamp() {
        let (_dir, path) = fixture_db();
        let adapter = CodexAdapter::new(Some(path)).expect("adapter");
        let sessions = adapter.recent(10).expect("recent");
        assert_eq!(sessions.len(), 2);
        assert_eq!(
            sessions[0].id, "t2",
            "seconds timestamps win over small ms values"
        );
        assert_eq!(sessions[1].id, "t1");
        assert_eq!(sessions[1].title, "Refactor parser");
        assert_eq!(sessions[1].directory, "/work/x");
        assert_eq!(
            sessions[1].preview.as_deref(),
            Some("please refactor the parser"),
            "first_user_message takes precedence over preview"
        );
    }

    #[test]
    fn title_falls_back_to_name_then_first_message() {
        let (_dir, path) = fixture_db();
        let adapter = CodexAdapter::new(Some(path)).expect("adapter");
        let sessions = adapter.recent(10).expect("recent");
        let t2 = sessions.iter().find(|s| s.id == "t2").expect("t2");
        assert_eq!(t2.title, "Named thread");
    }

    #[test]
    fn search_hits_title_message_and_cwd() {
        let (_dir, path) = fixture_db();
        let adapter = CodexAdapter::new(Some(path)).expect("adapter");
        let by_title = adapter.search("Refactor", 10).expect("search");
        assert_eq!(by_title.len(), 1);
        assert_eq!(by_title[0].id, "t1");
        assert_eq!(by_title[0].matches.len(), 1);
        assert_eq!(by_title[0].matches[0].kind, "thread");
        let by_message = adapter.search("deploy instructions", 10).expect("search");
        assert_eq!(by_message.len(), 1);
        assert_eq!(by_message[0].id, "t2");
        let by_cwd = adapter.search("/work/y", 10).expect("search");
        assert_eq!(by_cwd.len(), 1);
    }

    #[test]
    fn search_without_hits_returns_empty() {
        let (_dir, path) = fixture_db();
        let adapter = CodexAdapter::new(Some(path)).expect("adapter");
        assert!(adapter.search("zzz", 10).expect("search").is_empty());
    }
}
