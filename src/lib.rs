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
