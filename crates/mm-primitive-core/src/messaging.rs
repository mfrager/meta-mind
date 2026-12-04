//! Directed messages: a primitive emits requirements/context to named
//! recipients. The recipient owns its artifact and applies them; messages
//! are delivered verbatim, possibly within the same round (O5).

use crate::graph::NodeId;
use crate::ids::{MessageId, PrimitiveId, TaskId};

/// Message channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageKind {
    /// A produced result for a dependent.
    Result,
    /// A requirement the recipient must satisfy.
    Requirement,
    /// Ambient context (never blocks).
    Context,
    /// Something looks wrong upstream.
    Warning,
    /// Ask an implicated primitive to revise.
    RevisionRequest,
}

/// Message payload. Explicit text/structured/artifact/evidence only —
/// no latent transport (hard exclusion).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessagePayload {
    /// Natural-language text.
    Text(String),
    /// Structured JSON.
    Structured(serde_json::Value),
    /// Artifact reference.
    Artifact(crate::descriptor::ResourceRef),
    /// Evidence reference.
    Evidence(crate::EvidenceId),
}

/// One directed message.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PrimitiveMessage {
    /// Message id.
    pub id: MessageId,
    /// Task id.
    pub task_id: TaskId,
    /// Round number.
    pub round: u32,
    /// Sender.
    pub from: PrimitiveId,
    /// Named recipient.
    pub to: PrimitiveId,
    /// Channel.
    pub kind: MessageKind,
    /// Payload.
    pub payload: MessagePayload,
    /// Graph correlation, when sent from a graph node.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub correlation: Option<NodeId>,
}

/// Assessment is a proposal (O7): applicability judged by the primitive,
/// returned as data, never auto-activated.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RelevanceAssessment {
    /// Assessed primitive.
    pub primitive_id: PrimitiveId,
    /// Whether it applies.
    pub applicable: bool,
    /// Proposed use (one paragraph).
    pub proposed_use: String,
    /// Prerequisites.
    #[serde(default)]
    pub prerequisites: Vec<String>,
    /// Expected outputs.
    #[serde(default)]
    pub expected_outputs: Vec<String>,
    /// Uncertainty 0.0–1.0.
    pub uncertainty: f32,
    /// Supporting evidence.
    #[serde(default)]
    pub evidence: Vec<crate::EvidenceId>,
}
