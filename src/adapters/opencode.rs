use anyhow::{Context, Result};
use chrono::DateTime;
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use std::path::{Path, PathBuf};

use crate::adapters::Adapter;
use crate::model::{Match, Session};

/// OpenCode adapter backed by the `opencode.db` SQLite database.
pub struct OpencodeAdapter {
    db: PathBuf,
}

impl OpencodeAdapter {
    pub fn new(db: Option<PathBuf>) -> Result<Self> {
        let db = match db {
            Some(p) => p,
            None => {
                // OpenCode uses $HOME/.local/share/opencode/opencode.db on both
                // Windows and Unix — NOT the platform data_dir (Roaming on
                // Windows), which is a common source of "file not found".
                dirs::home_dir()
                    .context("cannot resolve home directory")?
                    .join(".local")
                    .join("share")
                    .join("opencode")
                    .join("opencode.db")
            }
        };
        Ok(Self { db })
    }

    fn open(&self) -> Result<Connection> {
        Connection::open_with_flags(&self.db, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .with_context(|| format!("opening OpenCode DB {}", self.db.display()))
    }

    pub fn path(&self) -> &Path {
        &self.db
    }

    fn session_by_id(&self, id: &str) -> Result<Option<Session>> {
        let con = self.open()?;
        let sql = format!("SELECT {SESSION_COLS} FROM session_v2 WHERE id=?1");
        Ok(con.query_row(&sql, [id], row_to_session).optional()?)
    }
}

fn row_to_session(row: &rusqlite::Row<'_>) -> rusqlite::Result<Session> {
    let mut s = Session::new("opencode", row.get::<_, String>("id")?);
    s.title = row
        .get::<_, Option<String>>("title")?
        .unwrap_or_else(|| "(untitled)".into());
    s.directory = row.get::<_, String>("directory")?;
    s.agent = row.get::<_, Option<String>>("agent")?.unwrap_or_default();
    s.model = row.get::<_, Option<String>>("model")?;
    s.time_created = row
        .get::<_, Option<i64>>("time_created")?
        .and_then(DateTime::from_timestamp_millis);
    s.time_updated = row
        .get::<_, Option<i64>>("time_updated")?
        .and_then(DateTime::from_timestamp_millis);
    Ok(s)
}

const SESSION_COLS: &str = "id,title,directory,agent,model,time_created,time_updated,cost,tokens_input,tokens_output,tokens_reasoning";

impl Adapter for OpencodeAdapter {
    fn name(&self) -> &str {
        "opencode"
    }

    fn recent(&self, limit: usize) -> Result<Vec<Session>> {
        let con = self.open()?;
        let sql =
            format!("SELECT {SESSION_COLS} FROM session_v2 ORDER BY time_updated DESC LIMIT ?1");
        let mut stmt = con.prepare(&sql)?;
        let rows = stmt.query_map([limit as i64], row_to_session)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    fn search(&self, query: &str, limit: usize) -> Result<Vec<Session>> {
        let con = self.open()?;
        let like = format!("%{query}%");
        let sql = format!(
            "SELECT {SESSION_COLS} FROM session_v2
             WHERE title LIKE ?1 OR id IN (SELECT session_id FROM session_message WHERE data LIKE ?1)
             ORDER BY time_updated DESC LIMIT ?2"
        );
        let mut stmt = con.prepare(&sql)?;
        let ids: Vec<String> = stmt
            .query_map(rusqlite::params![like, limit as i64], |row| {
                row.get::<_, String>("id")
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);
        drop(con);

        let mut result = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(mut s) = self.session_by_id(&id)? {
                s.matches = self.messages(&id, 5)?;
                result.push(s);
            }
        }
        Ok(result)
    }

    fn messages(&self, session_id: &str, limit: usize) -> Result<Vec<Match>> {
        let con = self.open()?;
        let mut stmt = con.prepare(
            "SELECT type,seq,time_created,data FROM session_message WHERE session_id=?1 ORDER BY seq DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(rusqlite::params![session_id, limit as i64], |m| {
            let kind: String = m.get("type")?;
            let seq: i64 = m.get("seq")?;
            let ts: Option<i64> = m.get("time_created")?;
            let raw: String = m.get("data")?;
            Ok(Match {
                kind,
                seq: seq as usize,
                time: ts.and_then(DateTime::from_timestamp_millis),
                preview: extract_text(&raw).chars().take(4000).collect(),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
}

/// Best-effort extraction of human-readable text from the JSON `data` column,
/// mirroring the Node implementation without panicking on unexpected shapes.
fn extract_text(raw: &str) -> String {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(raw) else {
        return raw.to_string();
    };
    let mut parts = Vec::new();
    if let Some(text) = value.get("text").and_then(|v| v.as_str())
        && !text.trim().is_empty()
    {
        parts.push(text.to_string());
    }
    if let Some(content) = value.get("content").and_then(|v| v.as_array()) {
        for item in content {
            match item.get("type").and_then(|v| v.as_str()) {
                Some("text") => {
                    if let Some(t) = item.get("text").and_then(|v| v.as_str()) {
                        parts.push(t.to_string());
                    }
                }
                Some("reasoning") => {
                    if let Some(t) = item.get("text").and_then(|v| v.as_str()) {
                        parts.push(format!("[reasoning] {t}"));
                    }
                }
                Some("tool") => {
                    let name = item
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("unknown");
                    parts.push(format!("[tool] {name}"));
                }
                _ => {}
            }
        }
    }
    if parts.is_empty() {
        raw.to_string()
    } else {
        parts.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::extract_text;

    #[test]
    fn extracts_plain_text_field() {
        let raw = r#"{"text":"hello"}"#;
        assert_eq!(extract_text(raw), "hello");
    }

    #[test]
    fn extracts_content_parts() {
        let raw = r#"{"content":[{"type":"text","text":"a"},{"type":"reasoning","text":"b"}]}"#;
        assert_eq!(extract_text(raw), "a\n[reasoning] b");
    }

    #[test]
    fn falls_back_on_non_json() {
        assert_eq!(extract_text("plain"), "plain");
    }
}
