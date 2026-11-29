//! Meta-Mind services for coordinated runs.
//!
//! The coordinator receives capabilities, never globals. This module builds
//! the serve-side ones:
//!
//! - [`ServePolicy`]: permissive inside the sandbox. The Phase 5 boundary is
//!   the environment (deny-by-default network, virtual FS), not per-call
//!   approvals — there is no out-of-band approver, so `RequireApproval`
//!   would only deadlock. Denials stay structured and model-visible.
//! - [`ServeContext`]: per-request context hook (currently emits nothing —
//!   `[STATE]` facts are kept out of user turns by policy).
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

/// Per-request context for coordinated runs.
///
/// Currently empty: the hook renders every message here as a note appended
/// to the latest user turn, so anything emitted lands in the user prompt.
/// `[STATE]` facts stay out of user turns by policy; the capability remains
/// so a future system-prompt channel can carry them without a contract break.
#[derive(Debug, Default)]
pub struct ServeContext;

#[async_trait::async_trait]
impl ContextService for ServeContext {
    async fn refresh_before_request(
        &self,
        _run_id: &RunId,
    ) -> Result<ContextUpdate, AgentLoopError> {
        Ok(ContextUpdate { messages: vec![] })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn context_refresh_emits_no_user_turn_notes() {
        // The hook renders every message here into the latest user turn, so
        // any content would land in the user prompt. It must stay empty.
        let update = ServeContext
            .refresh_before_request(&RunId::new("r1"))
            .await
            .unwrap();
        assert!(update.messages.is_empty());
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
