//! Talk instance configuration.

use std::net::{IpAddr, ToSocketAddrs};
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::error::TalkError;

pub const DEFAULT_CONFIG_PATH: &str = "config/talk.toml";

fn default_api_key_env() -> String {
    String::new()
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TalkConfig {
    pub server: ServerConfig,
    pub llm: LlmSection,
    pub agent: AgentConfig,
    pub prompt: PromptConfig,
    pub plugins: PluginsConfig,
    pub storage: StorageConfig,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerConfig {
    pub bind: String,
    pub port: u16,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LlmSection {
    pub model: String,
    pub max_tokens: u32,
    pub temperature: f32,
    pub idle_timeout_seconds: u64,
    pub openai: OpenAiSection,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenAiSection {
    pub host: String,
    #[serde(default = "default_api_key_env")]
    pub api_key_env: String,
    /// Resolve the host once at server start and use its IP for requests.
    #[serde(default)]
    pub cache_ip: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentConfig {
    pub max_steps: usize,
    pub max_tool_calls: usize,
    pub max_history_messages: usize,
    pub max_history_chars: usize,
    pub turn_timeout_seconds: u64,
    pub tool_output_bytes: usize,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PromptConfig {
    pub path: PathBuf,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginsConfig {
    pub harness: String,
    pub pack: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StorageConfig {
    pub graph_path: PathBuf,
}

impl TalkConfig {
    /// Read and validate a Talk config file. Unknown keys are errors.
    pub fn load(path: &Path) -> Result<Self, TalkError> {
        let raw = std::fs::read_to_string(path).map_err(|error| {
            TalkError::Config(format!("cannot read {}: {error}", path.display()))
        })?;
        let cfg: Self = toml::from_str(&raw).map_err(|error| {
            TalkError::Config(format!("invalid config {}: {error}", path.display()))
        })?;
        cfg.validate()?;
        Ok(cfg)
    }

    /// Validate static rules that do not need a network call.
    pub fn validate(&self) -> Result<(), TalkError> {
        let bind: IpAddr = self
            .server
            .bind
            .parse()
            .map_err(|error| TalkError::Config(format!("invalid bind address: {error}")))?;
        if !bind.is_loopback() {
            return Err(TalkError::Config(format!(
                "refusing to bind {bind}: Talk listens on loopback only"
            )));
        }
        if self.server.port == 0 {
            return Err(TalkError::Config("server.port must not be zero".into()));
        }
        if self.llm.model.trim().is_empty() {
            return Err(TalkError::Config("llm.model must not be empty".into()));
        }
        if self.llm.max_tokens == 0 {
            return Err(TalkError::Config("llm.max_tokens must be above zero".into()));
        }
        if !(0.0..=2.0).contains(&self.llm.temperature) {
            return Err(TalkError::Config(
                "llm.temperature must be within 0.0..=2.0".into(),
            ));
        }
        if self.llm.idle_timeout_seconds == 0 {
            return Err(TalkError::Config(
                "llm.idle_timeout_seconds must be above zero".into(),
            ));
        }
        let host = self.llm.openai.host.trim().trim_end_matches('/');
        if host.is_empty() || !host.contains("://") {
            return Err(TalkError::Config(
                "llm.openai.host must be an http URL".into(),
            ));
        }
        if !self.llm.openai.api_key_env.trim().is_empty() {
            let name = self.llm.openai.api_key_env.trim();
            let value = std::env::var(name).map_err(|_| {
                TalkError::Config(format!(
                    "llm.openai.api_key_env names {name}, but it is not set"
                ))
            })?;
            if value.trim().is_empty() {
                return Err(TalkError::Config(format!(
                    "llm.openai.api_key_env names {name}, but it is empty"
                )));
            }
        }
        if self.agent.max_steps == 0
            || self.agent.max_tool_calls == 0
            || self.agent.max_history_messages == 0
            || self.agent.max_history_chars == 0
            || self.agent.turn_timeout_seconds == 0
            || self.agent.tool_output_bytes == 0
        {
            return Err(TalkError::Config(
                "all [agent] limits must be above zero".into(),
            ));
        }
        if self.prompt.path.as_os_str().is_empty() {
            return Err(TalkError::Config("prompt.path must not be empty".into()));
        }
        if self.plugins.harness.trim().is_empty() {
            return Err(TalkError::Config("plugins.harness must not be empty".into()));
        }
        if self.plugins.pack != "talk-core" {
            return Err(TalkError::Config(format!(
                "unknown plugin pack `{}`; only `talk-core` is available",
                self.plugins.pack
            )));
        }
        if self.storage.graph_path.as_os_str().is_empty() {
            return Err(TalkError::Config(
                "storage.graph_path must not be empty".into(),
            ));
        }
        Ok(())
    }

    /// The OpenAI-compatible API base. Accepts an origin or a URL ending in `/v1`.
    #[must_use]
    pub fn api_base(&self) -> String {
        let base = self.llm.openai.host.trim().trim_end_matches('/');
        if base.ends_with("/v1") {
            base.to_string()
        } else {
            format!("{base}/v1")
        }
    }

    /// The display host, without a trailing slash or path credentials.
    #[must_use]
    pub fn display_host(&self) -> String {
        self.llm.openai.host.trim().trim_end_matches('/').to_string()
    }

    /// Resolve the OpenAI host name to an IP address and return the rewritten
    /// host URL. The port and path stay the same. Only `http://` is supported.
    pub fn resolved_openai_host(&self) -> Result<String, TalkError> {
        rewrite_host_with_ip(&self.llm.openai.host)
    }
}

fn rewrite_host_with_ip(host: &str) -> Result<String, TalkError> {
    let trimmed = host.trim().trim_end_matches('/');
    let Some((scheme, rest)) = trimmed.split_once("://") else {
        return Err(TalkError::Config(
            "llm.openai.host must be an http URL".into(),
        ));
    };
    if !scheme.eq_ignore_ascii_case("http") {
        return Err(TalkError::Config(format!(
            "llm.openai.cache_ip supports only http URLs; cannot cache the IP for `{scheme}://`"
        )));
    }
    let (authority, path) = match rest.find('/') {
        Some(index) => rest.split_at(index),
        None => (rest, ""),
    };
    let (hostname, port_suffix, port) = parse_authority(authority, host)?;
    let ip = if let Ok(ip) = hostname.parse::<IpAddr>() {
        ip
    } else {
        let mut addresses = (hostname.as_str(), port).to_socket_addrs().map_err(|error| {
            TalkError::Config(format!(
                "cannot resolve llm.openai.host `{hostname}`: {error}"
            ))
        })?;
        addresses
            .next()
            .map(|address| address.ip())
            .ok_or_else(|| {
                TalkError::Config(format!(
                    "cannot resolve llm.openai.host `{hostname}`: no addresses"
                ))
            })?
    };
    let ip_text = match ip {
        IpAddr::V4(ip) => ip.to_string(),
        IpAddr::V6(ip) => format!("[{ip}]"),
    };
    Ok(format!("{scheme}://{ip_text}{port_suffix}{path}"))
}

fn parse_authority(authority: &str, host: &str) -> Result<(String, String, u16), TalkError> {
    if authority.is_empty() {
        return Err(TalkError::Config(format!(
            "llm.openai.host `{host}` has no host name"
        )));
    }
    if let Some(rest) = authority.strip_prefix('[') {
        let Some((hostname, after)) = rest.split_once(']') else {
            return Err(TalkError::Config(format!(
                "llm.openai.host `{host}` has an invalid IPv6 address"
            )));
        };
        if after.is_empty() {
            return Ok((hostname.to_string(), String::new(), 80));
        }
        let Some(port_text) = after.strip_prefix(':') else {
            return Err(TalkError::Config(format!(
                "llm.openai.host `{host}` has an invalid port"
            )));
        };
        let port = parse_port(port_text, host)?;
        return Ok((hostname.to_string(), format!(":{port_text}"), port));
    }
    if let Some((hostname, port_text)) = authority.rsplit_once(':') {
        let port = parse_port(port_text, host)?;
        return Ok((hostname.to_string(), format!(":{port_text}"), port));
    }
    Ok((authority.to_string(), String::new(), 80))
}

fn parse_port(port_text: &str, host: &str) -> Result<u16, TalkError> {
    port_text.parse::<u16>().map_err(|_| {
        TalkError::Config(format!(
            "llm.openai.host `{host}` has an invalid port `{port_text}`"
        ))
    })
}

/// Resolve the config path: explicit flag, then `TALK_CONFIG`, then default.
#[must_use]
pub fn resolve_config_path(explicit: Option<PathBuf>) -> PathBuf {
    explicit
        .or_else(|| std::env::var_os("TALK_CONFIG").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from(DEFAULT_CONFIG_PATH))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> String {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../config/talk.toml");
        std::fs::read_to_string(path).expect("config/talk.toml exists")
    }

    fn parse(raw: &str) -> Result<TalkConfig, TalkError> {
        let cfg: TalkConfig =
            toml::from_str(raw).map_err(|error| TalkError::Config(error.to_string()))?;
        cfg.validate()?;
        Ok(cfg)
    }

    #[test]
    fn repository_config_parses_and_resolves_api_base() {
        let cfg = parse(&sample()).unwrap();
        assert_eq!(cfg.llm.model, "ternary-bonsai-2-4b-mlx");
        assert_eq!(cfg.api_base(), "http://zincbook.local:8000/v1");
        assert!(cfg.llm.openai.cache_ip);
        assert_eq!(cfg.storage.graph_path, PathBuf::from("data/talk/graph"));
        assert_eq!(cfg.plugins.pack, "talk-core");
    }

    #[test]
    fn cache_ip_defaults_to_false_when_omitted() {
        let raw = sample().replace("cache_ip = true\n", "");
        let cfg = parse(&raw).unwrap();
        assert!(!cfg.llm.openai.cache_ip);
    }

    #[test]
    fn cached_host_uses_ip_with_the_same_port_and_path() {
        let resolved = rewrite_host_with_ip("http://localhost:8123/v1").unwrap();
        assert!(resolved.starts_with("http://"), "{resolved}");
        assert!(resolved.ends_with(":8123/v1"), "{resolved}");
        assert!(!resolved.contains("localhost"), "{resolved}");
        assert_eq!(
            rewrite_host_with_ip("http://127.0.0.1:8000/v1").unwrap(),
            "http://127.0.0.1:8000/v1"
        );
    }

    #[test]
    fn cached_host_rejects_https() {
        let error = rewrite_host_with_ip("https://example.test:8443/v1").unwrap_err();
        assert!(error.to_string().contains("only http"), "{error}");
    }

    #[test]
    fn host_ending_in_v1_is_not_doubled() {
        let raw = sample().replace(
            "host = \"http://zincbook.local:8000\"",
            "host = \"http://zincbook.local:8000/v1/\"",
        );
        let cfg = parse(&raw).unwrap();
        assert_eq!(cfg.api_base(), "http://zincbook.local:8000/v1");
    }

    #[test]
    fn unknown_keys_are_rejected() {
        let raw = sample().replace("port = 8901", "port = 8901\nsurprise = true");
        assert!(parse(&raw).is_err());
    }

    #[test]
    fn non_loopback_bind_is_rejected() {
        let raw = sample().replace("bind = \"127.0.0.1\"", "bind = \"0.0.0.0\"");
        let error = parse(&raw).unwrap_err();
        assert!(error.to_string().contains("loopback"), "{error}");
    }

    #[test]
    fn missing_named_api_key_env_is_a_boot_error() {
        let raw = sample().replace(
            "api_key_env = \"\"",
            "api_key_env = \"TALK_TEST_MISSING_API_KEY_ENV_42\"",
        );
        let error = parse(&raw).unwrap_err();
        assert!(error.to_string().contains("not set"), "{error}");
    }

    #[test]
    fn unknown_pack_is_rejected() {
        let raw = sample().replace("pack = \"talk-core\"", "pack = \"other\"");
        assert!(parse(&raw).is_err());
    }
}
