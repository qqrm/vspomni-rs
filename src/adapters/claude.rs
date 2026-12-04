use anyhow::Result;
use chrono::{DateTime, Utc};
use serde_json::Value;
use std::fs;
use std::path::PathBuf;

use crate::adapters::Adapter;
use crate::model::{Match, Session};

/// Claude Code adapter reading `~/.claude/projects/**/*.jsonl` session files.
pub struct ClaudeAdapter {
    dir: PathBuf,
}

impl ClaudeAdapter {
    pub fn new(dir: Option<PathBuf>) -> Result<Self> {
        let dir = match dir {
            Some(p) => p,
            None => dirs::home_dir()
                .ok_or_else(|| anyhow::anyhow!("cannot resolve home directory"))?
                .join(".claude")
                .join("projects"),
        };
        Ok(Self { dir })
    }

    fn session_files(&self) -> Vec<(PathBuf, fs::Metadata)> {
        let mut out = Vec::new();
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return out;
        };
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else { continue };
            if ft.is_dir() {
                let Ok(children) = fs::read_dir(entry.path()) else {
                    continue;
                };
                for child in children.flatten() {
                    let path = child.path();
                    if path.extension().and_then(|e| e.to_str()) == Some("jsonl")
                        && let Ok(meta) = child.metadata()
                    {
                        out.push((path, meta));
                    }
                }
            } else if ft.is_file()
                && entry.path().extension().and_then(|e| e.to_str()) == Some("jsonl")
                && let Ok(meta) = entry.metadata()
            {
                out.push((entry.path(), meta));
            }
        }
        out.sort_by(|a, b| {
            b.1.modified()
                .unwrap_or(std::time::UNIX_EPOCH)
                .cmp(&a.1.modified().unwrap_or(std::time::UNIX_EPOCH))
        });
        out
    }
}

