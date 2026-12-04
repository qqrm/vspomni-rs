use anyhow::Result;
use std::fs;
use std::path::PathBuf;

use crate::adapters::Adapter;
use crate::model::{Match, Session};

/// Generic adapter for an arbitrary directory of `.jsonl` log files.
pub struct GenericJsonlAdapter {
    name: String,
    dir: PathBuf,
}

impl GenericJsonlAdapter {
    pub fn new(name: String, dir: PathBuf) -> Self {
        Self { name, dir }
    }

    fn files(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        if let Ok(entries) = fs::read_dir(&self.dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) == Some("jsonl") {
                    out.push(path);
                }
            }
        }
        out.sort();
        out
    }

    fn load(&self, path: &PathBuf) -> (String, Vec<Match>) {
        let raw = fs::read_to_string(path).unwrap_or_default();
        let mut matches = Vec::new();
        let mut first_user = String::new();
        for (idx, line) in raw.lines().enumerate() {
            let Ok(obj) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            let text = obj
                .get("text")
                .and_then(|v| v.as_str())
                .or_else(|| obj.get("content").and_then(|v| v.as_str()))
                .unwrap_or("");
            if text.trim().is_empty() {
                continue;
            }
            if first_user.is_empty() {
                first_user = text.chars().take(120).collect();
            }
            matches.push(Match {
                kind: obj
                    .get("type")
                    .and_then(|v| v.as_str())
                    .unwrap_or("unknown")
                    .into(),
                seq: idx,
                time: None,
                preview: text.chars().take(4000).collect(),
            });
        }
        (first_user, matches)
    }
}

impl Adapter for GenericJsonlAdapter {
    fn name(&self) -> &str {
        &self.name
    }

    fn recent(&self, limit: usize) -> Result<Vec<Session>> {
        let mut out = Vec::new();
        for path in self.files().into_iter().take(limit) {
            let (title, matches) = self.load(&path);
            let mut s = Session::new(
                self.name.clone(),
                path.file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string(),
            );
            s.title = if title.is_empty() {
                "(untitled)".into()
            } else {
                title
            };
            s.directory = path.to_string_lossy().into_owned();
            s.agent = self.name.clone();
            s.preview = matches
                .first()
                .map(|m| m.preview.chars().take(300).collect());
            out.push(s);
        }
        Ok(out)
    }

    fn search(&self, query: &str, limit: usize) -> Result<Vec<Session>> {
        let q = query.to_lowercase();
        let mut out = Vec::new();
        for path in self.files() {
            let (title, matches) = self.load(&path);
            let hits: Vec<Match> = matches
                .into_iter()
                .filter(|m| m.preview.to_lowercase().contains(&q))
                .rev()
                .take(5)
                .collect();
            if hits.is_empty() {
                continue;
            }
            let mut s = Session::new(
                self.name.clone(),
                path.file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string(),
            );
            s.title = if title.is_empty() {
                "(untitled)".into()
            } else {
                title
            };
            s.directory = path.to_string_lossy().into_owned();
            s.agent = self.name.clone();
            s.matches = hits;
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
    use super::GenericJsonlAdapter;
    use crate::adapters::Adapter;
    use std::fs;

    fn fixture_dir() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("tempdir");
        fs::write(
            dir.path().join("one.jsonl"),
            concat!(
                "{\"type\":\"user\",\"text\":\"first question here\"}\n",
                "{\"type\":\"assistant\",\"content\":\"second answer\"}\n",
                "{\"type\":\"note\"}\n",
                "garbage line\n",
                "{\"type\":\"user\",\"text\":\"final deploy step\"}\n"
            ),
        )
        .expect("write one");
        fs::write(
            dir.path().join("two.jsonl"),
            "{\"type\":\"user\",\"text\":\"other\"}\n",
        )
        .expect("write two");
        fs::write(dir.path().join("ignored.txt"), "{\"text\":\"nope\"}\n").expect("write txt");
        dir
    }

    #[test]
    fn recent_lists_jsonl_files_with_first_text_as_title() {
        let dir = fixture_dir();
        let adapter = GenericJsonlAdapter::new("logs".into(), dir.path().to_path_buf());
        let sessions = adapter.recent(10).expect("recent");
        assert_eq!(sessions.len(), 2, "txt file ignored");
        let one = sessions.iter().find(|s| s.id == "one").expect("one");
        assert_eq!(one.title, "first question here");
        assert_eq!(one.preview.as_deref(), Some("first question here"));
        assert_eq!(one.agent, "logs");
        let two = sessions.iter().find(|s| s.id == "two").expect("two");
        assert_eq!(two.title, "other");
    }

    #[test]
    fn recent_uses_untitled_when_no_text() {
        let dir = tempfile::tempdir().expect("tempdir");
        fs::write(dir.path().join("empty.jsonl"), "{\"type\":\"note\"}\n").expect("write");
        let adapter = GenericJsonlAdapter::new("logs".into(), dir.path().to_path_buf());
        let sessions = adapter.recent(10).expect("recent");
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].title, "(untitled)");
        assert!(sessions[0].preview.is_none());
    }

    #[test]
    fn search_matches_text_or_content_fields() {
        let dir = fixture_dir();
        let adapter = GenericJsonlAdapter::new("logs".into(), dir.path().to_path_buf());
        let hits = adapter.search("deploy", 10).expect("search");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].matches.len(), 1);
        assert_eq!(hits[0].matches[0].preview, "final deploy step");
        let content_hits = adapter.search("second answer", 10).expect("search");
        assert_eq!(content_hits.len(), 1);
        assert!(
            adapter.search("note", 10).expect("search").is_empty(),
            "empty text lines and invalid lines never match"
        );
    }

    #[test]
    fn missing_dir_returns_empty() {
        let dir = tempfile::tempdir().expect("tempdir");
        let adapter = GenericJsonlAdapter::new("logs".into(), dir.path().join("nope"));
        assert!(adapter.recent(10).expect("recent").is_empty());
        assert!(adapter.search("x", 10).expect("search").is_empty());
    }
}
