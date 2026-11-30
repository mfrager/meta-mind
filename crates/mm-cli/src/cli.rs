//! Clap tree for `mm` (Phase 7), mirroring `onto`.
//!
//! Global flags: `--server` (`MM_SERVER`), `--api-key` (`MM_API_KEY`),
//! `--profile` (`MM_PROFILE`), `--output`, `--dry-run`, `--yes`.
//! Every subcommand maps to one Phase 6 route; see
//! `crates/mm-serve/src/routes/plugins_openapi.json`.

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};

use crate::client::OutputFormat;

/// Remote administration for the live Being substrate.
#[derive(Debug, Parser)]
#[command(
    name = "mm",
    version,
    about = "Operate a live mm-serve (plugins, graph, context)"
)]
pub struct Cli {
    /// Server base URL (profile or MM_SERVER or default).
    #[arg(long, global = true, env = "MM_SERVER")]
    pub server: Option<String>,
    /// Bearer token (profile or MM_API_KEY; unset means open server).
    #[arg(long, global = true, env = "MM_API_KEY")]
    pub api_key: Option<String>,
    /// Named profile from ~/.config/mm/cli.toml (or MM_PROFILE / MM_CLI_CONFIG).
    #[arg(long, global = true, env = "MM_PROFILE")]
    pub profile: Option<String>,
    /// Output rendering.
    #[arg(long, global = true, value_enum)]
    pub output: Option<OutputFormat>,
    /// Print the HTTP request without sending it.
    #[arg(long, global = true, default_value_t = false)]
    pub dry_run: bool,
    /// Assume yes for destructive confirms (uninstall, core disable).
    #[arg(long, global = true, default_value_t = false)]
    pub yes: bool,
    /// Subcommand to run.
    #[command(subcommand)]
    pub command: Command,
}

/// Top-level verbs.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Live plugin lifecycle (enable/disable/reload/install/uninstall).
    Plugin(PluginArgs),
    /// Scoped operator graph reads (v1: query only).
    Graph(GraphArgs),
    /// Operator context preview (what the model would see).
    Context(ContextArgs),
    /// Current conversation topic (read-only in v1).
    Topic(TopicArgs),
    /// Server reflections (status, capabilities).
    System(SystemArgs),
    /// Pass-through server reads (health, sessions).
    Server(ServerArgs),
    /// Interactive REPL (same commands, one per line).
    Shell,
}

/// `mm plugin …`.
#[derive(Debug, Args)]
pub struct PluginArgs {
    /// Plugin subcommand.
    #[command(subcommand)]
    pub command: PluginCommand,
}

/// Plugin lifecycle verbs.
#[derive(Debug, Subcommand)]
pub enum PluginCommand {
    /// List every known module.
    List,
    /// Full status for one module.
    Status(PluginId),
    /// Load one module live.
    Enable(PluginId),
    /// Quiesce and unload one module (core modules need confirm).
    Disable(DisableArgs),
    /// Unload + load, optionally rebuilding first.
    Reload(ReloadArgs),
    /// Stage an install, validate it, optionally enable.
    Install(InstallArgs),
    /// Unload and remove staged files (destructive).
    Uninstall(UninstallArgs),
}

/// A single module id.
#[derive(Debug, Args)]
pub struct PluginId {
    /// Module id (`^[a-z0-9_]+$`).
    pub id: String,
}

/// `mm plugin disable <id> [--confirm]`.
#[derive(Debug, Args)]
pub struct DisableArgs {
    /// Module id.
    pub id: String,
    /// Explicit operator confirmation (required for core modules).
    #[arg(long, default_value_t = false)]
    pub confirm: bool,
}

/// `mm plugin reload <id> [--rebuild]`.
#[derive(Debug, Args)]
pub struct ReloadArgs {
    /// Module id.
    pub id: String,
    /// Rebuild via scripts/mm-plugin.sh first (needs server opt-in).
    #[arg(long, default_value_t = false)]
    pub rebuild: bool,
}

