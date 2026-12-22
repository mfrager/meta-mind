//! `talkd` — Talk server and boot check.

#![forbid(unsafe_code)]

use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use clap::Parser;
use talk_pack::{resolve_config_path, TalkConfig};
use talkd::{router, AppState};

#[derive(Parser, Debug)]
#[command(
    name = "talkd",
    version,
    about = "Talk server and boot check"
)]
struct Cli {
    /// Configuration file. Defaults to TALK_CONFIG or config/talk.toml.
    #[arg(long, value_name = "PATH")]
    config: Option<PathBuf>,

    /// Boot through the plugin manager, verify bindings, then exit.
    #[arg(long)]
    check: bool,
}

#[tokio::main]
async fn main() -> ExitCode {
    match run(Cli::parse()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("talkd: {error}");
            ExitCode::from(1)
        }
    }
}

async fn run(cli: Cli) -> Result<(), String> {
    let path = resolve_config_path(cli.config);
    let config = TalkConfig::load(&path).map_err(|error| error.to_string())?;
    let booted = talk_pack::boot(config).map_err(|error| error.to_string())?;

    if cli.check {
        let health = booted.runtime.health();
        println!("talkd check: ok");
        println!("config: {}", path.display());
        println!("model: {}", health.model);
        println!("host: {}", health.host);
        println!("graph: {}", health.graph_path.display());
        println!("graph_revision: {}", health.graph_revision);
        println!(
            "plugins: {}",
            booted.manager.live_plugins().join(", ")
        );
        println!(
            "active_bindings: {}",
            booted.active_bindings.join(", ")
        );
        return Ok(());
    }

    let bind: IpAddr = booted
        .config
        .server
        .bind
        .parse()
        .map_err(|error| format!("invalid bind address: {error}"))?;
    let addr = SocketAddr::from((bind, booted.config.server.port));
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|error| format!("cannot bind {addr}: {error}"))?;
    let actual = listener
        .local_addr()
        .map_err(|error| error.to_string())?;
    let state = Arc::new(AppState::from_booted(booted));
    state
        .start_scheduler(Duration::from_secs(1))
        .map_err(|error| error.to_string())?;
    eprintln!(
        "talkd listening on http://{actual} (graph {})",
        state.runtime.graph_path.display()
    );
    let result = axum::serve(listener, router(state.clone()))
        .with_graceful_shutdown(shutdown_signal())
        .await
        .map_err(|error| error.to_string());
    state.shutdown("server shutdown");
    result
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut terminate = signal(SignalKind::terminate())
            .expect("install SIGTERM handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = terminate.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}
