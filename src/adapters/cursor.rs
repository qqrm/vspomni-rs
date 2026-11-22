use anyhow::{Context, Result};
use chrono::DateTime;
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde_json::Value;
use std::path::PathBuf;

use crate::adapters::Adapter;
use crate::model::Session;

/// Cursor adapter backed by `state.vscdb`.
///
/// Cursor stores composer (chat) headers in `ItemTable` under the key
/// `composer.composerHeaders` → `allComposers`. Each entry carries a
/// `composerId`, `createdAt` and the workspace URI, which is enough for a
/// normalised session list. Message bodies live per-composer in
/// `cursorDiskKV` (`composerData:<id>`) and are read on demand by `messages`.
pub struct CursorAdapter {
    db: PathBuf,
}

impl CursorAdapter {
    pub fn new(db: Option<PathBuf>) -> Result<Self> {
        let db = match db {
            Some(p) => p,
            None => {
                let home = dirs::home_dir().context("cannot resolve home directory")?;
                #[cfg(windows)]
                let path = home
                    .join("AppData")
                    .join("Roaming")
                    .join("Cursor")
                    .join("User")
                    .join("globalStorage")
                    .join("state.vscdb");
                #[cfg(not(windows))]
                let path = home
                    .join(".config")
                    .join("Cursor")
                    .join("User")
                    .join("globalStorage")
                    .join("state.vscdb");
                path
            }
        };
        Ok(Self { db })
    }

    fn open(&self) -> Result<Connection> {
        Connection::open_with_flags(&self.db, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .with_context(|| format!("opening Cursor DB {}", self.db.display()))
    }

    fn parse_headers(db: &Connection) -> Result<Vec<Value>> {
        let value: Option<String> = db
            .query_row(
                "SELECT value FROM ItemTable WHERE key='composer.composerHeaders'",
                [],
                |row| match row.get_ref(0)? {
                    rusqlite::types::ValueRef::Text(bytes)
                    | rusqlite::types::ValueRef::Blob(bytes) => {
                        Ok(String::from_utf8_lossy(bytes).into_owned())
                    }
                    _ => Ok(String::new()),
                },
            )
            .optional()?;
        let Some(value) = value.filter(|v| !v.is_empty()) else {
            return Ok(Vec::new());
        };
        let parsed: Value = serde_json::from_str(&value)?;
        Ok(parsed
            .get("allComposers")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default())
    }
}

/// Parse a `composer.composerHeaders` JSON value into normalised sessions.
fn headers_to_sessions(headers: &[Value]) -> Vec<Session> {
    headers
        .iter()
        .filter_map(|h| {
            let id = h.get("composerId").and_then(Value::as_str)?;
            let mut s = Session::new("cursor", id);
            s.title = h
                .get("name")
                .and_then(Value::as_str)
                .filter(|t| !t.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("Cursor {id}"));
            s.directory = h
                .get("workspaceIdentifier")
                .and_then(|w| w.get("uri"))
                .and_then(|u| u.get("fsPath").or_else(|| u.get("path")))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            s.agent = "cursor".into();
            s.time_created = h
                .get("createdAt")
                .and_then(Value::as_i64)
                .and_then(DateTime::from_timestamp_millis);
            Some(s)
        })
        .collect()
}

impl Adapter for CursorAdapter {
    fn name(&self) -> &str {
        "cursor"
    }

    fn recent(&self, limit: usize) -> Result<Vec<Session>> {
        let db = self.open()?;
        let headers = Self::parse_headers(&db)?;
        let mut sessions = headers_to_sessions(&headers);
        sessions.sort_by_key(|s| std::cmp::Reverse(s.time_updated.or(s.time_created)));
        sessions.truncate(limit);
        Ok(sessions)
    }

    fn search(&self, query: &str, limit: usize) -> Result<Vec<Session>> {
        let q = query.to_lowercase();
        Ok(self
            .recent(usize::MAX)?
            .into_iter()
            .filter(|s| {
                s.title.to_lowercase().contains(&q) || s.directory.to_lowercase().contains(&q)
            })
            .take(limit)
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::headers_to_sessions;
    use serde_json::json;

    #[test]
    fn parses_cursor_headers() {
        let headers = vec![json!({
            "composerId": "abc-123",
            "name": "Fix login",
            "createdAt": 1_775_481_661_773_i64,
            "workspaceIdentifier": {
                "uri": { "fsPath": "C:\\work\\project" }
            }
        })];
        let sessions = headers_to_sessions(&headers);
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].source, "cursor");
        assert_eq!(sessions[0].id, "abc-123");
        assert_eq!(sessions[0].title, "Fix login");
        assert_eq!(sessions[0].directory, "C:\\work\\project");
        assert!(sessions[0].time_created.is_some());
    }

    #[test]
    fn skips_headers_without_id() {
        let headers = vec![json!({ "name": "no id" })];
        assert!(headers_to_sessions(&headers).is_empty());
    }

    /// Optional real-data probe. Run with:
    /// `cargo nextest run cursor_real_db -- --ignored`
    #[test]
    #[ignore = "requires a local Cursor installation"]
    fn cursor_real_db() {
        use super::CursorAdapter;
        use crate::adapters::Adapter;

        let path = std::env::var("VSPOMNI_CURSOR_DB")
            .ok()
            .map(std::path::PathBuf::from);
        let adapter = CursorAdapter::new(path).expect("no path");
        let sessions = adapter.recent(10).expect("failed to read Cursor DB");
        assert!(
            !sessions.is_empty(),
            "Cursor adapters found no sessions; DB={}",
            std::env::var("VSPOMNI_CURSOR_DB").unwrap_or_default()
        );
        println!("first: {:?}", sessions[0]);
    }
}
