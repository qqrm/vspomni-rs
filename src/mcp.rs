use anyhow::Result;
use serde_json::{Value, json};
use std::io::{self, BufRead, Write};

use crate::Registry;

const PROTOCOL_VERSION: &str = "2024-11-05";

fn tool_schema() -> Value {
    json!([{
        "name": "vspomni",
        "description": "Universal memory search across local agent harnesses. With no arguments returns recent sessions; with query searches titles/messages; with session_id returns that session's message history.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "query": { "type": "string", "description": "Text to search in session titles and message contents." },
                "session_id": { "type": "string", "description": "Specific session ID to inspect." },
                "limit": { "type": "integer", "minimum": 1, "maximum": 200, "default": 20 }
            },
            "additionalProperties": false
        }
    }])
}

fn result(id: Value, value: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": value })
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn call_vspomni(registry: &Registry, args: &Value) -> Result<Value> {
    let limit = args
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(20)
        .clamp(1, 200) as usize;

    if let Some(session_id) = args.get("session_id").and_then(Value::as_str) {
        return Ok(json!(registry.messages(session_id, limit)?));
    }
    match args.get("query").and_then(Value::as_str) {
        Some(q) if !q.trim().is_empty() => Ok(json!(registry.search(q.trim(), limit)?)),
        _ => Ok(json!(registry.recent(limit)?)),
    }
}

/// Run the MCP stdio loop until stdin closes.
pub fn serve(registry: &Registry) -> Result<()> {
    let stdin = io::stdin();
    let mut stdout = io::stdout();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let Ok(request) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let id = request.get("id").cloned().unwrap_or(Value::Null);
        let method = request.get("method").and_then(Value::as_str).unwrap_or("");
        let response = match method {
            "initialize" => result(
                id,
                json!({
                    "protocolVersion": PROTOCOL_VERSION,
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "vspomni-rs", "version": env!("CARGO_PKG_VERSION") }
                }),
            ),
            "notifications/initialized" => continue,
            "tools/list" => result(id, json!({ "tools": tool_schema() })),
            "tools/call" => {
                let params = request.get("params").cloned().unwrap_or(json!({}));
                if params.get("name").and_then(Value::as_str) != Some("vspomni") {
                    error(id, -32601, "Unknown tool")
                } else {
                    match call_vspomni(registry, params.get("arguments").unwrap_or(&json!({}))) {
                        Ok(value) => result(
                            id,
                            json!({ "content": [{ "type": "text", "text": serde_json::to_string_pretty(&value)? }] }),
                        ),
                        Err(e) => error(id, -32000, &format!("{e:#}")),
                    }
                }
            }
            "ping" => result(id, json!({})),
            _ => error(id, -32601, "Method not found"),
        };
        serde_json::to_writer(&mut stdout, &response)?;
        writeln!(stdout)?;
        stdout.flush()?;
    }
    Ok(())
}
