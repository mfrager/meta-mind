//! Connection, profiles, output, dry-run, and confirm (Phase 7).
//!
//! Ports the `ontology-cli` mechanics 1:1: env vars (`MM_SERVER`,
//! `MM_API_KEY`, `MM_PROFILE`, `MM_CLI_CONFIG`), named profiles in
//! `~/.config/mm/cli.toml`, a 300 s timeout, `--dry-run` printing the exact
//! HTTP request, table rendering for `items` arrays, and destructive `confirm()`
//! with `--yes` / non-TTY auto-allow.

use std::collections::BTreeMap;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::time::Duration;

use clap::ValueEnum;
use serde::{Deserialize, Serialize};

use crate::cli::{
    AssembleArgs, Cli, Command, ContextCommand, DisableArgs, GraphCommand, GraphQueryArgs,
    InstallArgs, PluginCommand, ReloadArgs, ServerCommand, SystemCommand, TopicCommand,
    UninstallArgs,
};

/// Request timeout (matches `onto`).
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(300);

/// Default server base URL.
pub const DEFAULT_SERVER: &str = "http://127.0.0.1:8899";

/// Modules whose disable is destructive (matches the server gate).
pub const CORE_MODULES: &[&str] = &["capabilities", "conversation"];

/// Output rendering.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OutputFormat {
    /// Pretty JSON (default).
    #[default]
    Json,
    /// YAML.
    Yaml,
    /// Human-readable table for arrays, pretty JSON fallback.
    Table,
}

/// One HTTP call the CLI is about to make (pure data: dry-run goldens and
/// the OpenAPI drift test assert on this without a server).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestSpec {
    /// HTTP method (`GET`, `POST`, `DELETE`).
    pub method: String,
    /// Path (e.g. `/api/plugins/identity/enable`).
    pub path: String,
    /// JSON body (None for bodyless reads/enables).
    pub body: Option<serde_json::Value>,
}

/// Resolved connection settings: flags > env > profile > defaults.
#[derive(Debug, Clone)]
pub struct EffectiveConfig {
    /// Server base URL (no trailing `/`).
    pub server: String,
    /// Bearer token (None means the server is open).
    pub api_key: Option<String>,
    /// Output rendering.
    pub output: OutputFormat,
}

/// Live connection: where to send [`RequestSpec`]s and how to render them.
#[derive(Debug, Clone)]
pub struct Connection {
    /// Server base URL (no trailing `/`).
    pub server: String,
    /// Bearer token.
    pub api_key: Option<String>,
    /// Output rendering.
    pub output: OutputFormat,
    /// Print requests instead of sending them.
    pub dry_run: bool,
    /// Skip destructive confirms.
    pub assume_yes: bool,
}

/// CLI failures.
#[derive(Debug, thiserror::Error)]
pub enum CliError {
    /// Bad flags or inputs (no HTTP call made).
    #[error("{0}")]
    Usage(String),
    /// The server answered with an error status.
    #[error("request failed: {method} {url} -> {status}: {message}")]
    Server {
        /// HTTP method.
        method: String,
        /// Full URL.
        url: String,
        /// HTTP status.
        status: u16,
        /// Server `{error, code}` message.
        message: String,
    },
    /// Transport failure.
    #[error("transport error: {0}")]
    Transport(String),
    /// Output rendering failure.
    #[error("output error: {0}")]
    Output(String),
}

/// One named profile in the config file.
#[derive(Debug, Clone, Default, Deserialize)]
struct Profile {
    /// Server base URL.
    #[serde(default)]
    server: Option<String>,
    /// Bearer token.
    #[serde(default)]
    api_key: Option<String>,
    /// Output rendering name.
    #[serde(default)]
    output: Option<String>,
}

/// Config file shape: `[profiles.<name>]` tables.
#[derive(Debug, Clone, Default, Deserialize)]
struct CliConfigFile {
    /// Named profiles.
    #[serde(default)]
    profiles: BTreeMap<String, Profile>,
}

