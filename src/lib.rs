pub mod adapters;
pub mod config;
pub mod mcp;
pub mod model;

use anyhow::Result;
use config::{Config, SourceConfig};
use model::{Match, Session};

/// Registry building the effective adapter set: built-in harness defaults
/// first, then any user-configured sources appended on top.
pub struct Registry {
    pub adapters: Vec<Box<dyn adapters::Adapter>>,
}

impl Registry {
    pub fn build(cfg: &Config) -> Result<Self> {
        let mut adapters: Vec<Box<dyn adapters::Adapter>> = Vec::new();
        let mut has_opencode = false;
        let mut has_codex = false;
        let mut has_claude = false;
        let mut has_cursor = false;

        for source in &cfg.sources {
            match source {
                SourceConfig::Opencode { db } => {
                    adapters.push(Box::new(adapters::opencode::OpencodeAdapter::new(
                        db.clone(),
                    )?));
                    has_opencode = true;
                }
                SourceConfig::Codex { db } => {
                    adapters.push(Box::new(adapters::codex::CodexAdapter::new(db.clone())?));
                    has_codex = true;
                }
                SourceConfig::Claude { dir } => {
                    adapters.push(Box::new(adapters::claude::ClaudeAdapter::new(dir.clone())?));
                    has_claude = true;
                }
                SourceConfig::Cursor { db } => {
                    adapters.push(Box::new(adapters::cursor::CursorAdapter::new(db.clone())?));
                    has_cursor = true;
                }
                SourceConfig::Sqlite {
                    name, path, table, ..
                } => {
                    adapters.push(Box::new(adapters::sqlite::GenericSqliteAdapter::new(
                        name.clone(),
                        path.clone(),
                        table.clone(),
                    )));
                }
                SourceConfig::Jsonl { name, path, .. } => {
                    adapters.push(Box::new(adapters::jsonl::GenericJsonlAdapter::new(
                        name.clone(),
                        path.clone(),
                    )));
                }
            }
        }

        if !has_opencode {
            adapters.push(Box::new(adapters::opencode::OpencodeAdapter::new(None)?));
        }
        if !has_codex {
            adapters.push(Box::new(adapters::codex::CodexAdapter::new(None)?));
        }
        if !has_claude {
            adapters.push(Box::new(adapters::claude::ClaudeAdapter::new(None)?));
        }
        if !has_cursor {
            adapters.push(Box::new(adapters::cursor::CursorAdapter::new(None)?));
        }

        Ok(Self { adapters })
    }

    /// Recent sessions from every adapter, merged newest-first.
    pub fn recent(&self, limit: usize) -> Result<Vec<Session>> {
        let mut all = Vec::new();
        for adapter in &self.adapters {
            match adapter.recent(limit) {
                Ok(mut items) => all.append(&mut items),
                Err(e) => tracing::debug!("adapter {} recent failed: {e:#}", adapter.name()),
            }
        }
        all.sort_by_key(|a| std::cmp::Reverse(a.time_updated));
        all.truncate(limit);
        Ok(all)
    }

    /// Search across every adapter, merged newest-first.
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<Session>> {
        let mut all = Vec::new();
        for adapter in &self.adapters {
            match adapter.search(query, limit) {
                Ok(mut items) => all.append(&mut items),
                Err(e) => tracing::debug!("adapter {} search failed: {e:#}", adapter.name()),
            }
        }
        all.sort_by_key(|a| std::cmp::Reverse(a.time_updated));
        all.truncate(limit);
        Ok(all)
    }

    /// Full message history for a session id; probes every adapter, returns
    /// the first non-empty result.
    pub fn messages(&self, session_id: &str, limit: usize) -> Result<Vec<Match>> {
        for adapter in &self.adapters {
            if let Ok(messages) = adapter.messages(session_id, limit)
                && !messages.is_empty()
            {
                return Ok(messages);
            }
        }
        Ok(Vec::new())
    }
}

#[cfg(test)]
mod tests {
    use crate::Registry;
    use crate::config::{Config, SourceConfig};
    use rusqlite::Connection;
    use std::path::PathBuf;

