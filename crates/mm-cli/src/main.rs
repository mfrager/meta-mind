//! `mm` binary: parse flags, resolve profile, dispatch one command.
//!
//! Exit codes: `0` on success, `1` on usage errors, `2` on server/transport
//! failures (so scripts can tell a bad flag from a failed server call).

#![forbid(unsafe_code)]

use clap::Parser;
use mm_cli::cli::{Cli, Command, TopicCommand};
use mm_cli::client::{build_request, needs_confirm, resolve_config, Connection};

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    match run(cli).await {
        Ok(()) => {}
        Err(mm_cli::client::CliError::Usage(message)) => {
            eprintln!("mm: {message}");
            std::process::exit(1);
        }
        Err(error) => {
            eprintln!("mm: {error}");
            std::process::exit(2);
        }
    }
}

async fn run(cli: Cli) -> Result<(), mm_cli::client::CliError> {
    if matches!(cli.command, Command::Shell) {
        return run_shell(&cli).await;
    }
    let config = resolve_config(&cli);
    let connection = Connection::new(config, cli.dry_run, cli.yes);
    dispatch(&connection, &cli.command).await
}

async fn dispatch(
    connection: &Connection,
    command: &Command,
) -> Result<(), mm_cli::client::CliError> {
    if let Command::Topic(args) = command {
        if matches!(args.command, TopicCommand::Refresh) && !connection.dry_run {
            return Err(mm_cli::client::CliError::Usage(
                "topic refresh has no HTTP endpoint in v1: the topic is derived inside the loop by the topic.refresh tool (GET /api/topic shows the current label)"
                    .into(),
            ));
        }
    }
    if !connection.dry_run {
        if let Some(prompt) = needs_confirm(command, connection.assume_yes) {
            if !connection.confirm(&prompt) {
                eprintln!("mm: aborted");
                std::process::exit(1);
            }
        }
    }
    let mut spec = build_request(command)?;
    // `--url` downloads client-side (the server rejects raw URLs in v1).
    if !connection.dry_run {
        if let Command::Plugin(args) = command {
            if let mm_cli::cli::PluginCommand::Install(install) = &args.command {
                if let Some(url) = install.url.as_deref().filter(|u| !u.trim().is_empty()) {
                    let dir = mm_cli::client::download_package(url)?;
                    let manifest = match (&install.manifest, &install.manifest_file) {
                        (Some(raw), None) => Some(raw.clone()),
                        (None, Some(path)) => {
                            Some(std::fs::read_to_string(path).map_err(|error| {
                                mm_cli::client::CliError::Usage(format!(
                                    "cannot read {}: {error}",
                                    path.display()
                                ))
                            })?)
                        }
                        _ => None,
                    };
                    let manifest = manifest.map(|raw| {
                        serde_json::from_str::<serde_json::Value>(&raw)
                            .unwrap_or(serde_json::Value::String(raw))
                    });
                    spec = mm_cli::client::RequestSpec {
                        method: "POST".into(),
                        path: "/api/plugins/install".into(),
                        body: Some(serde_json::json!({
                            "path": dir.display().to_string(),
                            "manifest": manifest,
                            "enable": install.enable,
                        })),
                    };
                }
            }
        }
    }
    let value = connection.send(&spec).await?;
    connection.print(&value)
}

async fn run_shell(cli: &Cli) -> Result<(), mm_cli::client::CliError> {
    use std::io::BufRead as _;
    eprintln!("mm shell: type `help`, `exit`, or one command per line (e.g. `plugin list`).");
    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let line = line.unwrap_or_default();
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if matches!(line, "exit" | "quit") {
            break;
        }
        if line == "help" {
            eprintln!("commands: plugin list|status|enable|disable|reload|install|uninstall, graph query, context assemble, topic show, system status|capabilities, server health|sessions");
            continue;
        }
        let mut argv = vec!["mm".to_owned()];
        argv.extend(line.split_whitespace().map(ToOwned::to_owned));
        match Cli::try_parse_from(argv) {
            Ok(parsed) => {
                if matches!(parsed.command, Command::Shell) {
                    eprintln!("mm: already in the shell");
                    continue;
                }
                let conn = Connection::new(
                    resolve_config(&parsed),
                    parsed.dry_run || cli.dry_run,
                    parsed.yes || cli.yes,
                );
                if let Err(error) = dispatch(&conn, &parsed.command).await {
                    eprintln!("mm: {error}");
                }
            }
            Err(error) => {
                let _ = error.print();
            }
        }
    }
    Ok(())
}