/// Config file path: `MM_CLI_CONFIG` wins, else `~/.config/mm/cli.toml`.
#[must_use]
pub fn config_file_path() -> PathBuf {
    if let Some(path) = std::env::var_os("MM_CLI_CONFIG").map(PathBuf::from) {
        return path;
    }
    home_dir()
        .map(|home| home.join(".config").join("mm").join("cli.toml"))
        .unwrap_or_else(|| PathBuf::from(".config/mm/cli.toml"))
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
}

fn parse_output_name(name: &str) -> Option<OutputFormat> {
    match name.trim().to_ascii_lowercase().as_str() {
        "json" => Some(OutputFormat::Json),
        "yaml" | "yml" => Some(OutputFormat::Yaml),
        "table" => Some(OutputFormat::Table),
        _ => None,
    }
}

/// Resolve flags > env > profile > defaults into an [`EffectiveConfig`].
///
/// `MM_SERVER` / `MM_API_KEY` / `MM_PROFILE` are already applied by Clap
/// `env` on the flag layer; this function only adds the profile layer.
#[must_use]
pub fn resolve_config(cli: &Cli) -> EffectiveConfig {
    let mut server = cli.server.clone();
    let mut api_key = cli.api_key.clone();
    let mut output = cli.output;
    let profile_name = cli.profile.clone().filter(|name| !name.trim().is_empty());
    if server.is_none() || api_key.is_none() || output.is_none() {
        let path = config_file_path();
        if let Ok(text) = std::fs::read_to_string(&path) {
            if let Ok(file) = toml::from_str::<CliConfigFile>(&text) {
                let selected = profile_name
                    .as_deref()
                    .and_then(|name| file.profiles.get(name))
                    .or_else(|| {
                        profile_name
                            .is_none()
                            .then(|| file.profiles.get("default"))
                            .flatten()
                    });
                if let Some(profile) = selected {
                    if server.is_none() {
                        server = profile.server.clone();
                    }
                    if api_key.is_none() {
                        api_key = profile.api_key.clone().filter(|key| !key.trim().is_empty());
                    }
                    if output.is_none() {
                        output = profile.output.as_deref().and_then(parse_output_name);
                    }
                }
            }
        }
    }
    EffectiveConfig {
        server: normalize_server(&server.unwrap_or_else(|| DEFAULT_SERVER.to_owned())),
        api_key: api_key.filter(|key| !key.trim().is_empty()),
        output: output.unwrap_or_default(),
    }
}

fn normalize_server(server: &str) -> String {
    let trimmed = server.trim();
    if trimmed.is_empty() {
        return DEFAULT_SERVER.to_owned();
    }
    trimmed.trim_end_matches('/').to_owned()
}

impl Connection {
    /// Build a connection from resolved config plus run-mode flags.
    #[must_use]
    pub fn new(config: EffectiveConfig, dry_run: bool, assume_yes: bool) -> Self {
        Self {
            server: config.server,
            api_key: config.api_key,
            output: config.output,
            dry_run,
            assume_yes,
        }
    }

    /// Full URL for a path.
    #[must_use]
    pub fn url(&self, path: &str) -> String {
        format!("{}{}", self.server, path)
    }

    /// Send a spec (or print it for `--dry-run`) and return the JSON body.
    pub async fn send(&self, spec: &RequestSpec) -> Result<serde_json::Value, CliError> {
        if self.dry_run {
            print_dry_run(self, spec);
            return Ok(dry_run_value(self, spec));
        }
        let client = reqwest::Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .build()
            .map_err(|error| CliError::Transport(error.to_string()))?;
        let url = self.url(&spec.path);
        let mut request = match spec.method.as_str() {
            "GET" => client.get(&url),
            "POST" => client.post(&url),
            "DELETE" => client.delete(&url),
            method => return Err(CliError::Usage(format!("unknown method {method}"))),
        };
        if let Some(key) = self.api_key.as_deref() {
            request = request.bearer_auth(key);
        }
        if let Some(body) = spec.body.clone() {
            request = request.json(&body);
        }
        let response = request.send().await.map_err(|error| {
            if error.is_timeout() {
                CliError::Transport(format!("timed out after 300s: {url} ({error})"))
            } else {
                CliError::Transport(format!("{url}: {error}"))
            }
        })?;
        let status = response.status().as_u16();
        let retry_after = response
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .map(ToOwned::to_owned);
        let value = response
            .json::<serde_json::Value>()
            .await
            .unwrap_or(serde_json::Value::Null);
        if (200..300).contains(&status) {
            return Ok(value);
        }
        let mut message = value
            .get("error")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("request failed")
            .to_owned();
        if let Some(code) = value.get("code").and_then(serde_json::Value::as_str) {
            message = format!("{message} (code: {code})");
        }
        if status == 429 {
            if let Some(retry) = retry_after {
                message = format!("{message} (retry after {retry}s)");
            }
        }
        Err(CliError::Server {
            method: spec.method.clone(),
            url,
            status,
            message,
        })
    }

