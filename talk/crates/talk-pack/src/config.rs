//! Talk instance configuration.

use std::net::IpAddr;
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
        assert_eq!(cfg.storage.graph_path, PathBuf::from("data/talk/graph"));
        assert_eq!(cfg.plugins.pack, "talk-core");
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
