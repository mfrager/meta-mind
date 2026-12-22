//! `talk-cli` — start the pinned Chabeau TUI against the local Talk server.

#![forbid(unsafe_code)]

use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use chabeau::character::CharacterService;
use chabeau::ui::chat_loop::{run_chat, RunChatOptions};
use clap::Parser;
use talk_cli::adapter::Adapter;
use talk_cli::client::CanonicalClient;
use talk_pack::{resolve_config_path, TalkConfig};

const CHABEAU_TEMPLATE: &str = include_str!("../../../chabeau/config.toml");
const CHABEAU_DIR: &str = "data/talk/chabeau";
const PLACEHOLDER_KEY: &str = "talk-local";
const MODEL: &str = "talk";

#[derive(Parser, Debug)]
#[command(
    name = "talk-cli",
    version,
    about = "Open the Talk TUI through Chabeau"
)]
struct Cli {
    /// Talk configuration file. Defaults to TALK_CONFIG or config/talk.toml.
    #[arg(long, value_name = "PATH")]
    config: Option<PathBuf>,

    /// Talk server URL. Overrides TALK_URL and the server section in the config.
    #[arg(long, value_name = "URL")]
    url: Option<String>,
}

#[tokio::main]
async fn main() -> ExitCode {
    match run(Cli::parse()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("talk-cli: {error}");
            ExitCode::from(1)
        }
    }
}

async fn run(cli: Cli) -> Result<(), String> {
    let config_path = resolve_config_path(cli.config);
    let config = TalkConfig::load(&config_path).map_err(|error| error.to_string())?;
    let env_url = std::env::var("TALK_URL").ok();
    let talk_url = resolve_talk_url(cli.url.as_deref(), env_url.as_deref(), &config);
    ensure_server_reachable(&talk_url)?;

    let chabeau_dir = prepare_chabeau_dir(Path::new("."))?;
    let sessions_dir = chabeau_dir.join("sessions");
    std::fs::create_dir_all(&sessions_dir)
        .map_err(|error| format!("cannot create {}: {error}", sessions_dir.display()))?;
    std::env::set_var("CHABEAU_CONFIG_DIR", &chabeau_dir);
    std::env::set_var("CHABEAU_DATA_DIR", &sessions_dir);
    std::env::set_var("OPENAI_API_KEY", PLACEHOLDER_KEY);

    let client = CanonicalClient::new(&talk_url).map_err(|error| error.to_string())?;
    let adapter = Adapter::new(client);
    let handle = adapter
        .bind()
        .await
        .map_err(|error| format!("cannot start loopback adapter: {error}"))?;
    std::env::set_var("OPENAI_BASE_URL", format!("{}/v1", handle.url));

    let options = RunChatOptions {
        model: MODEL.to_string(),
        log: None,
        provider: None,
        env_only: true,
        character: None,
        persona: None,
        preset: None,
        disable_mcp: true,
        character_service: CharacterService::new(),
        session: None,
    };
    let chat_result = run_chat(options).await.map_err(|error| error.to_string());
    handle.shutdown().await;
    chat_result
}

fn resolve_talk_url(
    cli_url: Option<&str>,
    env_url: Option<&str>,
    config: &TalkConfig,
) -> String {
    let raw = cli_url
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .or_else(|| env_url.map(str::trim).filter(|value| !value.is_empty()))
        .map(str::to_string)
        .unwrap_or_else(|| talk_url_from_config(config));
    normalize_url(&raw)
}

fn talk_url_from_config(config: &TalkConfig) -> String {
    let bind = config
        .server
        .bind
        .parse::<std::net::IpAddr>()
        .map(|ip| match ip {
            std::net::IpAddr::V6(v6) => format!("[{v6}]"),
            other => other.to_string(),
        })
        .unwrap_or_else(|_| config.server.bind.clone());
    format!("http://{bind}:{}", config.server.port)
}

