//! Process configuration.
//!
//! The retained core needs a data root, an HTTP bind address, and the two model
//! names a turn uses. Everything else that used to live here (ontology paths,
//! module registry, codex lock) belonged to retired systems.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::MmError;

/// The configuration file `mm-serve` reads when no path is given.
pub const DEFAULT_CONFIG_PATH: &str = "config/server.toml";
/// The new server's data root. Legacy `data/` is deliberately untouched.
pub const DEFAULT_DATA_DIR: &str = "data/core";

/// Agent-loop selection and budgets (`[agent]`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AgentConfig {
    /// Loop id as registered (`"yoagent"`).
    pub default_loop: String,
    /// Maximum loop iterations per run.
    pub max_iterations: u32,
    /// Maximum model requests per run.
    pub max_model_requests: u32,
    /// Maximum tool calls per run.
    pub max_tool_calls: u32,
    /// Maximum input tokens per run.
    pub max_tokens: u32,
    /// Wall-clock budget per run in seconds (0 disables the deadline).
    pub timeout_seconds: u64,
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            default_loop: "yoagent".into(),
            max_iterations: 40,
            max_model_requests: 80,
            max_tool_calls: 200,
            max_tokens: 32_000,
            timeout_seconds: 900,
        }
    }
}

/// Runtime-environment selection and budgets (`[runtime_environment]`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RuntimeEnvironmentConfig {
    /// Backend id (`"bashkit"`).
    pub default: String,
    /// Lifetime policy: `ephemeral` | `session` | `named:<name>`.
    pub retention: String,
    /// Resource profile name (`"hardened"` — the only v1 profile).
    pub profile: String,
    /// Filesystem backing (`"memory"` — the only v1 backing).
    pub filesystem: String,
    /// Network posture (`"deny"`, or `allow:<host>,...`).
    pub network: String,
    /// Max commands per execution.
    pub max_commands_per_execution: u32,
    /// Max commands across the session.
    pub max_session_commands: u64,
    /// Max stdout bytes kept per execution.
    pub max_stdout_bytes: usize,
}

impl Default for RuntimeEnvironmentConfig {
    fn default() -> Self {
        Self {
            default: "bashkit".into(),
            retention: "session".into(),
            profile: "hardened".into(),
            filesystem: "memory".into(),
            network: "deny".into(),
            max_commands_per_execution: 1000,
            max_session_commands: 100_000,
            max_stdout_bytes: 512 * 1024,
        }
    }
}

/// Agentstream gateway posture (`[agentstream]`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AgentstreamConfig {
    /// When false, agent runs fail explicitly — never a silent fallback.
    pub enabled: bool,
    /// Journal every gateway call.
    pub logging: bool,
}

impl Default for AgentstreamConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            logging: true,
        }
    }
}

/// RDF graph backend selection (`[graph]`).
///
/// Phase 1 opens one cubecast engine per server process. `path` defaults to
/// `<data_dir>/graph`; `in_memory = true` forces a volatile store for tests.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GraphConfig {
    /// Backend id (`"cubecast"` — the only v1 value).
    pub backend: String,
    /// Explicit database directory. Defaults to `<data_dir>/graph`.
    pub path: Option<PathBuf>,
    /// Force an in-memory store even when a path is configured.
    pub in_memory: bool,
    /// Maximum RDF/XML fragment bytes handed to the LLM.
    pub max_fragment_bytes: usize,
    /// Conversation tail length for the topic protocol.
    pub tail_messages: usize,
}

impl Default for GraphConfig {
    fn default() -> Self {
        Self {
            backend: "cubecast".into(),
            path: None,
            in_memory: false,
            max_fragment_bytes: 65536,
            tail_messages: 12,
        }
    }
}

impl GraphConfig {
    /// Resolves the storage directory, defaulting to `<data_dir>/graph`.
    #[must_use]
    pub fn storage_path(&self, data_dir: &Path) -> PathBuf {
        self.path.clone().unwrap_or_else(|| data_dir.join("graph"))
    }
}

/// Being and user identity (`[being]`).
///
/// Names come from configuration only and are seeded into the RDF identity
/// and user graphs at boot. They are never guessed from account labels.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BeingConfig {
    /// The Being's configured name.
    pub being_name: String,
    /// The primary user's configured name.
    pub user_name: String,
    /// The user's role label.
    pub user_role: String,
}

