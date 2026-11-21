use anyhow::{Context, Result};
use rusqlite::{Connection, OpenFlags};
use std::path::PathBuf;

use crate::adapters::Adapter;
use crate::model::{Match, Session};

/// Generic adapter for an arbitrary SQLite database whose session table has
/// `id`, `title` (optional) and `directory` columns. Used for home-grown and
/// future harnesses configured in `config.toml`.
pub struct GenericSqliteAdapter {
    name: String,
    path: PathBuf,
    table: String,
}

impl GenericSqliteAdapter {
    pub fn new(name: String, path: PathBuf, table: Option<String>) -> Self {
        Self {
            name,
            path,
            table: table.unwrap_or_else(|| "sessions".into()),
        }
    }

    fn open(&self) -> Result<Connection> {
        Connection::open_with_flags(&self.path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .with_context(|| format!("opening custom DB {}", self.path.display()))
    }
}

impl Adapter for GenericSqliteAdapter {
    fn name(&self) -> &str {
        &self.name
    }

    fn recent(&self, limit: usize) -> Result<Vec<Session>> {
        let con = self.open()?;
        let sql = format!(
            "SELECT id, COALESCE(title, '(untitled)') AS title, COALESCE(directory, '') AS directory
             FROM \"{}\" ORDER BY rowid DESC LIMIT ?1",
            self.table
        );
        let mut stmt = con.prepare(&sql)?;
        let rows = stmt.query_map([limit as i64], |row| {
            let mut s = Session::new(self.name.clone(), row.get::<_, String>("id")?);
            s.title = row.get("title")?;
            s.directory = row.get("directory")?;
            s.agent = self.name.clone();
            Ok(s)
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    fn search(&self, query: &str, limit: usize) -> Result<Vec<Session>> {
        let con = self.open()?;
        let like = format!("%{query}%");
        let sql = format!(
            "SELECT id, COALESCE(title, '(untitled)') AS title, COALESCE(directory, '') AS directory
             FROM \"{}\" WHERE title LIKE ?1 OR directory LIKE ?1 ORDER BY rowid DESC LIMIT ?2",
            self.table
        );
        let mut stmt = con.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params![like, limit as i64], |row| {
            let mut s = Session::new(self.name.clone(), row.get::<_, String>("id")?);
            s.title = row.get("title")?;
            s.directory = row.get("directory")?;
            s.agent = self.name.clone();
            s.matches.push(Match {
                kind: "row".into(),
                seq: 0,
                time: None,
                preview: s.title.chars().take(500).collect(),
            });
            Ok(s)
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
}
