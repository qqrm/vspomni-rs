use anyhow::{Context, Result};
use jiff::Timestamp;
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
                .and_then(|ms| Timestamp::from_millisecond(ms).ok());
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
    use crate::adapters::Adapter;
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

    #[test]
    fn falls_back_to_default_title_and_path_uri() {
        let headers = vec![json!({
            "composerId": "xyz",
            "workspaceIdentifier": { "uri": { "path": "/home/user/proj" } }
        })];
        let sessions = headers_to_sessions(&headers);
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].title, "Cursor xyz");
        assert_eq!(sessions[0].directory, "/home/user/proj");
        assert!(sessions[0].time_created.is_none());
    }

    fn fixture_db(value_as_blob: bool) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.vscdb");
        let con = rusqlite::Connection::open(&path).expect("create db");
        con.execute_batch("CREATE TABLE ItemTable (key TEXT PRIMARY KEY, value BLOB);")
            .expect("schema");
        let headers = r#"{"allComposers":[
            {"composerId":"c1","name":"Fix login","createdAt":2000,
             "workspaceIdentifier":{"uri":{"fsPath":"/work/a"}}},
            {"composerId":"c2","name":"Deploy","createdAt":1000,
             "workspaceIdentifier":{"uri":{"fsPath":"/work/b"}}}
        ]}"#;
        if value_as_blob {
            con.execute(
                "INSERT INTO ItemTable (key, value) VALUES ('composer.composerHeaders', ?1)",
                [rusqlite::types::Value::Blob(headers.as_bytes().to_vec())],
            )
            .expect("insert blob");
        } else {
            con.execute(
                "INSERT INTO ItemTable (key, value) VALUES ('composer.composerHeaders', ?1)",
                [rusqlite::types::Value::Text(headers.to_string())],
            )
            .expect("insert text");
        }
        drop(con);
        (dir, path)
    }

    #[test]
    fn recent_reads_item_table_text_value() {
        let (_dir, path) = fixture_db(false);
        let adapter = super::CursorAdapter::new(Some(path)).expect("adapter");
        let sessions = adapter.recent(10).expect("recent");
        assert_eq!(sessions.len(), 2);
        assert_eq!(sessions[0].id, "c1", "newest createdAt first");
        assert_eq!(sessions[0].title, "Fix login");
        assert_eq!(sessions[0].directory, "/work/a");
    }

    #[test]
    fn recent_reads_item_table_blob_value() {
        let (_dir, path) = fixture_db(true);
        let adapter = super::CursorAdapter::new(Some(path)).expect("adapter");
        assert_eq!(adapter.recent(10).expect("recent").len(), 2);
    }

    #[test]
    fn search_filters_by_title_and_directory() {
        let (_dir, path) = fixture_db(false);
        let adapter = super::CursorAdapter::new(Some(path)).expect("adapter");
        let by_title = adapter.search("login", 10).expect("search");
        assert_eq!(by_title.len(), 1);
        assert_eq!(by_title[0].id, "c1");
        let by_dir = adapter.search("/work/b", 10).expect("search");
        assert_eq!(by_dir.len(), 1);
        assert_eq!(by_dir[0].id, "c2");
        assert!(adapter.search("zzz", 10).expect("search").is_empty());
    }

    #[test]
    fn empty_item_table_returns_no_sessions() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.vscdb");
        let con = rusqlite::Connection::open(&path).expect("create db");
        con.execute_batch("CREATE TABLE ItemTable (key TEXT PRIMARY KEY, value BLOB);")
            .expect("schema");
        drop(con);
        let adapter = super::CursorAdapter::new(Some(path)).expect("adapter");
        assert!(adapter.recent(10).expect("recent").is_empty());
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
