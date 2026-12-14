//! `mm-substrate` — the Being substrate runtime (Phase 5).
//!
//! The LLM controls the Being through the substrate tools
//! (`context`/`invoke`/`graph`/`topic.refresh`/`agent`/`system`/`playbook`),
//! plus the sandbox `bash` tool. Every call
//! is permission-checked ([`policy`]), dispatched ([`router`]), and journaled
//! as `internal.action` through the [`EventStore`][mm_agentstream::EventStore]
//! path — no second log. Agent sessions live in [`sessions`]; the frozen
//! tool schemas live in [`tools`]; the loop prompt header lives in
//! [`prompt`].
#![forbid(unsafe_code)]

pub mod manager;
pub mod policy;
pub mod prompt;
pub mod router;
pub mod sessions;
pub mod shell_cli;
pub mod tools;

pub use manager::{
    resolve_module_files, valid_module_id, ManagerError, ModuleDetail, ModuleFiles, ModuleSummary,
    MutationOutcome, PluginManager, UninstallOutcome, CORE_MODULES, DEFAULT_PLUGIN_SCRIPT,
    DEFAULT_REBUILD_TIMEOUT, OPERATOR_COMPONENT, OPERATOR_SESSION,
};
pub use policy::SubstratePolicy;
pub use prompt::system_prompt_header;
pub use router::{
    load_all, load_all_dirs, CallCtx, MockBackend, ModuleBackend, PlaybookBackend, RegistryBackend,
    Role, ToolRouter,
};
pub use sessions::{AgentSession, SessionError, SessionState, SessionStore};
pub use tools::{is_substrate_tool, resolved_tools, tool_schemas, PLAYBOOK_TOOL, TOOL_NAMES};
