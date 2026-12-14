//! Invocation envelope: localized NL request in, typed result out.

use crate::graph::NodeId;
use crate::ids::{PrimitiveId, TaskId};
use crate::{Evidence, EvidenceId, PrimitiveMessage};

/// One localized request handed to a single primitive.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PrimitiveRequest {
    /// Task id.
    pub task_id: TaskId,
    /// Graph node, when invoked from a graph.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    /// Localized natural-language request.
    pub objective: String,
    /// Typed inputs.
    pub inputs: serde_json::Value,
}

/// Normalized outcome. Every variant carries messages, artifacts, evidence,
/// and usage so revision and accounting never depend on the happy path.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResultEnvelope {
    /// Completed.
    Success,
    /// Partially completed.
    Partial,
    /// Needs a clarification answer (resumable session).
    Clarification,
    /// Caller is not authorized.
    Unauthorized,
    /// Step failed with evidence.
    Failed,
    /// Required evidence missing; never counts as pass.
    Inconclusive,
}

impl PrimitiveOutput {
    /// Phase 1 (HEELO output-visibility, findings 1-2): the single judged
    /// work product. The judged artifact is `summary` plus every directed
    /// `messages[].payload` in order — never the summary alone. Downstream
    /// readers (VERIFY, revisers, next turns, viewers) must judge this text.
    #[must_use]
    pub fn judged_text(&self) -> String {
        judged_work_product(self.summary.as_deref(), &self.messages)
    }

    /// Content anchor for [`Self::judged_text`]: `(sha256 hex, byte len,
    /// excerpt)`. Used by host evidence so the judged bytes are auditable
    /// without persisting full payloads in every record (finding 7).
    #[must_use]
    pub fn content_anchor(&self) -> (String, u64, String) {
        content_anchor_for(&self.judged_text())
    }
}

/// Render one message payload as plain text for judged/evidence/viewer use.
/// Structured payloads render as JSON; artifact/evidence refs render as a
/// placeholder naming the ref kind (never file bytes).
#[must_use]
pub fn message_payload_text(message: &PrimitiveMessage) -> String {
    match &message.payload {
        crate::messaging::MessagePayload::Text(text) => text.clone(),
        crate::messaging::MessagePayload::Structured(value) => value.to_string(),
        crate::messaging::MessagePayload::Artifact(_) => "(artifact ref)".into(),
        crate::messaging::MessagePayload::Evidence(_) => "(evidence ref)".into(),
    }
}

/// The single judged work product: `summary` plus every `messages[].payload`
/// in output order, each on its own attributed line. Empty summaries and
/// empty payloads are skipped; when both are empty the result names the gap
/// instead of returning an empty string.
#[must_use]
pub fn judged_work_product(summary: Option<&str>, messages: &[PrimitiveMessage]) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(summary) = summary.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(summary.to_owned());
    }
    for message in messages {
        let payload = message_payload_text(message);
        let payload = payload.trim();
        if payload.is_empty() {
            continue;
        }
        parts.push(format!(
            "[{:?} -> {}]: {payload}",
            message.kind,
            message.to.as_string(),
        ));
    }
    if parts.is_empty() {
        return "(no judged content)".into();
    }
    parts.join("\n")
}

/// `(sha256 hex, byte len, excerpt)` for judged text. Excerpt is the first
/// 280 chars (matching rationale bounds elsewhere in the primitive path).
#[must_use]
pub fn content_anchor_for(judged: &str) -> (String, u64, String) {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(judged.as_bytes());
    let hash = format!("{:x}", hasher.finalize());
    let len = judged.as_bytes().len() as u64;
    let excerpt: String = judged.chars().take(280).collect();
    (hash, len, excerpt)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MessageId, NodeId, PrimitiveId, TaskId};

    #[test]
    fn judged_text_joins_summary_and_payloads_in_order() {
        let producer = PrimitiveId::new();
        let output = PrimitiveOutput {
            result: ResultEnvelope::Success,
            summary: Some("paragraph".into()),
            messages: vec![PrimitiveMessage {
                id: MessageId::new(),
                task_id: TaskId::new(),
                round: 0,
                from: producer,
                to: PrimitiveId::new(),
                kind: crate::MessageKind::Result,
                payload: crate::MessagePayload::Text("- a\n- b".into()),
                correlation: Some(NodeId::new()),
            }],
            artifacts: vec![],
            evidence: vec![],
            usage: crate::UsageRecord::default(),
            session: None,
            producer,
            evidence_records: vec![],
            requested_timeout_ms: None,
        };
        let judged = output.judged_text();
        assert!(judged.contains("paragraph"));
        assert!(judged.contains("- a"));
        let (hash, len, excerpt) = output.content_anchor();
        assert_eq!(hash.len(), 64);
        assert!(len > 0);
        assert!(!excerpt.is_empty());
    }
}

/// The typed result of one invocation.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PrimitiveOutput {
    /// Normalized outcome.
    pub result: ResultEnvelope,
    /// Short human summary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// Directed messages to other primitives.
    #[serde(default)]
    pub messages: Vec<PrimitiveMessage>,
    /// Artifact refs produced (`ArtifactRef{id,version,hash,...}`).
    #[serde(default)]
    pub artifacts: Vec<crate::descriptor::ResourceRef>,
    /// Evidence ids backing this output.
    #[serde(default)]
    pub evidence: Vec<EvidenceId>,
    /// Cost of this invocation.
    pub usage: crate::budgets::UsageRecord,
    /// Resumable session (clarifications).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// Producing primitive (for attribution).
    pub producer: PrimitiveId,
    /// Echo of the evidence records (kept small; the store is authority).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence_records: Vec<Evidence>,
    /// Model-requested timeout (ms) for this node's re-execution. The
    /// host clamps it to the configured max; `None` means host default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_timeout_ms: Option<u64>,
}
