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

#[cfg(test)]
mod tests {
    use super::{Config, SourceConfig};
    use std::io::Write;

    #[test]
    fn parses_all_builtin_source_types() {
        let raw = r#"
[[sources]]
type = "opencode"
db = "/data/opencode.db"

[[sources]]
type = "codex"
db = "/data/state_5.sqlite"

[[sources]]
type = "claude"
dir = "/data/projects"

[[sources]]
type = "cursor"
db = "/data/state.vscdb"
"#;
        let cfg: Config = toml::from_str(raw).expect("valid config");
        assert_eq!(cfg.sources.len(), 4);
        assert!(matches!(cfg.sources[0], SourceConfig::Opencode { .. }));
        assert!(matches!(cfg.sources[1], SourceConfig::Codex { .. }));
        assert!(matches!(cfg.sources[2], SourceConfig::Claude { .. }));
        assert!(matches!(cfg.sources[3], SourceConfig::Cursor { .. }));
    }

    #[test]
    fn parses_custom_sources_with_credentials() {
        let raw = r#"
[[sources]]
type = "sqlite"
name = "mydb"
path = "/data/my.db"
table = "sessions"
credentials = { env = "MY_TOKEN", header = "Authorization: Bearer ${MY_TOKEN}" }

[[sources]]
type = "jsonl"
name = "logs"
path = "/data/logs"
"#;
        let cfg: Config = toml::from_str(raw).expect("valid config");
        assert_eq!(cfg.sources.len(), 2);
        match &cfg.sources[0] {
            SourceConfig::Sqlite {
                name,
                table,
                credentials,
                ..
            } => {
                assert_eq!(name, "mydb");
                assert_eq!(table.as_deref(), Some("sessions"));
                let creds = credentials.as_ref().expect("credentials");
                assert_eq!(creds.env.as_deref(), Some("MY_TOKEN"));
            }
            other => panic!("expected sqlite source, got {other:?}"),
        }
        match &cfg.sources[1] {
            SourceConfig::Jsonl {
                name, credentials, ..
            } => {
                assert_eq!(name, "logs");
                assert!(credentials.is_none());
            }
            other => panic!("expected jsonl source, got {other:?}"),
        }
    }

    #[test]
    fn empty_config_deserializes_to_no_sources() {
        let cfg: Config = toml::from_str("").expect("valid config");
        assert!(cfg.sources.is_empty());
    }

    #[test]
    fn invalid_toml_is_rejected() {
        assert!(toml::from_str::<Config>("[[sources]] type = \"nope\"").is_err());
    }

    #[test]
    fn load_reads_explicit_path() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        let mut f = std::fs::File::create(&path).expect("create");
        writeln!(f, "[[sources]]\ntype = \"claude\"\ndir = \"/x\"").expect("write");
        let cfg = Config::load(Some(&path)).expect("load");
        assert_eq!(cfg.sources.len(), 1);
    }

    #[test]
    fn load_missing_explicit_path_returns_default() {
        let cfg =
            Config::load(Some(std::path::Path::new("/nonexistent/config.toml"))).expect("load");
        assert!(cfg.sources.is_empty());
    }
}
