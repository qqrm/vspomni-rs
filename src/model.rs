use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// A session summary, normalised across all harness adapters.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Session {
    pub source: String,
    pub id: String,
    pub title: String,
    pub directory: String,
    pub agent: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time_created: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time_updated: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub matches: Vec<Match>,
}

/// A single matching message inside a session.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Match {
    pub kind: String,
    #[serde(default)]
    pub seq: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time: Option<DateTime<Utc>>,
    pub preview: String,
}

impl Session {
    pub fn new(source: impl Into<String>, id: impl Into<String>) -> Self {
        Self {
            source: source.into(),
            id: id.into(),
            title: "(untitled)".into(),
            directory: String::new(),
            agent: String::new(),
            model: None,
            time_created: None,
            time_updated: None,
            preview: None,
            matches: Vec::new(),
        }
    }
}