/// `mm plugin install --path P | --url U [--manifest JSON] [--enable]`.
#[derive(Debug, Args)]
pub struct InstallArgs {
    /// Local install source (directory or lone .so file).
    #[arg(long)]
    pub path: Option<PathBuf>,
    /// Remote package URL (server rejects in v1; client downloads first).
    #[arg(long)]
    pub url: Option<String>,
    /// Manifest JSON for lone-file installs.
    #[arg(long)]
    pub manifest: Option<String>,
    /// Manifest JSON file for lone-file installs.
    #[arg(long)]
    pub manifest_file: Option<PathBuf>,
    /// Load live after staging (default true; --enable false stages only).
    #[arg(long, default_value_t = true, action = clap::ArgAction::Set)]
    pub enable: bool,
}

/// `mm plugin uninstall <id> [--confirm]`.
#[derive(Debug, Args)]
pub struct UninstallArgs {
    /// Module id.
    pub id: String,
    /// Explicit operator confirmation (required).
    #[arg(long, default_value_t = false)]
    pub confirm: bool,
}

/// `mm graph …`.
#[derive(Debug, Args)]
pub struct GraphArgs {
    /// Graph subcommand.
    #[command(subcommand)]
    pub command: GraphCommand,
}

/// Graph verbs (v1: scoped query only; the server exposes no SPARQL,
/// update, import, or export surface).
#[derive(Debug, Subcommand)]
pub enum GraphCommand {
    /// Scoped read of one known graph (`urn:mm:graph:*`).
    Query(GraphQueryArgs),
}

/// `mm graph query --graph G [--limit N]`.
#[derive(Debug, Args)]
pub struct GraphQueryArgs {
    /// Graph IRI (e.g. `urn:mm:graph:identity`).
    #[arg(long)]
    pub graph: String,
    /// Maximum triples returned (default 50, max 1000).
    #[arg(long)]
    pub limit: Option<usize>,
}

/// `mm context …`.
#[derive(Debug, Args)]
pub struct ContextArgs {
    /// Context subcommand.
    #[command(subcommand)]
    pub command: ContextCommand,
}

/// Context verbs.
#[derive(Debug, Subcommand)]
pub enum ContextCommand {
    /// Run the assembler over the live graph.
    Assemble(AssembleArgs),
}

/// `mm context assemble --area A --operation O [--input I] …`.
#[derive(Debug, Args)]
pub struct AssembleArgs {
    /// Subsystem area (`memory`, `goals`, `cognition`, `agent`, …).
    #[arg(long)]
    pub area: String,
    /// Operation within the area (`store`, `recall`, `create`, …).
    #[arg(long)]
    pub operation: String,
    /// Caller-supplied fields (raw string or JSON; also reads @file).
    #[arg(long)]
    pub input: Option<String>,
    /// Memory type label for memory operations.
    #[arg(long)]
    pub memory_type: Option<String>,
    /// Related-memory hints for `memory.store` (repeatable).
    #[arg(long)]
    pub related: Vec<String>,
    /// Goal label for `goals.complete`.
    #[arg(long)]
    pub goal: Option<String>,
}

/// `mm topic …`.
#[derive(Debug, Args)]
pub struct TopicArgs {
    /// Topic subcommand.
    #[command(subcommand)]
    pub command: TopicCommand,
}

/// Topic verbs.
#[derive(Debug, Subcommand)]
pub enum TopicCommand {
    /// Show the current topic label (read-only, null when unset).
    Show,
    /// Refresh the topic (no HTTP endpoint in v1: runs inside the loop).
    Refresh,
}

/// `mm system …`.
#[derive(Debug, Args)]
pub struct SystemArgs {
    /// System subcommand.
    #[command(subcommand)]
    pub command: SystemCommand,
}

/// System verbs.
#[derive(Debug, Subcommand)]
pub enum SystemCommand {
    /// Graph path, plugin counts, ABI, counters.
    Status,
    /// Every registered (capability, owner) pair.
    Capabilities,
}

/// `mm server …` (pass-through convenience reads).
#[derive(Debug, Args)]
pub struct ServerArgs {
    /// Server subcommand.
    #[command(subcommand)]
    pub command: ServerCommand,
}

/// Server verbs.
#[derive(Debug, Subcommand)]
pub enum ServerCommand {
    /// `GET /api/health` (open even when the management API needs a key).
    Health,
    /// `GET /api/sessions` (turn-route posture, no management gate).
    Sessions,
}

/// Shell completion values for output rendering.
#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum CliOutput {
    /// Pretty JSON (default).
    Json,
    /// YAML.
    Yaml,
    /// Human-readable table (arrays) or pretty JSON fallback.
    Table,
}
