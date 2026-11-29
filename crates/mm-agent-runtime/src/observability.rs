//! The run record: everything needed to audit a run after the fact.
//!
//! [`RunRecord`] persists per run: loop and environment identity (ids plus
//! isolation and effective caps — versions are recorded where the contracts
//! carry them), agent/model profiles, prompt hash, tool-registry revision,
//! observed Agentstream request ids, termination, usage, tool summary,
//! artifacts, completion checks, and event counts. Secrets never reach it:
//! the record holds ids, hashes, and counts, never credentials or raw
//! prompt text.

use mm_agent::{AgentEvent, TerminationReason, ToolCallSummary};
use mm_core::SessionId;
use mm_llm::Usage;
use mm_runtime_environment::{EnvironmentHandle, IsolationDescriptor};
use serde::{Deserialize, Serialize};

use crate::completion::CheckOutcome;
use crate::events::{count_by_kind, model_request_ids};

/// The auditable record of one run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunRecord {
    /// This run.
    pub run_id: String,
    /// Owning session.
    pub session_id: String,
    /// Loop id as registered (e.g. `"yoagent"`, `"mock"`).
    pub loop_id: String,
    /// Backend id (e.g. `"bashkit"`, `"mock"`).
    pub env_backend: String,
    /// Environment instance id, once resolved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env_instance: Option<String>,
    /// The actual isolation boundary (never overclaimed).
    pub isolation: IsolationDescriptor,
    /// Agent profile name.
    pub agent_profile: String,
    /// Model handle (profile id or Agentstream handle — never credentials).
    pub model_profile: String,
    /// Prompt content hash (`mm-agent-runtime:v1:<sha256>`).
    pub prompt_ref: String,
    /// Tool-registry revision the model saw.
    pub tool_registry_revision: String,
    /// Agentstream request ids observed in the event stream.
    #[serde(default)]
    pub model_request_ids: Vec<String>,
    /// Exactly why the run ended.
    pub termination: TerminationReason,
    /// Aggregate model usage.
    pub usage: Usage,
    /// Aggregate tool activity.
    pub tool_summary: ToolCallSummary,
    /// Produced artifact references.
    #[serde(default)]
    pub artifacts: Vec<String>,
    /// Completion check outcomes.
    #[serde(default)]
    pub checks: Vec<CheckRecord>,
    /// Event counts per kind.
    #[serde(default)]
    pub event_counts: Vec<(String, u64)>,
    /// Total events drained.
    pub event_count: usize,
    /// Wall-clock duration of the coordinated run in milliseconds.
    pub duration_ms: u64,
    /// Setup/loop failure detail, when the run ended in error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_detail: Option<String>,
}

/// The recorded outcome of one completion check.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckRecord {
    /// Check name.
    pub name: String,
    /// Whether it passed.
    pub passed: bool,
}

impl CheckRecord {
    /// Record one check outcome (details stay in logs, not the record).
    pub fn from_outcome(outcome: &CheckOutcome) -> Self {
        Self {
            name: outcome.name.clone(),
            passed: outcome.passed,
        }
    }
}

/// Assemble the record from the run's parts.
#[allow(clippy::too_many_arguments)]
pub fn build_record(
    run_id: &str,
    session_id: &SessionId,
    loop_id: &str,
    handle: &EnvironmentHandle,
    isolation: IsolationDescriptor,
    agent_profile: &str,
    model_profile: &str,
    prompt_ref: &str,
    tool_registry_revision: &str,
    result: &mm_agent::AgentRunResult,
    checks: &[CheckOutcome],
    events: &[AgentEvent],
    duration_ms: u64,
    failure_detail: Option<String>,
) -> RunRecord {
    RunRecord {
        run_id: run_id.to_owned(),
        session_id: session_id.as_str().to_owned(),
        loop_id: loop_id.to_owned(),
        env_backend: handle.backend.clone(),
        env_instance: Some(handle.instance.as_str().to_owned()),
        isolation,
        agent_profile: agent_profile.to_owned(),
        model_profile: model_profile.to_owned(),
        prompt_ref: prompt_ref.to_owned(),
        tool_registry_revision: tool_registry_revision.to_owned(),
        model_request_ids: model_request_ids(events),
        termination: result.termination,
        usage: result.usage,
        tool_summary: result.tool_summary.clone(),
        artifacts: result.artifacts.clone(),
        checks: checks.iter().map(CheckRecord::from_outcome).collect(),
        event_counts: count_by_kind(events),
        event_count: events.len(),
        duration_ms,
        failure_detail,
    }
}
