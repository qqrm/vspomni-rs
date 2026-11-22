use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Top-level runtime configuration.
///
/// Sources are additive: built-in harness defaults are discovered first, then
/// every entry in `sources` is appended. This lets a user point the tool at
/// custom databases / log directories / credentials without recompiling.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub sources: Vec<SourceConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SourceConfig {
    /// OpenCode SQLite database (`session_v2` / `session_message`).
    Opencode { db: Option<PathBuf> },
    /// Codex SQLite database (`threads` table).
    Codex { db: Option<PathBuf> },
    /// Claude Code JSONL session files under a directory.
    Claude { dir: Option<PathBuf> },
    /// Cursor's state.vscdb (composer chat headers).
    Cursor { db: Option<PathBuf> },
    /// Arbitrary SQLite database; usable for home-grown / future harnesses.
    Sqlite {
        name: String,
        path: PathBuf,
        #[serde(skip_serializing_if = "Option::is_none")]
        table: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        credentials: Option<Credentials>,
    },
    /// Arbitrary JSONL directory; usable for log-style harnesses.
    Jsonl {
        name: String,
        path: PathBuf,
        #[serde(skip_serializing_if = "Option::is_none")]
        credentials: Option<Credentials>,
    },
}

/// Optional credentials for a custom source. Stored in config; never logged.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Credentials {
    pub env: Option<String>,
    pub header: Option<String>,
}

impl Config {
    /// Load config from an explicit path, else from
    /// `$VSPOMNI_CONFIG` or `~/.config/vspomni/config.toml`.
    pub fn load(explicit: Option<&Path>) -> Result<Self> {
        let path = match explicit {
            Some(p) => Some(p.to_path_buf()),
            None => std::env::var_os("VSPOMNI_CONFIG")
                .map(PathBuf::from)
                .or_else(|| dirs::config_dir().map(|d| d.join("vspomni").join("config.toml"))),
        };
        match path {
            Some(p) if p.exists() => {
                let raw = std::fs::read_to_string(&p)
                    .with_context(|| format!("reading config {}", p.display()))?;
                toml::from_str(&raw).with_context(|| format!("parsing config {}", p.display()))
            }
            _ => Ok(Self::default()),
        }
    }
}
