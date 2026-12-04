//! Run-scoped service capabilities handed to loops.
//!
//! The loop receives explicit capabilities ([`AgentRunServices`]) instead of
//! reaching into global state. This keeps implementations testable and makes
//! it impossible for a loop to quietly construct its own provider, shell, or
//! persistence layer.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

use crate::errors::AgentLoopError;
use crate::ids::RunId;
use crate::model::AgentModelStream;
use crate::request::AgentMessage;

/// One tool invocation dispatched through Meta-Mind's registry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCall {
    /// Tool-call id, stable for this run.
    pub id: String,
    /// Tool name.
    pub name: String,
    /// Validated JSON arguments.
    pub arguments: serde_json::Value,
    /// Stable idempotency key: `{run_id}:{tool_call_id}`.
    pub idempotency_key: String,
}

impl ToolCall {
    /// Build a call, deriving the idempotency key from the run and call ids.
    pub fn new(
        run_id: &RunId,
        id: impl Into<String>,
        name: impl Into<String>,
        arguments: serde_json::Value,
    ) -> Self {
        let id = id.into();
        Self {
            idempotency_key: Self::idempotency_key(run_id, &id),
            id,
            name: name.into(),
            arguments,
        }
    }

    /// The derivation rule every executor must honor.
    pub fn idempotency_key(run_id: &RunId, tool_call_id: &str) -> String {
        format!("{run_id}:{tool_call_id}")
    }
}

/// The structured outcome of one tool invocation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolResult {
    /// The call this result answers.
    pub tool_call_id: String,
    /// Whether the tool reported success.
    pub ok: bool,
    /// Structured payload.
    pub payload: serde_json::Value,
    /// Error detail when `ok` is false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Internal tool log (observability only, never fed back as prompt content
    /// except as `detail.log` in the agentstream `run.tool_result` row).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log: Option<String>,
}

impl ToolResult {
    /// Success with no internal log.
    pub fn ok(tool_call_id: impl Into<String>, payload: serde_json::Value) -> Self {
        Self {
            tool_call_id: tool_call_id.into(),
            ok: true,
            payload,
            error: None,
            log: None,
        }
    }

    /// Failure with no internal log.
    pub fn err(
        tool_call_id: impl Into<String>,
        payload: serde_json::Value,
        error: impl Into<String>,
    ) -> Self {
        Self {
            tool_call_id: tool_call_id.into(),
            ok: false,
            payload,
            error: Some(error.into()),
            log: None,
        }
    }

    /// Attach an internal log (consumed by the yoagent bridge into
    /// `detail.log`).
    pub fn with_log(mut self, log: Option<String>) -> Self {
        self.log = log;
        self
    }
}

/// An authorization decision for one tool call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "decision")]
pub enum PolicyDecision {
    /// Proceed.
    Allow,
    /// Refuse with a structured reason delivered back to the loop.
    Deny {
        /// Why the call was refused.
        reason: String,
    },
    /// Pause for out-of-band approval; the loop must not busy-wait.
    RequireApproval {
        /// What the approver is being asked.
        reason: String,
    },
}

/// A transient context update applied before the next model request.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextUpdate {
    /// Messages appended or replaced for the next request.
    #[serde(default)]
    pub messages: Vec<AgentMessage>,
}

/// A reference to bytes owned by Meta-Mind (large tool outputs, files).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactRef {
    /// Artifact id.
    pub id: String,
    /// Media type.
    pub media_type: String,
    /// Size in bytes.
    pub size_bytes: u64,
}

/// Executes validated, authorized tool calls.
#[async_trait::async_trait]
pub trait ToolExecutor: Send + Sync + fmt::Debug {
    /// Execute one call. Denials arrive as [`ToolResult`] with `ok == false`,
    /// never as a dropped or ambiguous response.
    async fn execute(
        &self,
        call: ToolCall,
        cancel: CancellationToken,
    ) -> Result<ToolResult, AgentLoopError>;
}

/// Authorizes tool calls before execution.
#[async_trait::async_trait]
pub trait PolicyGate: Send + Sync + fmt::Debug {
    /// Decide whether `tool` may run with `args`.
    async fn decide(
        &self,
        tool: &str,
        args: &serde_json::Value,
    ) -> Result<PolicyDecision, AgentLoopError>;
}

/// Supplies transient per-request context (`[STATE]`-style refresh).
#[async_trait::async_trait]
pub trait ContextService: Send + Sync + fmt::Debug {
    /// Compute the update applied before the next model request.
    async fn refresh_before_request(&self, run_id: &RunId)
        -> Result<ContextUpdate, AgentLoopError>;
}

/// Stores artifacts produced during a run.
#[async_trait::async_trait]
pub trait ArtifactStore: Send + Sync + fmt::Debug {
    /// Store bytes; returns a reference the loop can cite.
    async fn put(&self, bytes: Vec<u8>, media_type: &str) -> Result<ArtifactRef, AgentLoopError>;

    /// Fetch bytes by id, if still retained.
    async fn get(&self, id: &str) -> Result<Option<Vec<u8>>, AgentLoopError>;
}

/// Everything a loop is allowed to touch, provided per run.
#[derive(Clone)]
pub struct AgentRunServices {
    /// The Agentstream-backed model. The only model path.
    pub model: Arc<dyn AgentModelStream>,
    /// Tool dispatch through Meta-Mind's registry.
    pub tools: Arc<dyn ToolExecutor>,
    /// Authorization for tool calls.
    pub policy: Arc<dyn PolicyGate>,
    /// Per-request context refresh.
    pub context: Arc<dyn ContextService>,
    /// Artifact storage.
    pub artifacts: Arc<dyn ArtifactStore>,
    /// Opaque environment handle id, once the coordinator resolves one.
    pub env_handle_id: Option<String>,
}

impl fmt::Debug for AgentRunServices {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AgentRunServices")
            .field("env_handle_id", &self.env_handle_id)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idempotency_keys_are_stable_and_scoped_to_the_run() {
        let run = RunId::new("run-1");
        let a = ToolCall::idempotency_key(&run, "c1");
        assert_eq!(
            a,
            ToolCall::new(&run, "c1", "bash", serde_json::json!({})).idempotency_key
        );
        assert_ne!(a, ToolCall::idempotency_key(&RunId::new("run-2"), "c1"));
        assert_ne!(a, ToolCall::idempotency_key(&run, "c2"));
    }
}