    fn opencode_db(dir: &std::path::Path) -> PathBuf {
        let path = dir.join("opencode.db");
        let con = Connection::open(&path).expect("create db");
        con.execute_batch(
            "CREATE TABLE session_v2 (id TEXT PRIMARY KEY, title TEXT, directory TEXT NOT NULL,
                agent TEXT, model TEXT, time_created INTEGER, time_updated INTEGER,
                cost REAL, tokens_input INTEGER, tokens_output INTEGER, tokens_reasoning INTEGER);
             CREATE TABLE session_message (session_id TEXT, type TEXT, seq INTEGER, time_created INTEGER, data TEXT);
             INSERT INTO session_v2 (id, title, directory, time_updated)
                VALUES ('oc1', 'Registry test oc', '/w', 1000);
             INSERT INTO session_message (session_id, type, seq, time_created, data)
                VALUES ('oc1', 'user', 1, 1000, '{\"text\":\"shared needle\"}');",
        )
        .expect("seed");
        drop(con);
        path
    }

    fn codex_db(dir: &std::path::Path) -> PathBuf {
        let path = dir.join("state_5.sqlite");
        let con = Connection::open(&path).expect("create db");
        con.execute_batch(
            "CREATE TABLE threads (id TEXT PRIMARY KEY, title TEXT, name TEXT,
                first_user_message TEXT, preview TEXT, cwd TEXT, model TEXT,
                created_at INTEGER, updated_at INTEGER, created_at_ms INTEGER, updated_at_ms INTEGER);
             INSERT INTO threads (id, title, cwd, updated_at_ms)
                VALUES ('cx1', 'Registry test cx', '/w', 2000);",
        )
        .expect("seed");
        drop(con);
        path
    }

    fn claude_dir(dir: &std::path::Path) -> PathBuf {
        let projects = dir.join("claude");
        std::fs::create_dir_all(&projects).expect("mkdir");
        std::fs::write(
            projects.join("s.jsonl"),
            "{\"type\":\"user\",\"message\":{\"content\":\"shared needle\"}}\n",
        )
        .expect("write");
        projects
    }

    fn cursor_db(dir: &std::path::Path) -> PathBuf {
        let path = dir.join("state.vscdb");
        let con = Connection::open(&path).expect("create db");
        con.execute_batch(
            "CREATE TABLE ItemTable (key TEXT PRIMARY KEY, value BLOB);
             INSERT INTO ItemTable (key, value) VALUES
                ('composer.composerHeaders', '{\"allComposers\":[{\"composerId\":\"cu1\",\"name\":\"Registry test cu\",\"createdAt\":3000}]}');",
        )
        .expect("seed");
        drop(con);
        path
    }

    fn full_config(dir: &std::path::Path) -> Config {
        Config {
            sources: vec![
                SourceConfig::Opencode {
                    db: Some(opencode_db(dir)),
                },
                SourceConfig::Codex {
                    db: Some(codex_db(dir)),
                },
                SourceConfig::Claude {
                    dir: Some(claude_dir(dir)),
                },
                SourceConfig::Cursor {
                    db: Some(cursor_db(dir)),
                },
                SourceConfig::Jsonl {
                    name: "logs".into(),
                    path: dir.join("logs"),
                    credentials: None,
                },
            ],
        }
    }

    #[test]
    fn build_includes_all_builtins_and_custom_sources() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("logs")).expect("mkdir");
        let cfg = full_config(dir.path());
        let registry = Registry::build(&cfg).expect("build");
        let names: Vec<&str> = registry.adapters.iter().map(|a| a.name()).collect();
        assert_eq!(names, ["opencode", "codex", "claude", "cursor", "logs"]);
    }

    #[test]
    fn recent_merges_newest_first_and_truncates() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("logs")).expect("mkdir");
        let registry = Registry::build(&full_config(dir.path())).expect("build");
        let recent = registry.recent(20).expect("recent");
        // cursor(3000) > codex(2000) > opencode(1000); claude/jsonl fixtures have mtime-based or no timestamps
        let ids: Vec<&str> = recent.iter().map(|s| s.id.as_str()).collect();
        assert!(ids.contains(&"oc1"));
        assert!(ids.contains(&"cx1"));
        assert!(ids.contains(&"cu1"));
        let mut prev: Option<chrono::DateTime<chrono::Utc>> = None;
        for s in &recent {
            if let Some(t) = s.time_updated {
                if let Some(p) = prev {
                    assert!(p >= t, "sorted by time_updated desc");
                }
                prev = Some(t);
            }
        }
        let truncated = registry.recent(1).expect("recent");
        assert_eq!(truncated.len(), 1);
    }

    #[test]
    fn search_merges_across_adapters() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("logs")).expect("mkdir");
        let registry = Registry::build(&full_config(dir.path())).expect("build");
        let hits = registry.search("Registry test", 20).expect("search");
        let ids: Vec<&str> = hits.iter().map(|s| s.id.as_str()).collect();
        assert!(ids.contains(&"oc1"));
        assert!(ids.contains(&"cx1"));
        assert!(ids.contains(&"cu1"));
    }

    #[test]
    fn messages_returns_first_non_empty_adapter_result() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("logs")).expect("mkdir");
        let registry = Registry::build(&full_config(dir.path())).expect("build");
        let messages = registry.messages("oc1", 10).expect("messages");
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].preview, "shared needle");
        assert!(
            registry
                .messages("unknown-id", 10)
                .expect("messages")
                .is_empty()
        );
    }

    #[test]
    fn empty_config_builds_default_adapters() {
        let registry = Registry::build(&Config::default()).expect("build");
        let names: Vec<&str> = registry.adapters.iter().map(|a| a.name()).collect();
        assert_eq!(names, ["opencode", "codex", "claude", "cursor"]);
    }
}
