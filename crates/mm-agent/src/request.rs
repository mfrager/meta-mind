//! Meta-Mind-owned run request types.
//!
//! These types belong to Meta-Mind, not to any loop library. Loop adapters
//! convert them at the boundary (Phase 2) and must never leak library-native
//! message types back out.
//!
//! The request carries a [`ModelHandle`], never credentials: it is
//! type-impossible to pass a provider URL or API key through this contract.

use mm_core::{SessionId, TurnId};
use serde::{Deserialize, Serialize};

use crate::ids::RunId;

/// Who wrote a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentRole {
    /// Prompt / instructions.
    System,
    /// The operator or upstream task.
    User,
    /// The model.
    Assistant,
    /// A tool result fed back into the conversation.
    Tool,
}

/// One ordered content unit inside a message.
///
/// A single assistant message may carry both user-visible text and tool calls;
/// adapters must preserve that mix in order instead of flattening it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ContentBlock {
    /// User-visible text.
    Text {
        /// The text.
        text: String,
    },
    /// Model reasoning / thinking content, where supported.
    Reasoning {
        /// The reasoning text.
        text: String,
    },
    /// A tool call proposed by the model.
    ToolCall {
        /// Provider/tool-call id, echoed on the result.
        id: String,
        /// Tool name.
        name: String,
        /// Raw JSON arguments.
        arguments: serde_json::Value,
    },
    /// A tool result.
    ToolResult {
        /// The call this result answers.
        tool_call_id: String,
        /// Tool name.
        name: String,
        /// Structured result payload.
        result: serde_json::Value,
        /// Whether the tool reported failure.
        is_error: bool,
    },
}

/// One conversation message in Meta-Mind's vocabulary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentMessage {
    /// Who wrote it.
    pub role: AgentRole,
    /// Ordered content units.
    pub blocks: Vec<ContentBlock>,
}

impl AgentMessage {
    /// A system message with one text block.
    pub fn system(text: impl Into<String>) -> Self {
        Self {
            role: AgentRole::System,
            blocks: vec![ContentBlock::Text { text: text.into() }],
        }
    }

    /// A user message with one text block.
    pub fn user(text: impl Into<String>) -> Self {
        Self {
            role: AgentRole::User,
            blocks: vec![ContentBlock::Text { text: text.into() }],
        }
    }

    /// An assistant message with one text block.
    pub fn assistant_text(text: impl Into<String>) -> Self {
        Self {
            role: AgentRole::Assistant,
            blocks: vec![ContentBlock::Text { text: text.into() }],
        }
    }

    /// Concatenated [`ContentBlock::Text`] (and reasoning, when
    /// `include_reasoning`) content, in order.
    pub fn text_content(&self, include_reasoning: bool) -> String {
        let mut out = String::new();
        for block in &self.blocks {
            match block {
                ContentBlock::Text { text } => out.push_str(text),
                ContentBlock::Reasoning { text } if include_reasoning => out.push_str(text),
                _ => {}
            }
        }
        out
    }

    /// Tool calls carried by this message, in order.
    pub fn tool_calls(&self) -> Vec<(&str, &str, &serde_json::Value)> {
        self.blocks
            .iter()
            .filter_map(|block| match block {
                ContentBlock::ToolCall {
                    id,
                    name,
                    arguments,
                } => Some((id.as_str(), name.as_str(), arguments)),
                _ => None,
            })
            .collect()
    }
}

/// How the loop reaches the model: a profile id or an opaque Agentstream
/// handle. There is deliberately no URL / API-key / client variant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelHandle {
    /// A model profile id resolved by the coordinator to Agentstream.
    Profile(String),
    /// An opaque Agentstream model handle (preferred when available).
    AgentstreamHandle(String),
}

impl ModelHandle {
    /// The profile id, when this handle names a profile.
    pub fn profile_name(&self) -> Option<&str> {
        match self {
            Self::Profile(name) => Some(name.as_str()),
            Self::AgentstreamHandle(_) => None,
        }
    }
}

/// Per-run budgets. The coordinator (Phase 4) enforces these; loops must also
/// observe cancellation and terminate instead of hanging.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunLimits {
    /// Maximum loop iterations.
    pub max_iterations: u32,
    /// Maximum model requests.
    pub max_model_requests: u32,
    /// Maximum tool calls.
    pub max_tool_calls: u32,
    /// Maximum input tokens for the run.
    pub max_tokens_in: u32,
    /// Maximum output tokens for the run.
    pub max_tokens_out: u32,
    /// Wall-clock budget in seconds.
    pub wall_clock_secs: u64,
    /// Maximum bytes of tool output kept inline per result.
    pub max_tool_output_bytes: usize,
}

impl Default for RunLimits {
    fn default() -> Self {
        Self {
            max_iterations: 40,
            max_model_requests: 80,
            max_tool_calls: 200,
            max_tokens_in: 128_000,
            max_tokens_out: 32_000,
            wall_clock_secs: 900,
            max_tool_output_bytes: 64 * 1024,
        }
    }
}