    /// Render a JSON value to stdout.
    pub fn print(&self, value: &serde_json::Value) -> Result<(), CliError> {
        match self.output {
            OutputFormat::Json => println!(
                "{}",
                serde_json::to_string_pretty(value)
                    .map_err(|error| CliError::Output(error.to_string()))?
            ),
            OutputFormat::Yaml => print!(
                "{}",
                serde_yaml::to_string(value)
                    .map_err(|error| CliError::Output(error.to_string()))?
            ),
            OutputFormat::Table => println!("{}", render_table(value)),
        }
        Ok(())
    }

    /// Destructive gate: `--yes` or non-TTY auto-allows (matches `onto`);
    /// otherwise prompt on stdin. Pure TTY prompt; never used for dry runs
    /// (callers skip `confirm` when `dry_run` is set).
    pub fn confirm(&self, prompt: &str) -> bool {
        if self.assume_yes {
            return true;
        }
        if !std::io::stdin().is_terminal() {
            eprintln!("{prompt} [auto-allow: stdin is not a TTY]");
            return true;
        }
        eprint!("{prompt} [y/N]: ");
        use std::io::Write as _;
        let _ = std::io::stderr().flush();
        let mut line = String::new();
        if std::io::stdin().read_line(&mut line).is_err() {
            return false;
        }
        matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes")
    }
}

fn print_dry_run(connection: &Connection, spec: &RequestSpec) {
    println!("{} {}", spec.method, connection.url(&spec.path));
    if let Some(key) = connection.api_key.as_deref() {
        let tail = key.len().saturating_sub(4);
        println!("authorization: Bearer ***{}", &key[tail..]);
    }
    if let Some(body) = spec.body.as_ref() {
        println!(
            "{}",
            serde_json::to_string_pretty(body).unwrap_or_else(|_| body.to_string())
        );
    }
}

fn dry_run_value(connection: &Connection, spec: &RequestSpec) -> serde_json::Value {
    serde_json::json!({
        "dry_run": true,
        "method": spec.method,
        "url": connection.url(&spec.path),
        "body": spec.body,
    })
}

/// Render `items`-style arrays as a table (like `onto --output table`).
#[must_use]
pub fn render_table(value: &serde_json::Value) -> String {
    if let Some(plugins) = value.get("plugins").and_then(serde_json::Value::as_array) {
        let rows = plugins
            .iter()
            .map(|entry| {
                vec![
                    cell(entry, "id"),
                    cell(entry, "state"),
                    cell(entry, "version"),
                    entry
                        .get("capabilities")
                        .and_then(serde_json::Value::as_array)
                        .map(|caps| caps.len().to_string())
                        .unwrap_or_default(),
                ]
            })
            .collect::<Vec<_>>();
        return format_table(&["ID", "STATE", "VERSION", "CAPS"], &rows);
    }
    if let Some(caps) = value
        .get("capabilities")
        .and_then(serde_json::Value::as_array)
    {
        let rows = caps
            .iter()
            .map(|entry| vec![cell(entry, "capability"), cell(entry, "owner")])
            .collect::<Vec<_>>();
        return format_table(&["CAPABILITY", "OWNER"], &rows);
    }
    if let Some(triples) = value.get("triples").and_then(serde_json::Value::as_array) {
        let mut out = String::new();
        out.push_str(&format!(
            "# {} ({}/{})\n",
            value
                .get("graph")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("graph"),
            triples.len(),
            value
                .get("quads")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0),
        ));
        for triple in triples {
            out.push_str(triple.as_str().unwrap_or("?"));
            out.push('\n');
        }
        return out;
    }
    if let Some(modules) = value.get("modules").and_then(serde_json::Value::as_array) {
        let rows = modules
            .iter()
            .map(|entry| {
                vec![
                    cell(entry, "id"),
                    cell(entry, "state"),
                    cell(entry, "version"),
                ]
            })
            .collect::<Vec<_>>();
        return format_table(&["ID", "STATE", "VERSION"], &rows);
    }
    serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string())
}

