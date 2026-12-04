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
            VALUES ('oc1', 'MCP fixture', '/w', 1000);
         INSERT INTO session_message (session_id, type, seq, time_created, data)
            VALUES ('oc1', 'user', 1, 1000, '{\"text\":\"needle in message\"}');",
    )
    .expect("seed");
    drop(con);
    let cfg = dir.path().join("config.toml");
    std::fs::write(
        &cfg,
        format!(
            "[[sources]]\ntype = \"opencode\"\ndb = \"{}\"\n\
             [[sources]]\ntype = \"codex\"\ndb = \"{}/codex.db\"\n\
             [[sources]]\ntype = \"claude\"\ndir = \"{}/claude\"\n\
             [[sources]]\ntype = \"cursor\"\ndb = \"{}/state.vscdb\"\n",
            db.display(),
            dir.path().display(),
            dir.path().display(),
            dir.path().display()
        ),
    )
    .expect("write config");
    (dir, cfg)
}

fn serve(cfg: &std::path::Path, lines: &str) -> Vec<Value> {
    let output = Command::cargo_bin("vspomni")
        .expect("binary")
        .arg("--config")
        .arg(cfg)
        .arg("mcp")
        .write_stdin(lines.to_string())
        .output()
        .expect("run");
    assert!(output.status.success());
    String::from_utf8(output.stdout)
        .expect("utf8")
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).expect("json line"))
        .collect()
}

fn by_id(responses: &[Value], id: i64) -> &Value {
    responses
        .iter()
        .find(|r| r.get("id").and_then(Value::as_i64) == Some(id))
        .unwrap_or_else(|| panic!("no response with id {id}: {responses:?}"))
}

#[test]
fn initialize_lists_tools_and_ping_answers() {
    let (_dir, cfg) = fixture();
    let responses = serve(
        &cfg,
        concat!(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\"}\n",
            "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"ping\"}\n"
        ),
    );
    assert_eq!(responses.len(), 3, "notification produces no response");

    let init = by_id(&responses, 1);
    assert_eq!(
        init.pointer("/result/protocolVersion")
            .and_then(Value::as_str),
        Some("2024-11-05")
    );
    assert_eq!(
        init.pointer("/result/serverInfo/name")
            .and_then(Value::as_str),
        Some("vspomni-rs")
    );

    let list = by_id(&responses, 2);
    let tools = list
        .pointer("/result/tools")
        .and_then(Value::as_array)
        .expect("tools");
    assert_eq!(tools.len(), 1);
    assert_eq!(
        tools[0].get("name").and_then(Value::as_str),
        Some("vspomni")
    );

    let ping = by_id(&responses, 3);
    assert!(ping.get("result").is_some(), "ping returns empty result");
}

#[test]
fn tools_call_search_and_session_history() {
    let (_dir, cfg) = fixture();
    let responses = serve(
        &cfg,
        concat!(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"vspomni\",\"arguments\":{\"query\":\"needle\"}}}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"vspomni\",\"arguments\":{\"session_id\":\"oc1\"}}}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/call\",\"params\":{\"name\":\"vspomni\"}}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":4,\"method\":\"tools/call\",\"params\":{\"name\":\"unknown-tool\"}}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":5,\"method\":\"no/such/method\"}\n"
        ),
    );

    fn text_of(response: &Value) -> String {
        response
            .pointer("/result/content/0/text")
            .and_then(Value::as_str)
            .expect("content text")
            .to_string()
    }

    let search: Vec<Value> = serde_json::from_str(&text_of(by_id(&responses, 1))).expect("json");
    assert_eq!(search.len(), 1);
    assert_eq!(search[0].get("id").and_then(Value::as_str), Some("oc1"));

    let history: Vec<Value> = serde_json::from_str(&text_of(by_id(&responses, 2))).expect("json");
    assert_eq!(history.len(), 1);
    assert_eq!(
        history[0].get("preview").and_then(Value::as_str),
        Some("needle in message")
    );

    let recent: Vec<Value> = serde_json::from_str(&text_of(by_id(&responses, 3))).expect("json");
    assert_eq!(recent.len(), 1, "no arguments means recent sessions");

    let unknown_tool = by_id(&responses, 4);
    assert_eq!(
        unknown_tool.pointer("/error/code").and_then(Value::as_i64),
        Some(-32601)
    );

    let unknown_method = by_id(&responses, 5);
    assert_eq!(
        unknown_method
            .pointer("/error/code")
            .and_then(Value::as_i64),
        Some(-32601)
    );
}

#[test]
fn limit_is_clamped_to_bounds() {
    let (_dir, cfg) = fixture();
    let responses = serve(
        &cfg,
        concat!(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"vspomni\",\"arguments\":{\"limit\":0}}}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"vspomni\",\"arguments\":{\"limit\":999}}}\n"
        ),
    );
    for id in [1, 2] {
        let response = by_id(&responses, id);
        assert!(
            response.get("error").is_none(),
            "out-of-range limit must be clamped, not rejected: {response}"
        );
        let text = response
            .pointer("/result/content/0/text")
            .and_then(Value::as_str)
            .expect("content text");
        let sessions: Vec<Value> = serde_json::from_str(text).expect("json");
        assert!(sessions.len() <= 1 || id != 1, "limit 0 clamps to 1");
    }
}