fn text_from_message(obj: &Value) -> String {
    let Some(msg) = obj.get("message") else {
        return String::new();
    };
    match msg.get("content") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|c| match c.get("type").and_then(|v| v.as_str()) {
                Some("text") => c.get("text").and_then(|v| v.as_str()).map(str::to_string),
                Some("tool_use") => Some(format!(
                    "[tool] {}",
                    c.get("name").and_then(|v| v.as_str()).unwrap_or("unknown")
                )),
                Some("tool_result") => Some("[tool result]".into()),
                _ => c.as_str().map(str::to_string),
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn parse_lines(path: &PathBuf, limit: Option<usize>) -> (Vec<Match>, String, String, String) {
    let raw = fs::read_to_string(path).unwrap_or_default();
    let lines: Vec<&str> = raw.lines().filter(|l| !l.trim().is_empty()).collect();
    let take = limit.unwrap_or(lines.len()).min(lines.len());
    let skip = lines.len().saturating_sub(take);
    let mut matches = Vec::new();
    let mut cwd = String::new();
    let mut session_id = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string();
    let mut model = String::new();

    for line in lines.iter().take(30) {
        let Ok(obj) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if cwd.is_empty() {
            cwd = obj
                .get("cwd")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
        }
        if let Some(id) = obj.get("sessionId").and_then(|v| v.as_str()) {
            session_id = id.to_string();
        }
        if obj.get("type").and_then(|v| v.as_str()) == Some("assistant")
            && let Some(m) = obj
                .get("message")
                .and_then(|v| v.get("model").and_then(|x| x.as_str()))
        {
            model = m.to_string();
        }
    }

    for (idx, line) in lines.iter().enumerate().skip(skip) {
        let Ok(obj) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let kind = obj.get("type").and_then(|v| v.as_str()).unwrap_or("");
        if kind != "user" && kind != "assistant" {
            continue;
        }
        let text = text_from_message(&obj);
        if text.trim().is_empty() {
            continue;
        }
        let time = obj
            .get("timestamp")
            .and_then(|v| v.as_str())
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|d| d.with_timezone(&Utc));
        matches.push(Match {
            kind: kind.to_string(),
            seq: idx,
            time,
            preview: text.chars().take(4000).collect(),
        });
    }
    (matches, cwd, session_id, model)
}

impl Adapter for ClaudeAdapter {
    fn name(&self) -> &str {
        "claude"
    }

    fn recent(&self, limit: usize) -> Result<Vec<Session>> {
        let mut out = Vec::new();
        for (path, meta) in self.session_files().into_iter().take(limit) {
            let (_matches, cwd, session_id, model) = parse_lines(&path, Some(5));
            let mut s = Session::new("claude", session_id);
            s.title = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("(untitled)")
                .to_string();
            s.directory = cwd;
            s.agent = "claude".into();
            s.model = if model.is_empty() { None } else { Some(model) };
            s.preview = _matches
                .first()
                .map(|m| m.preview.chars().take(300).collect());
            s.time_updated = meta.modified().ok().and_then(|t| {
                t.duration_since(std::time::UNIX_EPOCH)
                    .ok()
                    .and_then(|d| DateTime::from_timestamp_secs(d.as_secs() as i64))
            });
            out.push(s);
        }
        Ok(out)
    }

    fn search(&self, query: &str, limit: usize) -> Result<Vec<Session>> {
        let q = query.to_lowercase();
        let mut out = Vec::new();
        for (path, meta) in self.session_files() {
            let (all_matches, cwd, session_id, model) = parse_lines(&path, None);
            let hits: Vec<Match> = all_matches
                .into_iter()
                .filter(|m| m.preview.to_lowercase().contains(&q))
                .rev()
                .take(5)
                .collect();
            if hits.is_empty() {
                continue;
            }
            let mut s = Session::new("claude", session_id);
            s.title = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("(untitled)")
                .into();
            s.directory = cwd;
            s.agent = "claude".into();
            s.model = if model.is_empty() { None } else { Some(model) };
            s.matches = hits;
            s.time_updated = meta.modified().ok().and_then(|t| {
                t.duration_since(std::time::UNIX_EPOCH)
                    .ok()
                    .and_then(|d| DateTime::from_timestamp_secs(d.as_secs() as i64))
            });
            out.push(s);
            if out.len() >= limit {
                break;
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::ClaudeAdapter;
    use crate::adapters::Adapter;
    use std::fs;
    use std::path::PathBuf;

    fn write_session(dir: &std::path::Path, project: &str, file: &str) -> PathBuf {
        let proj = dir.join(project);
        fs::create_dir_all(&proj).expect("mkdir");
        let path = proj.join(file);
        fs::write(
            &path,
            concat!(
                "{\"type\":\"user\",\"cwd\":\"/work/proj\",\"sessionId\":\"sid-1\",\"timestamp\":\"2026-11-01T10:00:00Z\",\"message\":{\"content\":\"fix the login bug\"}}\n",
                "{\"type\":\"assistant\",\"timestamp\":\"2026-11-01T10:01:00Z\",\"message\":{\"model\":\"opus\",\"content\":[{\"type\":\"text\",\"text\":\"looking at login.rs\"},{\"type\":\"tool_use\",\"name\":\"grep\"}]}}\n",
                "{\"type\":\"summary\",\"timestamp\":\"2026-11-01T10:02:00Z\"}\n",
                "not json at all\n",
                "{\"type\":\"user\",\"timestamp\":\"2026-11-01T10:03:00Z\",\"message\":{\"content\":\"thanks, deployed\"}}\n"
            ),
        )
        .expect("write");
        path
    }

    #[test]
    fn recent_reads_project_dirs() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_session(dir.path(), "project-a", "session-one.jsonl");
        let adapter = ClaudeAdapter::new(Some(dir.path().to_path_buf())).expect("adapter");
        let sessions = adapter.recent(10).expect("recent");
        assert_eq!(sessions.len(), 1);
        let s = &sessions[0];
        assert_eq!(s.source, "claude");
        assert_eq!(s.id, "sid-1");
        assert_eq!(s.title, "session-one");
        assert_eq!(s.directory, "/work/proj");
        assert_eq!(s.model.as_deref(), Some("opus"));
        assert_eq!(s.preview.as_deref(), Some("fix the login bug"));
        assert!(s.time_updated.is_some());
    }

    #[test]
    fn search_finds_matching_messages_and_skips_non_user_assistant() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_session(dir.path(), "project-a", "session-one.jsonl");
        let adapter = ClaudeAdapter::new(Some(dir.path().to_path_buf())).expect("adapter");
        let hits = adapter.search("deployed", 10).expect("search");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].matches.len(), 1);
        assert_eq!(hits[0].matches[0].kind, "user");
        assert_eq!(hits[0].matches[0].preview, "thanks, deployed");
        // search is case-insensitive
        let hits_upper = adapter.search("DEPLOYED", 10).expect("search");
        assert_eq!(hits_upper.len(), 1);
        // "summary" and invalid lines never become matches
        assert!(adapter.search("summary", 10).expect("search").is_empty());
    }

    #[test]
    fn search_without_hits_returns_empty() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_session(dir.path(), "project-a", "session-one.jsonl");
        let adapter = ClaudeAdapter::new(Some(dir.path().to_path_buf())).expect("adapter");
        assert!(adapter.search("no-such", 10).expect("search").is_empty());
    }

    #[test]
    fn missing_dir_returns_empty_recent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let adapter = ClaudeAdapter::new(Some(dir.path().join("nope"))).expect("adapter");
        assert!(adapter.recent(10).expect("recent").is_empty());
        assert!(adapter.search("x", 10).expect("search").is_empty());
    }
}
