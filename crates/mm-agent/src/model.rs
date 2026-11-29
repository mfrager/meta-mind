//! The only model interface an agent loop may use.
//!
//! [`AgentModelStream`] is implemented by the Agentstream adapter (Phase 2).
//! Loops receive it via [`crate::services::AgentRunServices`] and must never
//! construct a provider client of their own. If Agentstream is unavailable the
//! adapter returns [`crate::errors::AgentLoopError::Provider`]: the system
//! fails closed instead of falling back to a direct provider.

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::errors::AgentLoopError;
use crate::request::{AgentMessage, ModelHandle, ResolvedTool};

/// One tool call proposed by the model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelToolCall {
    /// Call id, echoed on the tool result.
    pub id: String,
    /// Tool name.
    pub name: String,
    /// Raw JSON arguments.
    pub arguments: serde_json::Value,
}

/// One model request in the loop's vocabulary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentModelRequest {
    /// Conversation in Meta-Mind's vocabulary.
    pub messages: Vec<AgentMessage>,
    /// Tools visible for this request.
    pub tools: Vec<ResolvedTool>,
    /// How to reach the model. Always Agentstream-backed.
    pub model: ModelHandle,
    /// Monotonic model-request sequence within the run.
    pub seq: u64,
}

/// One complete model response.
///
/// Text, reasoning, tool calls, usage, and finish reason travel together so
/// adapters cannot flatten a mixed response into bare text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentModelResponse {
    /// User-visible text.
    pub text: String,
    /// Reasoning / thinking content, where supported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<String>,
    /// Tool calls proposed by the model, in order.
    #[serde(default)]
    pub tool_calls: Vec<ModelToolCall>,
    /// Provider finish reason (`"stop"`, `"tool_calls"`, ...).
    pub finish_reason: String,
    /// Input tokens billed.
    pub tokens_in: u32,
    /// Output tokens billed.
    pub tokens_out: u32,
}

impl AgentModelResponse {
    /// A text-only stop response.
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            reasoning: None,
            tool_calls: Vec::new(),
            finish_reason: "stop".into(),
            tokens_in: 0,
            tokens_out: 0,
        }
    }

    /// Whether the model proposed at least one tool call.
    pub fn has_tool_calls(&self) -> bool {
        !self.tool_calls.is_empty()
    }
}

/// The Agentstream-backed model capability handed to loops.
#[async_trait::async_trait]
pub trait AgentModelStream: Send + Sync + std::fmt::Debug {
    /// Complete one model request. Every call is journaled by Agentstream.
    async fn complete(
        &self,
        request: AgentModelRequest,
        cancel: CancellationToken,
    ) -> Result<AgentModelResponse, AgentLoopError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_response_preserves_text_and_tool_calls() {
        let response = AgentModelResponse {
            text: "running that now".into(),
            reasoning: Some("list files first".into()),
            tool_calls: vec![ModelToolCall {
                id: "c1".into(),
                name: "bash".into(),
                arguments: serde_json::json!({"command": "ls"}),
            }],
            finish_reason: "tool_calls".into(),
            tokens_in: 10,
            tokens_out: 20,
        };
        assert!(response.has_tool_calls());
        let back: AgentModelResponse =
            serde_json::from_value(serde_json::to_value(&response).unwrap()).unwrap();
        assert_eq!(back, response);
    }
}
