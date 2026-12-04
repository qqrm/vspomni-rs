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

#[cfg(test)]
mod tests {
    use super::GenericSqliteAdapter;
    use crate::adapters::Adapter;
    use rusqlite::Connection;

    fn fixture_db() -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("custom.db");
        let con = Connection::open(&path).expect("create db");
        con.execute_batch(
            "CREATE TABLE sessions (id TEXT, title TEXT, directory TEXT);
             INSERT INTO sessions (id, title, directory) VALUES
                ('s1', 'First session', '/work/one'),
                ('s2', NULL, NULL),
                ('s3', 'Deploy notes', '/work/deploy');",
        )
        .expect("seed");
        drop(con);
        (dir, path)
    }

    #[test]
    fn recent_defaults_table_and_coalesces_nulls() {
        let (_dir, path) = fixture_db();
        let adapter = GenericSqliteAdapter::new("mydb".into(), path, None);
        let sessions = adapter.recent(10).expect("recent");
        assert_eq!(sessions.len(), 3);
        assert_eq!(sessions[0].id, "s3", "rowid DESC order");
        assert_eq!(sessions[0].source, "mydb");
        assert_eq!(sessions[0].agent, "mydb");
        let s2 = sessions.iter().find(|s| s.id == "s2").expect("s2");
        assert_eq!(s2.title, "(untitled)");
        assert_eq!(s2.directory, "");
    }

    #[test]
    fn recent_respects_limit() {
        let (_dir, path) = fixture_db();
        let adapter = GenericSqliteAdapter::new("mydb".into(), path, None);
        assert_eq!(adapter.recent(2).expect("recent").len(), 2);
    }

    #[test]
    fn custom_table_name_is_used() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("custom.db");
        let con = Connection::open(&path).expect("create db");
        con.execute_batch(
            "CREATE TABLE threads (id TEXT, title TEXT, directory TEXT);
             INSERT INTO threads (id, title, directory) VALUES ('x', 'Y', '/z');",
        )
        .expect("seed");
        drop(con);
        let adapter = GenericSqliteAdapter::new("mydb".into(), path, Some("threads".into()));
        let sessions = adapter.recent(10).expect("recent");
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].title, "Y");
    }

    #[test]
    fn search_hits_title_and_directory() {
        let (_dir, path) = fixture_db();
        let adapter = GenericSqliteAdapter::new("mydb".into(), path, None);
        let by_title = adapter.search("Deploy", 10).expect("search");
        assert_eq!(by_title.len(), 1);
        assert_eq!(by_title[0].id, "s3");
        assert_eq!(by_title[0].matches.len(), 1);
        assert_eq!(by_title[0].matches[0].kind, "row");
        let by_dir = adapter.search("/work/one", 10).expect("search");
        assert_eq!(by_dir.len(), 1);
        assert!(adapter.search("zzz", 10).expect("search").is_empty());
    }
}
