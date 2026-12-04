use assert_cmd::Command;
use rusqlite::Connection;
use serde_json::Value;

fn fixture() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("opencode.db");
    let con = Connection::open(&db).expect("create db");
    con.execute_batch(
        "CREATE TABLE session_v2 (id TEXT PRIMARY KEY, title TEXT, directory TEXT NOT NULL,
            agent TEXT, model TEXT, time_created INTEGER, time_updated INTEGER,
            cost REAL, tokens_input INTEGER, tokens_output INTEGER, tokens_reasoning INTEGER);
         CREATE TABLE session_message (session_id TEXT, type TEXT, seq INTEGER, time_created INTEGER, data TEXT);
         INSERT INTO session_v2 (id, title, directory, time_updated)
            VALUES ('oc1', 'CLI fixture session', '/w', 1000);
         INSERT INTO session_message (session_id, type, seq, time_created, data)
            VALUES ('oc1', 'user', 1, 1000, '{\"text\":\"shared needle\"}');",
    )
    .expect("seed");
    drop(con);

    // Override every built-in source with fixture paths so the CLI touches
    // nothing outside the temp dir, then append a custom jsonl source.
    let logs = dir.path().join("logs");
    std::fs::create_dir_all(&logs).expect("mkdir");
    std::fs::write(
        logs.join("log1.jsonl"),
        "{\"type\":\"user\",\"text\":\"log line\"}\n",
    )
    .expect("write log");

    let cfg = dir.path().join("config.toml");
    std::fs::write(
        &cfg,
        format!(
            "[[sources]]\ntype = \"opencode\"\ndb = \"{}\"\n\
             [[sources]]\ntype = \"codex\"\ndb = \"{}/codex.db\"\n\
             [[sources]]\ntype = \"claude\"\ndir = \"{}/claude\"\n\
             [[sources]]\ntype = \"cursor\"\ndb = \"{}/state.vscdb\"\n\
             [[sources]]\ntype = \"jsonl\"\nname = \"logs\"\npath = \"{}\"\n",
            db.display(),
            dir.path().display(),
            dir.path().display(),
            dir.path().display(),
            logs.display()
        ),
    )
    .expect("write config");
    (dir, cfg)
}

fn cli(cfg: &std::path::Path) -> Command {
    let mut cmd = Command::cargo_bin("vspomni").expect("binary");
    cmd.arg("--config").arg(cfg);
    cmd
}

#[test]
fn sources_lists_builtin_and_custom_adapters() {
    let (_dir, cfg) = fixture();
    let output = cli(&cfg).arg("sources").output().expect("run");
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).expect("utf8");
    for name in ["opencode", "codex", "claude", "cursor", "logs"] {
        assert!(stdout.lines().any(|l| l.trim() == name), "missing {name}");
    }
}

#[test]
fn recent_json_contains_fixture_session() {
    let (_dir, cfg) = fixture();
    let output = cli(&cfg)
        .args(["recent", "--format", "json"])
        .output()
        .expect("run");
    assert!(output.status.success());
    let sessions: Vec<Value> = serde_json::from_slice(&output.stdout).expect("json array");
    let oc1 = sessions
        .iter()
        .find(|s| s.get("id").and_then(Value::as_str) == Some("oc1"))
        .expect("oc1 in output");
    assert_eq!(oc1.get("source").and_then(Value::as_str), Some("opencode"));
    assert_eq!(
        oc1.get("title").and_then(Value::as_str),
        Some("CLI fixture session")
    );
}

#[test]
fn recent_table_output_shows_session() {
    let (_dir, cfg) = fixture();
    let output = cli(&cfg).arg("recent").output().expect("run");
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).expect("utf8");
    assert!(stdout.contains("CLI fixture session"), "{stdout}");
}

#[test]
fn search_json_finds_message_text() {
    let (_dir, cfg) = fixture();
    let output = cli(&cfg)
        .args(["search", "needle", "--format", "json"])
        .output()
        .expect("run");
    assert!(output.status.success());
    let sessions: Vec<Value> = serde_json::from_slice(&output.stdout).expect("json array");
    assert!(
        sessions
            .iter()
            .any(|s| s.get("id").and_then(Value::as_str) == Some("oc1")),
        "oc1 should match 'needle': {sessions:?}"
    );
}

#[test]
fn messages_prints_history_and_unknown_id_is_graceful() {
    let (_dir, cfg) = fixture();
    let output = cli(&cfg).args(["messages", "oc1"]).output().expect("run");
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).expect("utf8");
    assert!(stdout.contains("[user #1"), "{stdout}");
    assert!(stdout.contains("shared needle"), "{stdout}");

    let output = cli(&cfg)
        .args(["messages", "no-such-id"])
        .output()
        .expect("run");
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).expect("utf8");
    assert!(stdout.contains("no messages for no-such-id"), "{stdout}");
}
