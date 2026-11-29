//! The normalized agent-event vocabulary.
//!
//! The UI, logging subsystem, and downstream crates consume these events, not
//! any loop library's native event type. Every event carries run/session
//! identity, a monotonic `seq`, and correlation ids for model requests and
//! tool calls where available.

use mm_core::{SessionId, TurnId};
use serde::{Deserialize, Serialize};

use crate::errors::AgentLoopError;
use crate::ids::RunId;

/// The event vocabulary, independent of any loop implementation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentEventKind {
    /// The run started.
    RunStarted,
    /// The run reached a terminal result.
    RunFinished,
    /// A model request was issued (correlate via `model_request_id`).
    ModelRequestStarted,
    /// A streamed model delta arrived (transient; not one DB row each).
    ModelResponseChunk,
    /// An assistant message update (delta or final).
    AssistantMessage,
    /// The model requested a tool call.
    ToolCallRequested,
    /// Authorization allowed the call.
    ToolCallAuthorized,
    /// Authorization denied the call (structured reason in `detail`).
    ToolCallDenied,
    /// Execution of the call started.
    ToolCallStarted,
    /// Execution progress / streamed output.
    ToolCallProgress,
    /// Execution completed.
    ToolCallCompleted,
    /// Execution failed (distinct from denial).
    ToolCallFailed,
    /// Dynamic context was refreshed before a model request.
    ContextRefreshed,
    /// The loop continued to another iteration.
    LoopContinued,
    /// The loop detected a repetition / stall.
    LoopDetected,
    /// A budget was exhausted.
    BudgetExhausted,
    /// The run was cancelled.
    Cancelled,
    /// The run terminated with a [`crate::result::TerminationReason`].
    Terminated,
}

/// One normalized lifecycle event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentEvent {
    /// This run.
    pub run_id: RunId,
    /// Owning session.
    pub session_id: SessionId,
    /// The turn that started the run, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<TurnId>,
    /// Monotonic sequence within the run. Starts at 0, increments by 1.
    pub seq: u64,
    /// Loop iteration (0-based) that produced this event.
    pub iteration: u32,
    /// What happened.
    pub kind: AgentEventKind,
    /// Parent event `seq`, for explicit correlation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_seq: Option<u64>,
    /// Agentstream request/call id, for model events.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_request_id: Option<String>,
    /// Tool-call id, for tool events.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    /// Structured detail (reason, deltas, exit status, ...).
    #[serde(default)]
    pub detail: serde_json::Value,
}

impl AgentEvent {
    /// Build an event; `detail` defaults to null.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        run_id: RunId,
        session_id: SessionId,
        seq: u64,
        iteration: u32,
        kind: AgentEventKind,
    ) -> Self {
        Self {
            run_id,
            session_id,
            turn_id: None,
            seq,
            iteration,
            kind,
            parent_seq: None,
            model_request_id: None,
            tool_call_id: None,
            detail: serde_json::Value::Null,
        }
    }

    /// Attach structured detail.
    pub fn with_detail(mut self, detail: serde_json::Value) -> Self {
        self.detail = detail;
        self
    }
}

/// The channel-backed sink streaming events to the coordinator / UI layer.
///
/// High-frequency transient deltas (chunks, progress) flow through the same
/// sink but need not each become a durable record; the coordinator decides
/// what to persist (Phase 4).
#[derive(Debug, Clone)]
pub struct AgentEventSink {
    sender: tokio::sync::mpsc::Sender<AgentEvent>,
}

impl AgentEventSink {
    /// Create a bounded sink and its receiver.
    pub fn new(capacity: usize) -> (Self, tokio::sync::mpsc::Receiver<AgentEvent>) {
        let (sender, receiver) = tokio::sync::mpsc::channel(capacity);
        (Self { sender }, receiver)
    }

    /// A sink/receiver pair sized for tests.
    pub fn for_test() -> (Self, tokio::sync::mpsc::Receiver<AgentEvent>) {
        Self::new(1024)
    }

    /// Emit one event. A closed receiver surfaces as `Internal`, never silent.
    pub async fn emit(&self, event: AgentEvent) -> Result<(), AgentLoopError> {
        self.sender.send(event).await.map_err(|error| {
            AgentLoopError::Internal(format!(
                "event receiver closed: {}",
                error.0.kind.kind_str()
            ))
        })
    }

    /// Best-effort emit; drops only when the channel is full.
    pub fn try_emit(&self, event: AgentEvent) -> Result<(), AgentLoopError> {
        self.sender.try_send(event).map_err(|error| {
            AgentLoopError::Internal(format!("event sink full or closed: {error}"))
        })
    }
}

trait KindStr {
    fn kind_str(&self) -> &'static str;
}

impl KindStr for AgentEventKind {
    fn kind_str(&self) -> &'static str {
        match self {
            Self::RunStarted => "run_started",
            Self::RunFinished => "run_finished",
            Self::ModelRequestStarted => "model_request_started",
            Self::ModelResponseChunk => "model_response_chunk",
            Self::AssistantMessage => "assistant_message",
            Self::ToolCallRequested => "tool_call_requested",
            Self::ToolCallAuthorized => "tool_call_authorized",
            Self::ToolCallDenied => "tool_call_denied",
            Self::ToolCallStarted => "tool_call_started",
            Self::ToolCallProgress => "tool_call_progress",
            Self::ToolCallCompleted => "tool_call_completed",
            Self::ToolCallFailed => "tool_call_failed",
            Self::ContextRefreshed => "context_refreshed",
            Self::LoopContinued => "loop_continued",
            Self::LoopDetected => "loop_detected",
            Self::BudgetExhausted => "budget_exhausted",
            Self::Cancelled => "cancelled",
            Self::Terminated => "terminated",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_kind_strings_are_stable() {
        assert_eq!(
            serde_json::to_value(AgentEventKind::ToolCallDenied).unwrap(),
            serde_json::Value::String("tool_call_denied".into())
        );
    }

    #[tokio::test]
    async fn sink_delivers_events_in_order() {
        let (sink, mut receiver) = AgentEventSink::for_test();
        for seq in 0..3 {
            sink.emit(AgentEvent::new(
                RunId::new("r"),
                SessionId::new("s"),
                seq,
                0,
                AgentEventKind::LoopContinued,
            ))
            .await
            .unwrap();
        }
        drop(sink);
        let mut seqs = Vec::new();
        while let Some(event) = receiver.recv().await {
            seqs.push(event.seq);
        }
        assert_eq!(seqs, vec![0, 1, 2]);
    }
}
