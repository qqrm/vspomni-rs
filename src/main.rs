use anyhow::Result;
use clap::{Parser, Subcommand};
use std::path::PathBuf;
use vspomni::{Registry, config::Config, mcp};

#[derive(Debug, Parser)]
#[command(
    name = "vspomni",
    version,
    about = "Universal memory search across local agent harness sessions"
)]
struct Cli {
    /// Path to config.toml (overrides VSPOMNI_CONFIG / default location)
    #[arg(long, global = true, env = "VSPOMNI_CONFIG")]
    config: Option<PathBuf>,

    /// Emit verbose diagnostics to stderr
    #[arg(long, global = true)]
    verbose: bool,

    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Run the MCP stdio server (default for harness integration)
    Mcp,
    /// List recent sessions across all configured sources
    Recent {
        #[arg(short, long, default_value_t = 20)]
        limit: usize,
        #[arg(long, default_value = "table")]
        format: String,
    },
    /// Search session titles and messages for TEXT
    Search {
        text: String,
        #[arg(short, long, default_value_t = 20)]
        limit: usize,
        #[arg(long, default_value = "table")]
        format: String,
    },
    /// Show message history for a session id
    Messages {
        session_id: String,
        #[arg(short, long, default_value_t = 50)]
        limit: usize,
    },
    /// List the effective sources (paths only, never credentials)
    Sources,
}

fn format_minute(t: jiff::Timestamp) -> String {
    t.to_zoned_datetime(jiff::tz::TimeZone::UTC)
        .strftime("%Y-%m-%d %H:%M")
        .to_string()
}

fn format_second(t: jiff::Timestamp) -> String {
    t.to_zoned_datetime(jiff::tz::TimeZone::UTC)
        .strftime("%Y-%m-%d %H:%M:%S")
        .to_string()
}

fn print_sessions(sessions: &[vspomni::model::Session], format: &str) -> Result<()> {
    if format == "json" {
        println!("{}", serde_json::to_string_pretty(sessions)?);
        return Ok(());
    }
    if sessions.is_empty() {
        println!("no sessions found");
        return Ok(());
    }
    for s in sessions {
        let when = s
            .time_updated
            .map(format_minute)
            .unwrap_or_else(|| "?".into());
        println!(
            "{:<9} {:<26} {} — {}",
            s.source,
            s.id.chars().take(26).collect::<String>(),
            when,
            s.title
        );
        if !s.directory.is_empty() {
            println!("          {}", s.directory);
        }
        for m in &s.matches {
            let preview: String = m
                .preview
                .lines()
                .next()
                .unwrap_or("")
                .chars()
                .take(160)
                .collect();
            println!("          [{}] {}", m.kind, preview);
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
                if cli.verbose {
                    "debug".into()
                } else {
                    "warn".into()
                }
            }),
        )
        .with_writer(std::io::stderr)
        .init();

    let cfg = Config::load(cli.config.as_deref())?;
    let registry = Registry::build(&cfg)?;

    match cli.command {
        Command::Mcp => mcp::serve(&registry),
        Command::Recent { limit, format } => print_sessions(&registry.recent(limit)?, &format),
        Command::Search {
            text,
            limit,
            format,
        } => print_sessions(&registry.search(&text, limit)?, &format),
        Command::Messages { session_id, limit } => {
            let messages = registry.messages(&session_id, limit)?;
            if messages.is_empty() {
                println!("no messages for {session_id}");
            } else {
                for m in messages {
                    let when = m.time.map(format_second).unwrap_or_else(|| "?".into());
                    println!("[{} #{} {}] {}", m.kind, m.seq, when, m.preview);
                }
            }
            Ok(())
        }
        Command::Sources => {
            for a in &registry.adapters {
                println!("{}", a.name());
            }
            Ok(())
        }
    }
}