impl Default for BeingConfig {
    fn default() -> Self {
        Self {
            being_name: "Configured Being Name".into(),
            user_name: "Configured User Name".into(),
            user_role: "primary-user".into(),
        }
    }
}

/// Native plugin modules (`[plugins]`).
///
/// Phase 1 only records the directories and autoload flag; loading arrives
/// in Phase 2 (`mm-sharedlib`). Modules live outside the workspace
/// (`exclude = ["modules/**"]`) so rebuilding one never rebuilds the host.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PluginsConfig {
    /// Directory holding `modules/<id>/manifest.json` + built libraries.
    pub dir: PathBuf,
    /// Build output root (`target/mm-modules/<id>/`).
    pub build_dir: PathBuf,
    /// Load all discovered modules at boot (Phase 2 behaviour).
    pub auto_load: bool,
    /// Allow `POST /api/plugins/{id}/reload {"rebuild": true}` to shell
    /// out to `scripts/mm-plugin.sh`. Default `false`: rebuilds stay a
    /// developer/CI action unless the operator opts in.
    pub allow_rebuild_via_api: bool,
}

impl Default for PluginsConfig {
    fn default() -> Self {
        Self {
            dir: PathBuf::from("modules"),
            build_dir: PathBuf::from("target/mm-modules"),
            auto_load: true,
            allow_rebuild_via_api: false,
        }
    }
}

/// The server configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Directory holding `server.lock` and `agentstream/`.
    pub data_dir: PathBuf,
    /// Interface to bind.
    pub bind: String,
    /// Port to bind.
    pub port: u16,
    /// The model every run uses.
    pub model: Option<String>,
    /// Bearer token gating the plugin/graph/context/system management
    /// routes. `MM_API_KEY` wins when set. Unset means open (loopback-only
    /// server, same posture as the turn routes).
    pub api_key: Option<String>,
    /// Master switch for the live plugin API (Phase 6). When false, the
    /// management routes return `403`.
    pub plugin_api_enabled: bool,
    /// Agent-loop selection and budgets.
    pub agent: AgentConfig,
    /// Runtime-environment selection and budgets.
    pub runtime_environment: RuntimeEnvironmentConfig,
    /// Agentstream gateway posture.
    pub agentstream: AgentstreamConfig,
    /// RDF graph backend selection.
    pub graph: GraphConfig,
    /// Being and user identity.
    pub being: BeingConfig,
    /// Native plugin modules.
    pub plugins: PluginsConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            data_dir: PathBuf::from(DEFAULT_DATA_DIR),
            bind: "127.0.0.1".into(),
            port: 8899,
            model: None,
            api_key: None,
            plugin_api_enabled: true,
            agent: AgentConfig::default(),
            runtime_environment: RuntimeEnvironmentConfig::default(),
            agentstream: AgentstreamConfig::default(),
            graph: GraphConfig::default(),
            being: BeingConfig::default(),
            plugins: PluginsConfig::default(),
        }
    }
}

impl Config {
    /// Read a configuration file. A missing file uses the defaults.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, MmError> {
        let path = path.as_ref();
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(path)
            .map_err(|error| MmError::Config(format!("cannot read {}: {error}", path.display())))?;
        Self::from_toml(&text)
    }

    /// Read `config/server.toml` relative to the process cwd.
    pub fn load_default() -> Result<Self, MmError> {
        Self::load(DEFAULT_CONFIG_PATH)
    }

    /// Parse a TOML document.
    pub fn from_toml(text: &str) -> Result<Self, MmError> {
        toml::from_str(text).map_err(|error| MmError::Config(error.to_string()))
    }

    /// A configuration for a self-contained data directory.
    pub fn for_data_dir(data_dir: impl Into<PathBuf>) -> Self {
        Self {
            data_dir: data_dir.into(),
            ..Self::default()
        }
    }
}

