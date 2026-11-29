//! Meta-Mind services for coordinated runs.
//!
//! The coordinator receives capabilities, never globals. This module builds
//! the serve-side ones:
//!
//! - [`ServePolicy`]: permissive inside the sandbox. The Phase 5 boundary is
//!   the environment (deny-by-default network, virtual FS), not per-call
//!   approvals — there is no out-of-band approver, so `RequireApproval`
//!   would only deadlock. Denials stay structured and model-visible.
//! - [`ServeContext`]: per-request `[STATE]` facts (session, run, time).
//!   Rendered per model request, never once per turn.
//! - [`InMemoryArtifacts`]: run-scoped artifact bytes.
//! - [`UnsupportedModel`]: explicit stub for `services.model`. The yoagent
//!   loop owns its gateway-backed provider; no loop in the new path
//!   consumes this capability, and a silent fake would be worse than a loud
//!   error.

use std::collections::HashMap;
use std::sync::Mutex;

use mm_agent::{
    AgentLoopError, AgentModelRequest, AgentModelResponse, AgentModelStream, ArtifactRef,
    ArtifactStore, ContextService, ContextUpdate, PolicyDecision, PolicyGate, RunId,
};
use tokio_util::sync::CancellationToken;

/// Policy for served runs: allow inside the sandbox, deny nothing.
///
/// Every decision is traced so the run log shows what the model was allowed
/// to do. Approval flows arrive with the approvals UI (Phase 6+).
#[derive(Debug, Default)]
pub struct ServePolicy;

#[async_trait::async_trait]
impl PolicyGate for ServePolicy {
    async fn decide(
        &self,
        tool: &str,
        _args: &serde_json::Value,
    ) -> Result<PolicyDecision, AgentLoopError> {
        tracing::debug!(tool, "policy: allow (sandbox boundary)");
        Ok(PolicyDecision::Allow)
    }
}

/// Per-request context: session/run/time facts for `[STATE]` refresh.
#[derive(Debug, Default)]
pub struct ServeContext;

#[async_trait::async_trait]
impl ContextService for ServeContext {
    async fn refresh_before_request(
        &self,
        run_id: &RunId,
    ) -> Result<ContextUpdate, AgentLoopError> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0);
        Ok(ContextUpdate {
            messages: vec![mm_agent::AgentMessage::system(format!(
                "[STATE] run={} epoch_s={now}",
                run_id.as_str()
            ))],
        })
    }
}

/// Run-scoped in-memory artifact bytes.
#[derive(Debug, Default)]
pub struct InMemoryArtifacts {
    stored: Mutex<HashMap<String, (Vec<u8>, String)>>,
    next: Mutex<u64>,
}

#[async_trait::async_trait]
impl ArtifactStore for InMemoryArtifacts {
    async fn put(&self, bytes: Vec<u8>, media_type: &str) -> Result<ArtifactRef, AgentLoopError> {
        let mut next = self.next.lock().unwrap_or_else(|error| error.into_inner());
        *next += 1;
        let id = format!("artifact-{next}");
        let reference = ArtifactRef {
            id: id.clone(),
            media_type: media_type.to_owned(),
            size_bytes: bytes.len() as u64,
        };
        self.stored
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(id, (bytes, media_type.to_owned()));
        Ok(reference)
    }

    async fn get(&self, id: &str) -> Result<Option<Vec<u8>>, AgentLoopError> {
        Ok(self
            .stored
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(id)
            .map(|(bytes, _)| bytes.clone()))
    }
}

/// Explicit dead end for `services.model`.
///
/// No loop in the new path consumes this capability — the yoagent loop owns
/// its gateway-backed provider. Returning `Unsupported` keeps a future
/// consumer from silently running without Agentstream journaling.
#[derive(Debug, Default)]
pub struct UnsupportedModel;

#[async_trait::async_trait]
impl AgentModelStream for UnsupportedModel {
    async fn complete(
        &self,
        _request: AgentModelRequest,
        _cancel: CancellationToken,
    ) -> Result<AgentModelResponse, AgentLoopError> {
        Err(AgentLoopError::Unsupported(
            "no direct model path: loops use the gateway-owned provider".into(),
        ))
    }
}
