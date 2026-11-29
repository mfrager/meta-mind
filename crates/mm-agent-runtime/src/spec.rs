//! The run specification: everything a run needs, chosen explicitly.
//!
//! [`RunSpec`] is the coordinator's input. It names the loop and environment
//! by id (resolved independently — the loop never picks the environment and
//! vice versa), carries the task, budgets, and policies. The coordinator
//! turns it into an [`AgentRunRequest`][mm_agent::AgentRunRequest] by
//! building the tool registry and assembling the system prompt.

use mm_agent::{ContextRefreshPolicy, EnvRetention, ModelHandle, RequiredCapabilities, RunLimits};
use mm_core::{SessionId, TurnId};
use mm_runtime_environment::{FilesystemPolicy, NetworkPolicy, ResourceLimits};

use crate::resolve::RetentionPair;

/// Which loop runs, and what it must support.
#[derive(Debug, Clone)]
pub struct LoopSelection {
    /// Loop id as registered (e.g. `"yoagent"`, `"mock"`).
    pub loop_id: String,
    /// Capabilities the run requires. `parallel_tools` stays false in v1:
    /// the loop's default must never set Meta-Mind concurrency policy.
    pub required: RequiredCapabilities,
}

impl LoopSelection {
    /// Select `loop_id` with sequential execution (the v1 default).
    pub fn sequential(loop_id: impl Into<String>) -> Self {
        Self {
            loop_id: loop_id.into(),
            required: RequiredCapabilities {
                parallel_tools: false,
                ..Default::default()
            },
        }
    }
}

/// Which environment the run uses. Explicit per run; never inferred from
/// the loop implementation.
#[derive(Debug, Clone)]
pub struct EnvSelection {
    /// Backend id (e.g. `"bashkit"`, `"mock"`).
    pub backend: String,
    /// Lifetime policy for the environment.
    pub retention: EnvRetention,
}

impl EnvSelection {
    /// Convert to the contract pair (request attachment + manager policy).
    pub fn retention_pair(&self) -> RetentionPair {
        RetentionPair::from_env_retention(&self.retention)
    }
}

/// One complete, bounded agent run as requested by the caller.
#[derive(Debug, Clone)]
pub struct RunSpec {
    /// This run (fresh per run).
    pub run_id: mm_agent::RunId,
    /// Owning session.
    pub session_id: SessionId,
    /// The turn that started this run, if any.
    pub turn_id: Option<TurnId>,
    /// Owning tenant (must match the environment manager's scope).
    pub tenant: String,
    /// Owning project (must match the environment manager's scope).
    pub project: String,
    /// The operator's task, as the closing user message.
    pub task: String,
    /// Prior turns as a normal conversation, oldest first (`user` for each
    /// earlier task, `assistant` for each earlier reply). The coordinator
    /// prepends these before the current task so every turn builds on the
    /// last; empty for the first turn of a session.
    pub history: Vec<mm_agent::AgentMessage>,
    /// Agent profile name (recorded in the run record; the preamble below
    /// carries its rendered text).
    pub agent_profile: String,
    /// Rendered profile preamble the system prompt starts from.
    pub system_prompt_base: String,
    /// How to reach the model (profile or Agentstream handle — never
    /// credentials; see [`ModelHandle`]).
    pub model: ModelHandle,
    /// Loop selection.
    pub loop_sel: LoopSelection,
    /// Environment selection.
    pub env_sel: EnvSelection,
    /// Run budgets (loop layer).
    pub limits: RunLimits,
    /// Environment resource budgets.
    pub env_limits: ResourceLimits,
    /// Environment network policy (manager-owned; the model cannot change it).
    pub network: NetworkPolicy,
    /// Environment filesystem policy.
    pub filesystem: FilesystemPolicy,
    /// Working directory inside the environment.
    pub working_dir: String,
    /// Extra model-visible tools beyond the environment-provided set.
    pub extra_tools: Vec<mm_agent::ResolvedTool>,
    /// When dynamic context refreshes.
    pub context_refresh: ContextRefreshPolicy,
    /// Free-form run metadata (never credentials).
    pub metadata: serde_json::Value,
}

impl RunSpec {
    /// A minimal spec: sequential loop, session environment, hardened
    /// defaults, deny-by-default network.
    pub fn new(
        run_id: mm_agent::RunId,
        session_id: SessionId,
        tenant: impl Into<String>,
        project: impl Into<String>,
        task: impl Into<String>,
        loop_id: impl Into<String>,
        backend: impl Into<String>,
    ) -> Self {
        let task = task.into();
        let tenant = tenant.into();
        let project = project.into();
        let backend = backend.into();
        Self {
            run_id,
            session_id,
            turn_id: None,
            tenant,
            project,
            task,
            history: Vec::new(),
            agent_profile: "default".into(),
            system_prompt_base: "You are a careful agent operating a virtual shell.".into(),
            model: ModelHandle::Profile("default".into()),
            loop_sel: LoopSelection::sequential(loop_id),
            env_sel: EnvSelection {
                backend,
                retention: EnvRetention::Ephemeral,
            },
            limits: RunLimits::default(),
            env_limits: ResourceLimits::default(),
            network: NetworkPolicy::deny(),
            filesystem: FilesystemPolicy::default(),
            working_dir: "/workspace".into(),
            extra_tools: Vec::new(),
            context_refresh: ContextRefreshPolicy::BeforeEachModelRequest,
            metadata: serde_json::Value::Null,
        }
    }
}