/// Load `.env` from the process cwd, if it exists.
pub fn load_project_env() -> Result<(), MmError> {
    let path = Path::new(".env");
    if path.exists() {
        dotenvy::from_path(path)
            .map_err(|error| MmError::Config(format!("cannot read .env: {error}")))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_use_the_new_data_root() {
        let config = Config::default();
        assert_eq!(config.data_dir, Path::new("data/core"));
        assert_eq!(config.bind, "127.0.0.1");
        assert_eq!(config.port, 8899);
    }

    #[test]
    fn a_partial_document_keeps_the_defaults() {
        let config = Config::from_toml("port = 9000\n").unwrap();
        assert_eq!(config.port, 9000);
        assert_eq!(config.data_dir, Path::new("data/core"));
    }

    #[test]
    fn unknown_keys_are_refused() {
        assert!(Config::from_toml("bogus = 1\n").is_err());
    }

    #[test]
    fn agent_sections_parse_with_defaults() {
        let config = Config::from_toml(
            "[agent]\ndefault_loop = \"yoagent\"\nmax_iterations = 10\n\
             [runtime_environment]\nretention = \"ephemeral\"\n\
             [agentstream]\nenabled = true\n",
        )
        .unwrap();
        assert_eq!(config.agent.default_loop, "yoagent");
        assert_eq!(config.agent.max_iterations, 10);
        assert_eq!(config.agent.max_tool_calls, 200);
        assert_eq!(config.runtime_environment.retention, "ephemeral");
        assert_eq!(config.runtime_environment.default, "bashkit");
        assert!(config.agentstream.enabled);
    }

    #[test]
    fn agent_sections_reject_unknown_keys() {
        assert!(Config::from_toml("[agent]\nbogus = 1\n").is_err());
        assert!(Config::from_toml("[agentstream]\nbogus = 1\n").is_err());
    }

    #[test]
    fn retired_three_pass_keys_are_refused() {
        // Phase 6 deleted the retired execution model: an old server.toml
        // carrying its keys fails loudly instead of silently ignoring them.
        assert!(Config::from_toml("judge_model = \"m\"\n").is_err());
        assert!(Config::from_toml("[budget]\nenabled = true\n").is_err());
        assert!(Config::from_toml("[verification]\nmax_retries = 5\n").is_err());
    }

    #[test]
    fn a_missing_file_is_the_default() {
        let config = Config::load("/definitely/not/server.toml").unwrap();
        assert_eq!(config, Config::default());
    }

    #[test]
    fn graph_being_plugins_sections_parse() {
        let config = Config::from_toml(
            "[graph]\nbackend = \"cubecast\"\nin_memory = true\nmax_fragment_bytes = 1024\n\
             [being]\nbeing_name = \"Test Being\"\nuser_name = \"Test User\"\n\
             [plugins]\nauto_load = false\n",
        )
        .unwrap();
        assert_eq!(config.graph.backend, "cubecast");
        assert!(config.graph.in_memory);
        assert_eq!(config.graph.max_fragment_bytes, 1024);
        assert_eq!(config.graph.tail_messages, 12);
        assert_eq!(config.being.being_name, "Test Being");
        assert_eq!(config.being.user_name, "Test User");
        assert_eq!(config.being.user_role, "primary-user");
        assert!(!config.plugins.auto_load);
    }

    #[test]
    fn graph_storage_path_defaults_to_data_dir() {
        let config = Config::default();
        assert_eq!(
            config.graph.storage_path(&config.data_dir),
            Path::new("data/core/graph")
        );
        let explicit = Config::from_toml("[graph]\npath = \"custom/graph\"\n").unwrap();
        assert_eq!(
            explicit.graph.storage_path(explicit.data_dir.as_path()),
            Path::new("custom/graph")
        );
    }

    #[test]
    fn phase_6_management_keys_parse_with_secure_defaults() {
        let config = Config::from_toml(
            "api_key = \"secret\"\nplugin_api_enabled = false\n\
             [plugins]\nallow_rebuild_via_api = true\n",
        )
        .unwrap();
        assert_eq!(config.api_key.as_deref(), Some("secret"));
        assert!(!config.plugin_api_enabled);
        assert!(config.plugins.allow_rebuild_via_api);
        // Secure-by-default: no key, API on, rebuilds off.
        let defaults = Config::default();
        assert_eq!(defaults.api_key, None);
        assert!(defaults.plugin_api_enabled);
        assert!(!defaults.plugins.allow_rebuild_via_api);
    }

    #[test]
    fn graph_sections_reject_unknown_keys() {
        assert!(Config::from_toml("[graph]\nbogus = 1\n").is_err());
        assert!(Config::from_toml("[being]\nbogus = 1\n").is_err());
        assert!(Config::from_toml("[plugins]\nbogus = 1\n").is_err());
    }
}