fn cell(entry: &serde_json::Value, key: &str) -> String {
    entry
        .get(key)
        .map(|value| match value {
            serde_json::Value::String(text) => text.clone(),
            other => other.to_string(),
        })
        .unwrap_or_default()
}

fn format_table(headers: &[&str], rows: &[Vec<String>]) -> String {
    let mut widths = headers
        .iter()
        .map(|header| header.len())
        .collect::<Vec<_>>();
    for row in rows {
        for (index, value) in row.iter().enumerate() {
            if index < widths.len() {
                widths[index] = widths[index].max(value.len());
            }
        }
    }
    let mut out = String::new();
    for (index, header) in headers.iter().enumerate() {
        if index > 0 {
            out.push_str("  ");
        }
        out.push_str(&pad(header, widths[index]));
    }
    out.push('\n');
    for row in rows {
        for (index, value) in row.iter().enumerate() {
            if index > 0 {
                out.push_str("  ");
            }
            out.push_str(&pad(value, widths[index]));
        }
        out.push('\n');
    }
    out
}

fn pad(text: &str, width: usize) -> String {
    let mut padded = text.to_owned();
    while padded.len() < width {
        padded.push(' ');
    }
    padded
}

/// Read `--input` / `--manifest`: `@path` reads a file, otherwise the raw
/// string (parsed as JSON when possible, kept as a string otherwise).
pub fn read_json_arg(raw: Option<&str>) -> Result<Option<serde_json::Value>, CliError> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    if let Some(path) = raw.strip_prefix('@') {
        let text = std::fs::read_to_string(path)
            .map_err(|error| CliError::Usage(format!("cannot read {path}: {error}")))?;
        return Ok(Some(parse_json_or_string(text.trim())));
    }
    Ok(Some(parse_json_or_string(raw)))
}

fn parse_json_or_string(text: &str) -> serde_json::Value {
    if text.is_empty() {
        return serde_json::Value::Null;
    }
    serde_json::from_str::<serde_json::Value>(text).unwrap_or_else(|_| {
        if (text.starts_with('{') && text.ends_with('}'))
            || (text.starts_with('[') && text.ends_with(']'))
        {
            serde_json::json!({"raw": text})
        } else {
            serde_json::Value::String(text.to_owned())
        }
    })
}

