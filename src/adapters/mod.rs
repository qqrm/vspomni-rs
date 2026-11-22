pub mod claude;
pub mod codex;
pub mod cursor;
pub mod jsonl;
pub mod opencode;
pub mod sqlite;

use crate::model::{Match, Session};
use anyhow::Result;

/// Common interface implemented by every harness adapter.
pub trait Adapter: Send + Sync {
    /// Human-readable source name (e.g. "opencode", "codex").
    fn name(&self) -> &str;
    /// Recent sessions, newest first, limited to `limit`.
    fn recent(&self, limit: usize) -> Result<Vec<Session>>;
    /// Sessions whose title or messages match `query`, plus matching snippets.
    fn search(&self, query: &str, limit: usize) -> Result<Vec<Session>>;
    /// Full message history for one session id, if the adapter supports it.
    fn messages(&self, session_id: &str, limit: usize) -> Result<Vec<Match>> {
        let _ = (session_id, limit);
        Ok(Vec::new())
    }
}
