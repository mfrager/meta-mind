//! Talk instance configuration.

use std::collections::BTreeMap;
use std::net::{IpAddr, ToSocketAddrs};
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::error::TalkError;

pub const DEFAULT_CONFIG_PATH: &str = "config/talk.toml";

/// Root names that may appear in `[data].allowed_roots`.
pub const KNOWN_DATA_ROOTS: &[&str] = &[
    "user",
    "assistant",
    "conversation",
    "personality",
    "behavior",
    "relationship",
    "goals",
    "knowledge",
    "projects",
    "scripts",
    "requests",
];

/// Roots that are always denied even when listed in `[data].allowed_roots`.
pub const PROTECTED_DATA_ROOTS: &[&str] = &["runtime", "process", "scheduler"];

/// Hard limits for `[data]` values.
pub const MAX_DATA_ITEMS: usize = 1024;
pub const MAX_DATA_VALUE_BYTES: usize = 1_048_576;
pub const MAX_DATA_BATCH_BYTES: usize = 4_194_304;

/// Hard bounds for `[frames]` counts.
pub const MAX_FRAMES_SUSPENDED: usize = 32;
pub const MAX_FRAMES_KNOWN: usize = 1024;
pub const MAX_FRAMES_MISSING: usize = 1024;
pub const MAX_FRAMES_PLAN: usize = 128;
pub const MIN_FRAMES_UPDATE_BYTES: usize = 256;
pub const MAX_FRAMES_UPDATE_BYTES: usize = 16384;

/// Largest supported `[request].max_depth`.
pub const MAX_REQUEST_DEPTH: usize = 8;

pub const OVERLAP_POLICIES: &[&str] = &["skip", "queue", "allow", "replace"];
pub const MISSED_POLICIES: &[&str] = &["skip", "once"];
pub const PS_SCOPES: &[&str] = &["session", "global"];

fn default_api_key_env() -> String {
    String::new()
}

fn default_max_tool_result_chars() -> usize {
    8192
}