/// Build the [`RequestSpec`] for a parsed command (pure: no I/O, no network).
/// Returns `Err` for flag combinations that need no server round-trip
/// (`topic refresh`, missing install source, unreadable files).
pub fn build_request(command: &Command) -> Result<RequestSpec, CliError> {
    match command {
        Command::Plugin(args) => match &args.command {
            PluginCommand::List => Ok(RequestSpec {
                method: "GET".into(),
                path: "/api/plugins".into(),
                body: None,
            }),
            PluginCommand::Status(id) => Ok(RequestSpec {
                method: "GET".into(),
                path: format!("/api/plugins/{}", id.id),
                body: None,
            }),
            PluginCommand::Enable(id) => Ok(RequestSpec {
                method: "POST".into(),
                path: format!("/api/plugins/{}/enable", id.id),
                body: None,
            }),
            PluginCommand::Disable(args) => disable_spec(args),
            PluginCommand::Reload(args) => reload_spec(args),
            PluginCommand::Install(args) => install_spec(args),
            PluginCommand::Uninstall(args) => uninstall_spec(args),
        },
        Command::Graph(args) => match &args.command {
            GraphCommand::Query(args) => graph_query_spec(args),
        },
        Command::Context(args) => match &args.command {
            ContextCommand::Assemble(args) => assemble_spec(args),
        },
        Command::Topic(args) => match &args.command {
            TopicCommand::Show => Ok(RequestSpec {
                method: "GET".into(),
                path: "/api/topic".into(),
                body: None,
            }),
            TopicCommand::Refresh => Err(CliError::Usage(
                "topic refresh has no HTTP endpoint in v1: the topic is derived inside the loop by the topic.refresh tool (GET /api/topic shows the current label)"
                    .into(),
            )),
        },
        Command::System(args) => match &args.command {
            SystemCommand::Status => Ok(RequestSpec {
                method: "GET".into(),
                path: "/api/system/status".into(),
                body: None,
            }),
            SystemCommand::Capabilities => Ok(RequestSpec {
                method: "GET".into(),
                path: "/api/system/capabilities".into(),
                body: None,
            }),
        },
        Command::Server(args) => match &args.command {
            ServerCommand::Health => Ok(RequestSpec {
                method: "GET".into(),
                path: "/api/health".into(),
                body: None,
            }),
            ServerCommand::Sessions => Ok(RequestSpec {
                method: "GET".into(),
                path: "/api/sessions".into(),
                body: None,
            }),
        },
        Command::Shell => Err(CliError::Usage("shell runs interactively".into())),
    }
}

fn disable_spec(args: &DisableArgs) -> Result<RequestSpec, CliError> {
    Ok(RequestSpec {
        method: "POST".into(),
        path: format!("/api/plugins/{}/disable", args.id),
        body: Some(serde_json::json!({"confirm": args.confirm})),
    })
}

fn reload_spec(args: &ReloadArgs) -> Result<RequestSpec, CliError> {
    Ok(RequestSpec {
        method: "POST".into(),
        path: format!("/api/plugins/{}/reload", args.id),
        body: Some(serde_json::json!({"rebuild": args.rebuild})),
    })
}

fn uninstall_spec(args: &UninstallArgs) -> Result<RequestSpec, CliError> {
    Ok(RequestSpec {
        method: "DELETE".into(),
        path: format!("/api/plugins/{}", args.id),
        body: Some(serde_json::json!({"confirm": args.confirm})),
    })
}

fn install_spec(args: &InstallArgs) -> Result<RequestSpec, CliError> {
    let manifest = match (&args.manifest, &args.manifest_file) {
        (Some(raw), None) => Some(parse_json_or_string(raw)),
        (None, Some(path)) => {
            let text = std::fs::read_to_string(path).map_err(|error| {
                CliError::Usage(format!("cannot read {}: {error}", path.display()))
            })?;
            Some(parse_json_or_string(text.trim()))
        }
        (Some(_), Some(_)) => {
            return Err(CliError::Usage(
                "use only one of --manifest or --manifest-file".into(),
            ));
        }
        (None, None) => None,
    };
    match (&args.path, &args.url) {
        (Some(path), None) => Ok(RequestSpec {
            method: "POST".into(),
            path: "/api/plugins/install".into(),
            body: Some(serde_json::json!({
                "path": path.display().to_string(),
                "manifest": manifest,
                "enable": args.enable,
            })),
        }),
        (None, Some(url)) => Ok(RequestSpec {
            method: "POST".into(),
            path: "/api/plugins/install".into(),
            body: Some(serde_json::json!({
                "url": url,
                "manifest": manifest,
                "enable": args.enable,
            })),
        }),
        (Some(_), Some(_)) => Err(CliError::Usage("use only one of --path or --url".into())),
        (None, None) => Err(CliError::Usage("install needs --path P or --url U".into())),
    }
}

