# vspomni-rs

[![CI](https://github.com/qqrm/vspomni-rs/actions/workflows/ci.yml/badge.svg)](https://github.com/qqrm/vspomni-rs/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/vspomni-rs.svg)](https://crates.io/crates/vspomni-rs)
[![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)

**Universal memory search across local agent harness sessions.**

One tool to find and read past sessions from OpenCode, Codex, Claude Code and any custom source — regardless of which harness you were using. Written in Rust, exposed as both a CLI and an MCP server.

## Why

When you work across several agent harnesses, "where did we solve this before?" turns into archaeology: every harness keeps its own session store, in its own format, in its own location. `vspomni-rs` reads all of them natively, normalizes sessions into one shape, and answers that question with a single command:

- OpenCode → `~/.local/share/opencode/opencode.db` (SQLite, tables `session_v2` / `session_message`)
- Codex → `~/.codex/state_5.sqlite` (SQLite, table `threads`)
- Claude Code → `~/.claude/projects/**/*.jsonl`
- Cursor → `%APPDATA%/Cursor/User/globalStorage/state.vscdb` (Windows) or `~/.config/Cursor/User/globalStorage/state.vscdb` (Linux/macOS), key `composer.composerHeaders`

`vspomni-rs` reads all of them, normalises the results into one `Session` shape, and lets you search or read a specific session with a single command. Custom sources can be added through a config file — no recompilation needed.

## Features

- 🔍 **Unified search** over session titles and message bodies
- 🧩 **Pluggable sources** — built-in harness defaults + arbitrary SQLite/JSONL sources
- 🖥️ **CLI and MCP** — same engine, two frontends
- 🔐 **Credentials stay in config** — never logged, env-variable indirection
- ⚡ **Rust** — strict CI (`fmt`, `clippy -D warnings`, `nextest`, `cargo audit/deny/machete`, `zizmor`, `actionlint`)

## Install

From crates.io:

```bash
cargo install vspomni-rs
# or pin the version:
cargo install vspomni-rs --version 0.0.1 --locked
```

Published at <https://crates.io/crates/vspomni-rs>. Requires Rust 1.100+.

From source:

```bash
git clone https://github.com/qqrm/vspomni-rs
cd vspomni-rs
cargo build --release --locked
```

## CLI usage

```bash
# Recent sessions across all sources
vspomni recent --limit 20

# Search everything for a phrase
vspomni search "traffic monitor" --limit 20

# JSON output for scripting
vspomni search "renovate" --format json

# Read one session's message history
vspomni messages ses_0123456789abcdef --limit 50

# Show effective sources
vspomni sources
```

Example output of `vspomni search "traffic monitor"`:

```text
opencode  ses_0123456789abcdef  2026-12-01 14:32 — TrafficMonitor battery plugin
          C:\work\traffic-monitor
          [user] add a battery plugin for the AI usage meter...
codex     t-9f8e7d6c            2026-11-28 09:15 — review hot-reload fix
          /work/traffic-monitor
          [thread] please review the hot reload fix for TrafficMonitor...
```

## MCP setup

Add to your harness MCP config (example for OpenCode-style configs):

```json
{
  "mcpServers": {
    "vspomni": {
      "type": "local",
      "command": ["vspomni", "mcp"],
      "enabled": true
    }
  }
}
```

The server speaks JSON-RPC 2.0 over stdio and exposes one tool, `vspomni`, with arguments:

| Argument | Type | Description |
|---|---|---|
| `query` | string | Text to search in titles/messages |
| `session_id` | string | Return full history for a specific session |
| `limit` | integer | Max results (1–200, default 20) |

## Configuration

Config is loaded from (first match wins):

1. `--config /path/to/config.toml`
2. `$VSPOMNI_CONFIG`
3. `~/.config/vspomni/config.toml`

See [`config.example.toml`](config.example.toml). Built-in harness sources are always added unless you override them by listing the same `type`. Custom `sqlite` / `jsonl` sources are appended.

## Platform notes

Session databases live on the machine where the harness runs. If you run
`vspomni-rs` inside WSL2 but OpenCode runs on Windows, opening
`/mnt/c/.../opencode.db` may fail with `disk I/O error` — the drvfs mount does
not support SQLite's WAL locking reliably. Workarounds:

- run the native Windows binary (recommended) so the database is on a native filesystem;
- or copy `opencode.db` into WSL2 first and point the source at the copy.

Codex (`~/.codex/state_5.sqlite`) and Claude (`~/.claude/projects`) work
normally from WSL2 when they are on the ext4 filesystem.

## Security

- Sources are opened **read-only** — the tool never writes to your session databases.
- Credentials are referenced via environment variables and never logged.
- CI includes dependency advisories (`cargo audit`), source/licence policy (`cargo deny`), unused-dependency checks (`cargo machete`), and workflow hardening (`zizmor`, `actionlint`).

## Local validation

```bash
cargo fmt --all -- --check
cargo check --tests --benches
cargo clippy --all-targets --all-features -- -D warnings
cargo test
```

## Releasing

1. Bump `version` in `Cargo.toml`, open a PR, merge to `main`.
2. Tag the merge commit as `vX.Y.Z` and push the tag.
3. The release workflow builds Linux/Windows/macOS artifacts with SHA-256
   checksums, creates a GitHub release, and publishes the crate to crates.io
   through trusted publishing (OIDC — no long-lived tokens anywhere).

One-time setup on crates.io (owner action): crate **Settings → Trusted
Publishing** → add a GitHub publisher for `qqrm/vspomni-rs`, workflow
`release.yml`, environment `crates-io`.

## License

MIT OR Apache-2.0, at your option.