fn default_idle_timeout_seconds() -> u64 {
    60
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
    #[serde(default)]
    pub context: ContextConfig,
    #[serde(default)]
    pub frames: FramesConfig,
    #[serde(default)]
    pub data: DataConfig,
    #[serde(default)]
    pub request: RequestConfig,
    #[serde(default)]
    pub tasks: TasksConfig,
    #[serde(default)]
    pub scheduler: SchedulerConfig,
    #[serde(default)]
    pub models: BTreeMap<String, ModelProfile>,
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
    #[serde(default = "default_max_tool_result_chars")]
    pub max_tool_result_chars: usize,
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

/// Named model profile. It does not reuse `[llm.openai]` implicitly.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelProfile {
    pub model: String,
    pub max_tokens: u32,
    pub temperature: f32,
    pub host: String,
    #[serde(default = "default_idle_timeout_seconds")]
    pub idle_timeout_seconds: u64,
    #[serde(default = "default_api_key_env")]
    pub api_key_env: String,
    #[serde(default)]
    pub cache_ip: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ContextConfig {
    pub enabled: bool,
    pub compact_at: u8,
    pub compact_target: u8,
    pub hard_limit: u8,
    pub recent_turns: usize,
    pub output_reserve: usize,
    pub safety_margin: f64,
    pub window_tokens: usize,
    pub compression: String,
    pub reversible: bool,
    pub retention: String,
    pub ccr_path: PathBuf,
}

impl Default for ContextConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            compact_at: 65,
            compact_target: 50,
            hard_limit: 85,
            recent_turns: 4,
            output_reserve: 4096,
            safety_margin: 0.05,
            window_tokens: 8192,
            compression: "safe_agent_default".into(),
            reversible: true,
            retention: "keep_all".into(),
            ccr_path: PathBuf::from("data/talk/context/ccr.sqlite"),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct FramesConfig {
    pub enabled: bool,
    pub max_suspended: usize,
    pub max_known: usize,
    pub max_missing: usize,
    pub max_plan: usize,
    pub max_goal_chars: usize,
    pub max_update_bytes: usize,
    pub persist_suspended: bool,
    pub archive_completed: bool,
    pub completed_retention_seconds: u64,
    pub strict: bool,
}

impl Default for FramesConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            max_suspended: 8,
            max_known: 32,
            max_missing: 32,
            max_plan: 8,
            max_goal_chars: 512,
            max_update_bytes: 4096,
            persist_suspended: true,
            archive_completed: true,
            completed_retention_seconds: 2_592_000,
            strict: false,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct DataConfig {
    pub max_items: usize,
    pub max_value_bytes: usize,
    pub max_batch_bytes: usize,
    pub allowed_roots: Vec<String>,
}

impl Default for DataConfig {
    fn default() -> Self {
        Self {
            max_items: 64,
            max_value_bytes: 32_768,
            max_batch_bytes: 262_144,
            allowed_roots: KNOWN_DATA_ROOTS.iter().map(|root| (*root).into()).collect(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct RequestConfig {
    pub model: String,
    pub max_depth: usize,
    pub max_tokens: u32,
    pub temperature: f32,
    pub timeout_seconds: u64,
    pub max_context_bytes: usize,
    pub allow_tools: bool,
}

impl Default for RequestConfig {
    fn default() -> Self {
        Self {
            model: "default".into(),
            max_depth: 1,
            max_tokens: 1024,
            temperature: 0.2,
            timeout_seconds: 60,
            max_context_bytes: 32_768,
            allow_tools: false,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct TasksConfig {
    pub max_active_tasks: usize,
    pub max_schedules: usize,
    pub shell_timeout_seconds: u64,
    pub history_retention_seconds: u64,
    pub history_max_entries: usize,
    pub ps_scope: String,
}

impl Default for TasksConfig {
    fn default() -> Self {
        Self {
            max_active_tasks: 16,
            max_schedules: 128,
            shell_timeout_seconds: 30,
            history_retention_seconds: 3600,
            history_max_entries: 1024,
            ps_scope: "session".into(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct SchedulerConfig {
    pub enabled: bool,
    pub default_timezone: String,
    pub max_overlap: String,
    pub missed_policy: String,
    pub max_history_per_schedule: usize,
}

impl Default for SchedulerConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            default_timezone: "UTC".into(),
            max_overlap: "skip".into(),
            missed_policy: "skip".into(),
            max_history_per_schedule: 100,
        }
    }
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

    /// Parse and validate config text. Unknown keys are errors.
    pub fn parse(raw: &str) -> Result<Self, TalkError> {
        let cfg: Self = toml::from_str(raw)
            .map_err(|error| TalkError::Config(format!("invalid config: {error}")))?;
        cfg.validate()?;
        Ok(cfg)
    }

    /// Validate static rules that do not need a network call.
    pub fn validate(&self) -> Result<(), TalkError> {
        self.server
            .bind
            .parse::<IpAddr>()
            .map_err(|error| TalkError::Config(format!("invalid bind address: {error}")))?;
        if self.server.port == 0 {
            return Err(config_error("server", "port", "must not be zero"));
        }
        if self.llm.model.trim().is_empty() {
            return Err(config_error("llm", "model", "must not be empty"));
        }
        if self.llm.max_tokens == 0 {
            return Err(config_error("llm", "max_tokens", "must be above zero"));
        }
        if !(0.0..=2.0).contains(&self.llm.temperature) {
            return Err(config_error(
                "llm",
                "temperature",
                "must be within 0.0..=2.0",
            ));
        }
        if self.llm.idle_timeout_seconds == 0 {
            return Err(config_error(
                "llm",
                "idle_timeout_seconds",
                "must be above zero",
            ));
        }
        let host = self.llm.openai.host.trim().trim_end_matches('/');
        if host.is_empty() || !host.contains("://") {
            return Err(config_error("llm.openai", "host", "must be an http URL"));
        }
        validate_api_key_env("llm.openai", &self.llm.openai.api_key_env)?;
        for (key, value) in [
            ("max_steps", self.agent.max_steps),
            ("max_tool_calls", self.agent.max_tool_calls),
            ("max_history_messages", self.agent.max_history_messages),
            ("max_history_chars", self.agent.max_history_chars),
            ("tool_output_bytes", self.agent.tool_output_bytes),
            ("max_tool_result_chars", self.agent.max_tool_result_chars),
        ] {
            if value == 0 {
                return Err(config_error("agent", key, "must be above zero"));
            }
        }
        if self.agent.turn_timeout_seconds == 0 {
            return Err(config_error("agent", "turn_timeout_seconds", "must be above zero"));
        }
        if self.prompt.path.as_os_str().is_empty() {
            return Err(config_error("prompt", "path", "must not be empty"));
        }
        if self.plugins.harness.trim().is_empty() {
            return Err(config_error("plugins", "harness", "must not be empty"));
        }
        if self.plugins.pack != "talk-core" {
            return Err(config_error(
                "plugins",
                "pack",
                &format!(
                    "unknown plugin pack `{}`; only `talk-core` is available",
                    self.plugins.pack
                ),
            ));
        }
        if self.storage.graph_path.as_os_str().is_empty() {
            return Err(config_error("storage", "graph_path", "must not be empty"));
        }
        validate_context(&self.context)?;
        validate_frames(&self.frames)?;
        validate_data(&self.data)?;
        validate_models(&self.models)?;
        validate_request(&self.request, &self.models)?;
        validate_tasks(&self.tasks)?;
        validate_scheduler(&self.scheduler)?;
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

fn config_error(section: &str, key: &str, message: &str) -> TalkError {
    TalkError::Config(format!("{section}.{key}: {message}"))
}

fn validate_api_key_env(section: &str, api_key_env: &str) -> Result<(), TalkError> {
    if !api_key_env.trim().is_empty() {
        let name = api_key_env.trim();
        let value = std::env::var(name).map_err(|_| {
            TalkError::Config(format!("{section}.api_key_env names {name}, but it is not set"))
        })?;
        if value.trim().is_empty() {
            return Err(TalkError::Config(format!(
                "{section}.api_key_env names {name}, but it is empty"
            )));
        }
    }
    Ok(())
}

fn validate_host(section: &str, host: &str) -> Result<(), TalkError> {
    let trimmed = host.trim().trim_end_matches('/');
    if trimmed.is_empty() || !trimmed.contains("://") {
        return Err(config_error(section, "host", "must be an http URL"));
    }
    Ok(())
}

fn validate_temperature(section: &str, temperature: f32) -> Result<(), TalkError> {
    if !(0.0..=2.0).contains(&temperature) {
        return Err(config_error(section, "temperature", "must be within 0.0..=2.0"));
    }
    Ok(())
}

fn validate_context(context: &ContextConfig) -> Result<(), TalkError> {
    let compact_target = usize::from(context.compact_target);
    let compact_at = usize::from(context.compact_at);
    let hard_limit = usize::from(context.hard_limit);
    if !(compact_target > 0 && compact_target < compact_at && compact_at < hard_limit && hard_limit <= 100)
    {
        return Err(TalkError::Config(
            "context: require 0 < compact_target < compact_at < hard_limit <= 100".into(),
        ));
    }
    if context.output_reserve == 0 {
        return Err(config_error("context", "output_reserve", "must be above zero"));
    }
    if !(context.safety_margin >= 0.0 && context.safety_margin < 0.5) {
        return Err(config_error(
            "context",
            "safety_margin",
            "must be within 0.0..<0.5",
        ));
    }
    if context.window_tokens == 0 {
        return Err(config_error("context", "window_tokens", "must be above zero"));
    }
    if context.compression.trim().is_empty() {
        return Err(config_error("context", "compression", "must not be empty"));
    }
    if context.retention.trim().is_empty() {
        return Err(config_error("context", "retention", "must not be empty"));
    }
    if context.reversible && context.ccr_path.as_os_str().is_empty() {
        return Err(config_error(
            "context",
            "ccr_path",
            "is required when context.reversible = true",
        ));
    }
    Ok(())
}

fn validate_frames(frames: &FramesConfig) -> Result<(), TalkError> {
    if frames.max_suspended > MAX_FRAMES_SUSPENDED {
        return Err(config_error(
            "frames",
            "max_suspended",
            &format!("must be 0 to {MAX_FRAMES_SUSPENDED}"),
        ));
    }
    if frames.max_known == 0 || frames.max_known > MAX_FRAMES_KNOWN {
        return Err(config_error(
            "frames",
            "max_known",
            &format!("must be 1 to {MAX_FRAMES_KNOWN}"),
        ));
    }
    if frames.max_missing == 0 || frames.max_missing > MAX_FRAMES_MISSING {
        return Err(config_error(
            "frames",
            "max_missing",
            &format!("must be 1 to {MAX_FRAMES_MISSING}"),
        ));
    }
    if frames.max_plan == 0 || frames.max_plan > MAX_FRAMES_PLAN {
        return Err(config_error(
            "frames",
            "max_plan",
            &format!("must be 1 to {MAX_FRAMES_PLAN}"),
        ));
    }
    if frames.max_goal_chars == 0 {
        return Err(config_error("frames", "max_goal_chars", "must be above zero"));
    }
    if !(MIN_FRAMES_UPDATE_BYTES..=MAX_FRAMES_UPDATE_BYTES).contains(&frames.max_update_bytes) {
        return Err(config_error(
            "frames",
            "max_update_bytes",
            &format!("must be {MIN_FRAMES_UPDATE_BYTES} to {MAX_FRAMES_UPDATE_BYTES}"),
        ));
    }
    if frames.completed_retention_seconds == 0 {
        return Err(config_error(
            "frames",
            "completed_retention_seconds",
            "must be above zero",
        ));
    }
    Ok(())
}

fn validate_data(data: &DataConfig) -> Result<(), TalkError> {
    if data.max_items == 0 || data.max_items > MAX_DATA_ITEMS {
        return Err(config_error(
            "data",
            "max_items",
            &format!("must be 1 to {MAX_DATA_ITEMS}"),
        ));
    }
    if data.max_value_bytes == 0 || data.max_value_bytes > MAX_DATA_VALUE_BYTES {
        return Err(config_error(
            "data",
            "max_value_bytes",
            &format!("must be 1 to {MAX_DATA_VALUE_BYTES}"),
        ));
    }
    if data.max_batch_bytes == 0 || data.max_batch_bytes > MAX_DATA_BATCH_BYTES {
        return Err(config_error(
            "data",
            "max_batch_bytes",
            &format!("must be 1 to {MAX_DATA_BATCH_BYTES}"),
        ));
    }
    if data.allowed_roots.is_empty() {
        return Err(config_error("data", "allowed_roots", "must not be empty"));
    }
    let mut seen = std::collections::BTreeSet::new();
    for root in &data.allowed_roots {
        let root = root.trim();
        if root.is_empty() {
            return Err(config_error("data", "allowed_roots", "has an empty root"));
        }
        if PROTECTED_DATA_ROOTS.contains(&root) {
            return Err(config_error(
                "data",
                "allowed_roots",
                &format!("must not list protected root `{root}`"),
            ));
        }
        if !KNOWN_DATA_ROOTS.contains(&root) {
            return Err(config_error(
                "data",
                "allowed_roots",
                &format!("unknown root `{root}`"),
            ));
        }
        if !seen.insert(root) {
            return Err(config_error(
                "data",
                "allowed_roots",
                &format!("has overlapping root `{root}`"),
            ));
        }
    }
    Ok(())
}

fn validate_models(models: &BTreeMap<String, ModelProfile>) -> Result<(), TalkError> {
    for (name, profile) in models {
        let section = format!("models.{name}");
        if name.trim().is_empty() {
            return Err(config_error("models", "name", "must not be empty"));
        }
        if name == "default" {
            return Err(config_error(
                "models",
                "default",
                "profile name `default` is reserved for [llm]",
            ));
        }
        if profile.model.trim().is_empty() {
            return Err(config_error(&section, "model", "must not be empty"));
        }
        validate_host(&section, &profile.host)?;
        if profile.max_tokens == 0 {
            return Err(config_error(&section, "max_tokens", "must be above zero"));
        }
        validate_temperature(&section, profile.temperature)?;
        if profile.idle_timeout_seconds == 0 {
            return Err(config_error(
                &section,
                "idle_timeout_seconds",
                "must be above zero",
            ));
        }
        validate_api_key_env(&section, &profile.api_key_env)?;
    }
    Ok(())
}

fn validate_request(
    request: &RequestConfig,
    models: &BTreeMap<String, ModelProfile>,
) -> Result<(), TalkError> {
    if request.model.trim().is_empty() {
        return Err(config_error("request", "model", "must not be empty"));
    }
    if request.model != "default" && !models.contains_key(&request.model) {
        return Err(config_error(
            "request",
            "model",
            &format!("names unknown profile `{}`", request.model),
        ));
    }
    if request.max_depth > MAX_REQUEST_DEPTH {
        return Err(config_error(
            "request",
            "max_depth",
            &format!("must be 0 to {MAX_REQUEST_DEPTH}"),
        ));
    }
    if request.max_tokens == 0 {
        return Err(config_error("request", "max_tokens", "must be above zero"));
    }
    validate_temperature("request", request.temperature)?;
    if request.timeout_seconds == 0 {
        return Err(config_error("request", "timeout_seconds", "must be above zero"));
    }
    if request.max_context_bytes == 0 {
        return Err(config_error(
            "request",
            "max_context_bytes",
            "must be above zero",
        ));
    }
    Ok(())
}

fn validate_tasks(tasks: &TasksConfig) -> Result<(), TalkError> {
    if tasks.max_active_tasks == 0 {
        return Err(config_error("tasks", "max_active_tasks", "must be above zero"));
    }
    if tasks.max_schedules == 0 {
        return Err(config_error("tasks", "max_schedules", "must be above zero"));
    }
    if tasks.shell_timeout_seconds == 0 {
        return Err(config_error(
            "tasks",
            "shell_timeout_seconds",
            "must be above zero",
        ));
    }
    if tasks.history_retention_seconds == 0 {
        return Err(config_error(
            "tasks",
            "history_retention_seconds",
            "must be above zero",
        ));
    }
    if tasks.history_max_entries == 0 {
        return Err(config_error(
            "tasks",
            "history_max_entries",
            "must be above zero",
        ));
    }
    if !PS_SCOPES.contains(&tasks.ps_scope.as_str()) {
        return Err(config_error(
            "tasks",
            "ps_scope",
            &format!(
                "must be one of {}; got `{}`",
                PS_SCOPES.join(", "),
                tasks.ps_scope
            ),
        ));
    }
    Ok(())
}

fn validate_scheduler(scheduler: &SchedulerConfig) -> Result<(), TalkError> {
    if scheduler.default_timezone.parse::<chrono_tz::Tz>().is_err() {
        return Err(config_error(
            "scheduler",
            "default_timezone",
            &format!("unknown timezone `{}`", scheduler.default_timezone),
        ));
    }
    if !OVERLAP_POLICIES.contains(&scheduler.max_overlap.as_str()) {
        return Err(config_error(
            "scheduler",
            "max_overlap",
            &format!(
                "must be one of {}; got `{}`",
                OVERLAP_POLICIES.join(", "),
                scheduler.max_overlap
            ),
        ));
    }
    if !MISSED_POLICIES.contains(&scheduler.missed_policy.as_str()) {
        return Err(config_error(
            "scheduler",
            "missed_policy",
            &format!(
                "must be one of {}; got `{}`",
                MISSED_POLICIES.join(", "),
                scheduler.missed_policy
            ),
        ));
    }
    if scheduler.max_history_per_schedule == 0 {
        return Err(config_error(
            "scheduler",
            "max_history_per_schedule",
            "must be above zero",
        ));
    }
    Ok(())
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
        TalkConfig::parse(raw)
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
    fn wildcard_bind_is_accepted() {
        let cfg = parse(&sample()).unwrap();
        assert_eq!(cfg.server.bind, "0.0.0.0");
    }

    #[test]
    fn invalid_bind_is_rejected() {
        let raw = sample().replace("bind = \"0.0.0.0\"", "bind = \"not-an-ip\"");
        let error = parse(&raw).unwrap_err();
        assert!(error.to_string().contains("invalid bind address"), "{error}");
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

    #[test]
    fn minimal_old_config_gets_new_defaults() {
        let raw = "\
[server]
bind = \"127.0.0.1\"
port = 8901

[llm]
model = \"m\"
max_tokens = 10
temperature = 0.2
idle_timeout_seconds = 5

[llm.openai]
host = \"http://127.0.0.1:8000\"

[agent]
max_steps = 2
max_tool_calls = 2
max_history_messages = 2
max_history_chars = 2
turn_timeout_seconds = 5
tool_output_bytes = 10

[prompt]
path = \"prompt.md\"

[plugins]
harness = \"talk\"
pack = \"talk-core\"

[storage]
graph_path = \"graph\"
";
        let cfg = parse(raw).unwrap();
        assert_eq!(cfg.agent.max_tool_result_chars, 8192);
        assert_eq!(cfg.context.compact_at, 65);
        assert_eq!(cfg.frames.max_suspended, 8);
        assert_eq!(cfg.data.max_items, 64);
        assert_eq!(cfg.request.max_depth, 1);
        assert_eq!(cfg.tasks.ps_scope, "session");
        assert_eq!(cfg.scheduler.default_timezone, "UTC");
    }
}