/// `--url` installs download client-side into a temp dir, then install from
/// the local path (the server rejects raw URLs in v1). The temp dir is kept
/// for the operator to inspect; the server stages its own copy. Runs at
/// dispatch time (not while building the dry-run spec, which stays offline).
pub fn download_package(url: &str) -> Result<PathBuf, CliError> {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(CliError::Usage(format!("bad url `{url}`: use http(s)://…")));
    }
    let dir = std::env::temp_dir().join(format!(
        "mm-plugin-{}",
        url.bytes().fold(0u64, |acc, byte| acc
            .wrapping_mul(31)
            .wrapping_add(u64::from(byte)))
    ));
    std::fs::create_dir_all(&dir)
        .map_err(|error| CliError::Usage(format!("cannot stage download: {error}")))?;
    let bytes = reqwest::blocking::Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .build()
        .map_err(|error| CliError::Transport(error.to_string()))?
        .get(url)
        .send()
        .and_then(|response| response.error_for_status())
        .and_then(|response| response.bytes())
        .map_err(|error| CliError::Transport(format!("download {url}: {error}")))?;
    let looks_like_manifest = bytes.starts_with(b"{");
    if looks_like_manifest || url.ends_with(".json") {
        std::fs::write(dir.join("manifest.json"), &bytes)
            .map_err(|error| CliError::Usage(format!("cannot stage manifest: {error}")))?;
        return Ok(dir);
    }
    std::fs::write(dir.join("package.bin"), &bytes)
        .map_err(|error| CliError::Usage(format!("cannot stage package: {error}")))?;
    Ok(dir)
}

fn graph_query_spec(args: &GraphQueryArgs) -> Result<RequestSpec, CliError> {
    if args.graph.trim().is_empty() {
        return Err(CliError::Usage(
            "graph query needs --graph <urn:mm:graph:…>".into(),
        ));
    }
    Ok(RequestSpec {
        method: "POST".into(),
        path: "/api/graph/query".into(),
        body: Some(serde_json::json!({"graph": args.graph, "limit": args.limit})),
    })
}

fn assemble_spec(args: &AssembleArgs) -> Result<RequestSpec, CliError> {
    if args.area.trim().is_empty() || args.operation.trim().is_empty() {
        return Err(CliError::Usage(
            "context assemble needs --area and --operation".into(),
        ));
    }
    let input = read_json_arg(args.input.as_deref())?.unwrap_or(serde_json::Value::Null);
    Ok(RequestSpec {
        method: "POST".into(),
        path: "/api/context/assemble".into(),
        body: Some(serde_json::json!({
            "area": args.area,
            "operation": args.operation,
            "input": input,
            "memory_type": args.memory_type,
            "related": args.related,
            "goal": args.goal,
        })),
    })
}

/// True when a plugin command needs a destructive confirm before sending.
#[must_use]
pub fn needs_confirm(command: &Command, assume_yes: bool) -> Option<String> {
    if assume_yes {
        return None;
    }
    match command {
        Command::Plugin(args) => match &args.command {
            PluginCommand::Uninstall(args) if !args.confirm => {
                Some(format!("uninstall module `{}`?", args.id))
            }
            PluginCommand::Disable(args)
                if !args.confirm && CORE_MODULES.contains(&args.id.as_str()) =>
            {
                Some(format!("disable core module `{}`?", args.id))
            }
            _ => None,
        },
        _ => None,
    }
}

/// Load a manifest/config JSON file for `--manifest-file`-style flags.
pub fn load_json_file(path: &Path) -> Result<serde_json::Value, CliError> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| CliError::Usage(format!("cannot read {}: {error}", path.display())))?;
    serde_json::from_str::<serde_json::Value>(text.trim())
        .map_err(|error| CliError::Usage(format!("{} is not JSON: {error}", path.display())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_normalizes_trailing_slashes() {
        assert_eq!(normalize_server("http://x:1///"), "http://x:1");
        assert_eq!(normalize_server(""), DEFAULT_SERVER);
    }

    #[test]
    fn disable_core_needs_confirm_unless_yes() {
        let command = Command::Plugin(crate::cli::PluginArgs {
            command: PluginCommand::Disable(DisableArgs {
                id: "capabilities".into(),
                confirm: false,
            }),
        });
        assert!(needs_confirm(&command, false).is_some());
        assert!(needs_confirm(&command, true).is_none());
    }
}
