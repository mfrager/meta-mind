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
}