fn normalize_url(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    let with_scheme = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("http://{trimmed}")
    };
    with_scheme.trim_end_matches('/').to_string()
}

fn prepare_chabeau_dir(root: &Path) -> Result<PathBuf, String> {
    let dir = root.join(CHABEAU_DIR);
    std::fs::create_dir_all(&dir)
        .map_err(|error| format!("cannot create {}: {error}", dir.display()))?;
    let config_path = dir.join("config.toml");
    if !config_path.exists() {
        std::fs::write(&config_path, CHABEAU_TEMPLATE)
            .map_err(|error| format!("cannot write {}: {error}", config_path.display()))?;
    }
    Ok(std::fs::canonicalize(&dir).unwrap_or(dir))
}

fn ensure_server_reachable(talk_url: &str) -> Result<(), String> {
    let address = talk_url
        .strip_prefix("http://")
        .or_else(|| talk_url.strip_prefix("https://"))
        .unwrap_or(talk_url)
        .split('/')
        .next()
        .unwrap_or_default();
    let address = if address.contains(':') {
        address.to_string()
    } else if talk_url.starts_with("https://") {
        format!("{address}:443")
    } else {
        format!("{address}:80")
    };
    let addr: SocketAddr = address
        .parse()
        .or_else(|_| {
            address
                .to_socket_addrs()
                .ok()
                .and_then(|mut iter| iter.next())
                .ok_or(())
        })
        .map_err(|_| format!("invalid Talk URL: {talk_url}"))?;
    if TcpStream::connect_timeout(&addr, Duration::from_secs(2)).is_err() {
        return Err(format!(
            "Talk server is not reachable at {talk_url}. Start it with ./run-talk.sh server."
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_config() -> TalkConfig {
        let raw = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../config/talk.toml"),
        )
        .unwrap();
        let mut config: TalkConfig = toml::from_str(&raw).unwrap();
        config.prompt.path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../talk/prompts/system.md");
        config
    }

    #[test]
    fn talk_url_uses_config_then_env_then_cli() {
        let config = sample_config();
        let from_config = resolve_talk_url(None, None, &config);
        assert_eq!(
            from_config,
            format!("http://{}:{}", config.server.bind, config.server.port)
        );

        let from_env = resolve_talk_url(None, Some("http://127.0.0.1:9999/"), &config);
        assert_eq!(from_env, "http://127.0.0.1:9999");

        let from_cli = resolve_talk_url(
            Some("localhost:7777"),
            Some("http://127.0.0.1:9999"),
            &config,
        );
        assert_eq!(from_cli, "http://localhost:7777");
    }

    #[test]
    fn template_is_copied_once_and_is_valid_chabeau_config() {
        let temp = tempfile::tempdir().unwrap();
        let dir = prepare_chabeau_dir(temp.path()).unwrap();
        let config_path = dir.join("config.toml");
        assert!(config_path.exists());
        assert_eq!(std::fs::read_to_string(&config_path).unwrap(), CHABEAU_TEMPLATE);

        let parsed: chabeau::core::config::data::Config =
            toml::from_str(CHABEAU_TEMPLATE).unwrap();
        assert_eq!(parsed.markdown, Some(true));
        assert_eq!(parsed.syntax, Some(true));
        assert_eq!(parsed.builtin_presets, Some(false));
        assert_eq!(parsed.theme.as_deref(), Some("talk-robot"));
        let theme = parsed.get_custom_theme("talk-robot").unwrap();
        assert_eq!(theme.display_name, "Talk Robot");
        assert_eq!(theme.user_prefix.as_deref(), Some("#22d3ee,bold"));

        std::fs::write(&config_path, "theme = \"custom\"\n").unwrap();
        let again = prepare_chabeau_dir(temp.path()).unwrap();
        assert_eq!(again, dir);
        assert_eq!(
            std::fs::read_to_string(&config_path).unwrap(),
            "theme = \"custom\"\n"
        );
    }
}