/// One tool available to this run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedTool {
    /// Tool name.
    pub name: String,
    /// One line the model sees.
    pub description: String,
    /// Draft 2020-12 parameters object.
    pub parameters: serde_json::Value,
}

/// The run-scoped tool set: only these tools are visible to the loop.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedToolSet {
    /// Tools in model-visible order.
    pub tools: Vec<ResolvedTool>,
}

impl ResolvedToolSet {
    /// An empty tool set.
    pub fn empty() -> Self {
        Self::default()
    }

    /// Tool names in model-visible order.
    pub fn names(&self) -> Vec<&str> {
        self.tools.iter().map(|tool| tool.name.as_str()).collect()
    }

    /// Find a tool by name.
    pub fn find(&self, name: &str) -> Option<&ResolvedTool> {
        self.tools.iter().find(|tool| tool.name == name)
    }
}

/// How long the runtime environment lives. Explicit per run; never inferred
/// from the loop implementation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvRetention {
    /// Destroyed when the run ends.
    Ephemeral,
    /// Reused across runs in the session, then cleaned up.
    Session,
    /// Attached to a named persistent workspace.
    NamedWorkspace(String),
}

/// Which environment the run uses. The handle itself is resolved by the
/// coordinator (Phase 4); the loop only sees this attachment description.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvAttachment {
    /// Backend id (e.g. `"bashkit"`).
    pub backend: String,
    /// Opaque handle id, once resolved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handle_id: Option<String>,
    /// Lifetime policy for the environment.
    pub retention: EnvRetention,
}

/// When dynamic context is refreshed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextRefreshPolicy {
    /// Refresh `[STATE]`-style context before every model request.
    #[default]
    BeforeEachModelRequest,
    /// Build context once; never refresh.
    Never,
}

/// One complete, bounded agent run: input, budgets, tools, environment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentRunRequest {
    /// This run.
    pub run_id: RunId,
    /// Owning session.
    pub session_id: SessionId,
    /// The turn that started this run, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<TurnId>,
    /// Input conversation in Meta-Mind's vocabulary.
    pub messages: Vec<AgentMessage>,
    /// How to reach the model (profile or Agentstream handle).
    pub model: ModelHandle,
    /// Fully rendered system prompt.
    pub system_prompt: String,
    /// Prompt reference (strategy + hash), for observability.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_ref: Option<String>,
    /// Run budgets.
    pub limits: RunLimits,
    /// Only these tools are visible to the loop.
    pub tools: ResolvedToolSet,
    /// Which environment the run uses.
    pub env: EnvAttachment,
    /// When dynamic context refreshes.
    pub context_refresh: ContextRefreshPolicy,
    /// Free-form run metadata (never credentials).
    #[serde(default)]
    pub metadata: serde_json::Value,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> AgentRunRequest {
        AgentRunRequest {
            run_id: RunId::new("01j0000000000000000000000"),
            session_id: SessionId::new("s1"),
            turn_id: None,
            messages: vec![AgentMessage::user("hello")],
            model: ModelHandle::Profile("default".into()),
            system_prompt: "be helpful".into(),
            prompt_ref: None,
            limits: RunLimits::default(),
            tools: ResolvedToolSet::empty(),
            env: EnvAttachment {
                backend: "bashkit".into(),
                handle_id: None,
                retention: EnvRetention::Session,
            },
            context_refresh: ContextRefreshPolicy::BeforeEachModelRequest,
            metadata: serde_json::Value::Null,
        }
    }

    #[test]
    fn request_round_trips_through_json() {
        let back: AgentRunRequest =
            serde_json::from_value(serde_json::to_value(request()).unwrap()).unwrap();
        assert_eq!(back, request());
    }

    #[test]
    fn mixed_text_and_tool_calls_preserve_order() {
        let message = AgentMessage {
            role: AgentRole::Assistant,
            blocks: vec![
                ContentBlock::Text {
                    text: "working on it ".into(),
                },
                ContentBlock::ToolCall {
                    id: "c1".into(),
                    name: "bash".into(),
                    arguments: serde_json::json!({"command": "ls"}),
                },
                ContentBlock::Text {
                    text: " done".into(),
                },
            ],
        };
        assert_eq!(message.text_content(false), "working on it  done");
        assert_eq!(
            message.tool_calls(),
            vec![("c1", "bash", &serde_json::json!({"command": "ls"}))]
        );
    }

    #[test]
    fn model_handle_exposes_no_credential_surface() {
        // Compile-level guarantee, re-asserted as a serialized-shape test:
        // neither variant carries a url/key/client field.
        let value = serde_json::to_value(ModelHandle::Profile("p".into())).unwrap();
        assert!(value.get("url").is_none());
        assert!(value.get("api_key").is_none());
        assert!(value.get("client").is_none());
    }
}
