//! Translation of yoagent's event stream into the normalized vocabulary.
//!
//! One drain task owns the monotonic `seq` counter, so streaming deltas,
//! tool verdicts, and loop signals interleave in arrival order with explicit
//! parent correlation. Denied calls are reported once: a [`PolicyOutcome`]
//! becomes
//! `Authorized`/`Denied`, and the loop's own error `ToolExecutionEnd` for an
//! already-denied call is absorbed (the denial already told the story).

use std::collections::HashSet;

use mm_agent::{
    AgentEvent as MmEvent, AgentEventKind as MmKind, AgentEventSink, AgentLoopError, RunId,
};
use mm_core::{SessionId, TurnId};
use yoagent::agent_loop::{AGENT_STOPPED_PREFIX, CANCELLED_MARKER};
use yoagent::types::{
    AgentEvent as YEvent, AgentMessage as YAgentMessage, Content as YContent, Message as YMessage,
    StopReason as YStopReason, StreamDelta as YDelta,
};

use crate::convert::yo_agent_message_to_mm;
use crate::tools::{PolicyOutcome, TOOL_LOG_MARKER};

/// Mutable drain state: sequencing, turn tracking, and summary counts.
#[derive(Debug)]
pub struct DrainState {
    run_id: RunId,
    session_id: SessionId,
    turn_id: Option<TurnId>,
    seq: u64,
    iteration: u32,
    current_model_request: Option<String>,
    denied_calls: HashSet<String>,
    /// (total, succeeded, failed, denied)
    pub tool_total: u32,
    pub tool_succeeded: u32,
    pub tool_failed: u32,
    pub tool_denied: u32,
    pub usage_in: u64,
    pub usage_out: u64,
    pub loop_aborted: bool,
    pub loop_abort_reason: Option<String>,
    pub input_rejected: Option<String>,
    pub provider_retries: u32,
    pub agent_end_stats_in: u64,
    pub agent_end_stats_out: u64,
    pub saw_agent_end: bool,
}

impl DrainState {
    /// Begin draining one run.
    pub fn new(run_id: RunId, session_id: SessionId, turn_id: Option<TurnId>) -> Self {
        Self {
            run_id,
            session_id,
            turn_id,
            seq: 0,
            iteration: 0,
            current_model_request: None,
            denied_calls: HashSet::new(),
            tool_total: 0,
            tool_succeeded: 0,
            tool_failed: 0,
            tool_denied: 0,
            usage_in: 0,
            usage_out: 0,
            loop_aborted: false,
            loop_abort_reason: None,
            input_rejected: None,
            provider_retries: 0,
            agent_end_stats_in: 0,
            agent_end_stats_out: 0,
            saw_agent_end: false,
        }
    }

    fn event(&mut self, kind: MmKind) -> MmEvent {
        let event = MmEvent {
            run_id: self.run_id.clone(),
            session_id: self.session_id.clone(),
            turn_id: self.turn_id.clone(),
            seq: self.seq,
            iteration: self.iteration,
            kind,
            parent_seq: self.seq.checked_sub(1),
            model_request_id: self.current_model_request.clone(),
            tool_call_id: None,
            detail: serde_json::Value::Null,
        };
        self.seq += 1;
        event
    }

    fn tool_event(&mut self, kind: MmKind, tool_call_id: &str) -> MmEvent {
        let mut event = self.event(kind);
        event.tool_call_id = Some(tool_call_id.to_owned());
        event
    }

    /// Ingest one policy verdict.
    pub async fn ingest_policy(
        &mut self,
        outcome: PolicyOutcome,
        sink: &AgentEventSink,
    ) -> Result<(), AgentLoopError> {
        if outcome.allowed {
            let event = self.tool_event(MmKind::ToolCallAuthorized, &outcome.tool_call_id);
            sink.emit(event).await?;
        } else {
            self.tool_denied += 1;
            self.denied_calls.insert(outcome.tool_call_id.clone());
            let mut event = self.tool_event(MmKind::ToolCallDenied, &outcome.tool_call_id);
            // Same text the loop feeds back as an error tool result
            // (`denied_tool_call` → `unexecuted_tool_call`), i.e. what the
            // LLM sees next, alongside the structured denial reason.
            let reason = outcome.reason.clone().unwrap_or_default();
            event.detail = serde_json::json!({
                "reason": outcome.reason,
                "tool": outcome.tool_name,
                "output": format!("Tool call denied: {reason}"),
                "is_error": true,
            });
            sink.emit(event).await?;
        }
        Ok(())
    }

    /// Ingest one yoagent event. Returns `true` when the run's `AgentEnd`
    /// arrived (the channel closes right after).
    pub async fn ingest(
        &mut self,
        event: YEvent,
        sink: &AgentEventSink,
    ) -> Result<bool, AgentLoopError> {
        match event {
            YEvent::AgentStart => {
                let mut started = self.event(MmKind::RunStarted);
                started.detail = serde_json::json!({"loop": "yoagent"});
                sink.emit(started).await?;
            }
            YEvent::TurnStart => {
                self.iteration += 1;
                self.current_model_request = Some(format!("turn-{}", self.iteration));
                let started = self.event(MmKind::ModelRequestStarted);
                sink.emit(started).await?;
            }
            YEvent::MessageStart { .. } => {}
            YEvent::MessageUpdate { delta, .. } => {
                let (kind, text) = match &delta {
                    YDelta::Text { delta } => ("text", delta.clone()),
                    YDelta::Thinking { delta } => ("reasoning", delta.clone()),
                    YDelta::ToolCallDelta { delta } => ("tool_args", delta.clone()),
                    _ => ("unknown", String::new()),
                };
                let mut event = self.event(MmKind::ModelResponseChunk);
                event.detail = serde_json::json!({"delta_kind": kind, "delta": text});
                sink.emit(event).await?;
            }
            YEvent::MessageEnd { message } => {
                let mut event = self.event(MmKind::AssistantMessage);
                event.detail = assistant_detail(&message);
                sink.emit(event).await?;
            }
            YEvent::TurnEnd { message, .. } => {
                if let YAgentMessage::Llm(YMessage::Assistant { usage, .. }) = &message {
                    self.usage_in += usage.input;
                    self.usage_out += usage.output;
                }
                let mut event = self.event(MmKind::LoopContinued);
                event.detail = serde_json::json!({
                    "usage_in": self.usage_in,
                    "usage_out": self.usage_out,
                });
                sink.emit(event).await?;
            }
            YEvent::ToolExecutionStart {
                tool_call_id,
                tool_name,
                args,
            } => {
                self.tool_total += 1;
                let mut event = self.tool_event(MmKind::ToolCallRequested, &tool_call_id);
                event.detail = serde_json::json!({"name": tool_name, "args": args});
                sink.emit(event).await?;
                let started = self.tool_event(MmKind::ToolCallStarted, &tool_call_id);
                sink.emit(started).await?;
            }
            YEvent::ToolExecutionUpdate {
                tool_call_id,
                tool_name,
                partial_result,
                ..
            } => {
                let mut event = self.tool_event(MmKind::ToolCallProgress, &tool_call_id);
                event.detail = serde_json::json!({
                    "tool": tool_name,
                    "partial": partial_result.content.iter().filter_map(|block| match block {
                        YContent::Text { text } => Some(text.clone()),
                        _ => None,
                    }).collect::<Vec<_>>().join(""),
                });
                sink.emit(event).await?;
            }
            YEvent::ToolExecutionEnd {
                tool_call_id,
                tool_name,
                result,
                is_error,
            } => {
                if self.denied_calls.contains(&tool_call_id) {
                    // The denial already told the story; don't double-report.
                    return Ok(false);
                }
                // The exact text fed back to the model on the next request:
                // `result.content` becomes the `Message::ToolResult` content
                // the loop appends to history (see `convert::yo_message_to_llm`).
                // Persist it here so `run.tool_result` shows what the LLM sees,
                // including the `[tool error]` prefix the provider adds on errors.
                let mut output = tool_output_text(&result.content);
                if is_error && !output.starts_with("[tool error]") {
                    output = format!("[tool error] {output}");
                }
                // Split the internal tool log off the model-visible text.
                // Success carries it structured in `result.details.log`; the
                // failure path (`ToolError::Failed` is string-only) embeds it
                // after `TOOL_LOG_MARKER` (see `tools.rs`). Either way the
                // persisted `output` stays model-faithful minus the marker,
                // and `detail.log` holds the observability text.
                let mut log: Option<String> = result
                    .details
                    .get("log")
                    .and_then(|value| value.as_str())
                    .map(str::to_owned);
                if let Some(index) = output.find(TOOL_LOG_MARKER) {
                    let after = output[index + TOOL_LOG_MARKER.len()..].to_owned();
                    output.truncate(index);
                    if log.is_none() && !after.trim().is_empty() {
                        log = Some(after);
                    }
                }
                let detail = serde_json::json!({
                    "tool": tool_name,
                    "output": output,
                    "is_error": is_error,
                    "log": log,
                });
                if is_error {
                    self.tool_failed += 1;
                    let mut event = self.tool_event(MmKind::ToolCallFailed, &tool_call_id);
                    event.detail = detail;
                    sink.emit(event).await?;
                } else {
                    self.tool_succeeded += 1;
                    let mut event = self.tool_event(MmKind::ToolCallCompleted, &tool_call_id);
                    event.detail = detail;
                    sink.emit(event).await?;
                }
            }
            YEvent::ProgressMessage {
                tool_call_id, text, ..
            } => {
                let mut event = self.tool_event(MmKind::ToolCallProgress, &tool_call_id);
                event.detail = serde_json::json!({"text": text});
                sink.emit(event).await?;
            }
            YEvent::ProviderRetry {
                attempt,
                max_attempts,
                error,
                delay_ms,
                ..
            } => {
                // Unreachable with `RetryConfig::none`; recorded defensively.
                self.provider_retries += 1;
                let mut event = self.event(MmKind::LoopContinued);
                event.detail = serde_json::json!({
                    "provider_retry": {"attempt": attempt, "max_attempts": max_attempts,
                                       "error": error, "delay_ms": delay_ms},
                });
                sink.emit(event).await?;
            }
            YEvent::LoopDetected {
                tool_name,
                repetitions,
                aborted,
                ..
            } => {
                let mut event = self.event(MmKind::LoopDetected);
                event.detail = serde_json::json!({"tool": tool_name, "repetitions": repetitions, "aborted": aborted});
                sink.emit(event).await?;
                if aborted {
                    self.loop_aborted = true;
                    self.loop_abort_reason =
                        Some(format!("{tool_name} repeated {repetitions} times"));
                }
            }
            YEvent::ContextCompacted { .. } => {
                // Unreachable: compaction is disabled. Recorded, never hidden.
                let mut event = self.event(MmKind::ContextRefreshed);
                event.detail = serde_json::json!({"unexpected": "context compacted despite disabled compaction"});
                sink.emit(event).await?;
            }
            YEvent::InputRejected { reason } => {
                // Unreachable: no input filters are installed. Recorded, and
                // remembered for the terminal mapping.
                self.input_rejected = Some(reason.clone());
                let mut event = self.event(MmKind::ToolCallDenied);
                event.detail = serde_json::json!({"reason": reason, "source": "input_filter"});
                sink.emit(event).await?;
            }
            YEvent::AgentEnd { stats, .. } => {
                self.agent_end_stats_in = stats.usage.input;
                self.agent_end_stats_out = stats.usage.output;
                self.saw_agent_end = true;
                return Ok(true);
            }
            _ => {}
        }
        Ok(false)
    }

    /// Build one event advancing the sequence (terminal lifecycle events).
    pub fn advance(&mut self, kind: MmKind) -> MmEvent {
        self.event(kind)
    }

    /// Convert the drained transcript tail into Meta-Mind messages.
    pub fn transcript_to_mm(messages: &[YAgentMessage]) -> Vec<mm_agent::AgentMessage> {
        messages.iter().map(yo_agent_message_to_mm).collect()
    }
}

/// Assistant-message detail: stop reason plus visible text.
fn assistant_detail(message: &YAgentMessage) -> serde_json::Value {
    match message {
        YAgentMessage::Llm(YMessage::Assistant {
            content,
            stop_reason,
            ..
        }) => {
            serde_json::json!({
                "stop_reason": stop_reason.to_string(),
                "text": yo_text(content),
            })
        }
        YAgentMessage::Llm(YMessage::User { content, .. }) => {
            serde_json::json!({"role": "user", "text": yo_text(content)})
        }
        YAgentMessage::Llm(YMessage::ToolResult {
            tool_call_id,
            tool_name,
            is_error,
            ..
        }) => {
            serde_json::json!({
                "role": "tool_result", "tool_call_id": tool_call_id,
                "tool": tool_name, "is_error": is_error,
            })
        }
        YAgentMessage::Custom(custom) => {
            serde_json::json!({"role": "custom", "kind": custom.kind})
        }
    }
}

/// The tool-result text the model sees on its next request.
///
/// Mirrors `convert::yo_message_to_llm`: the loop's `Message::ToolResult`
/// carries `result.content`, and the provider concatenates its text blocks
/// (prefixing `[tool error]` when `is_error`). Persisting the same string
/// here keeps `run.tool_result` faithful to the model's view.
fn tool_output_text(content: &[YContent]) -> String {
    let mut out = String::new();
    for block in content {
        match block {
            YContent::Text { text } => out.push_str(text),
            YContent::Thinking { thinking, .. } => out.push_str(thinking),
            YContent::Image { mime_type, .. } => {
                out.push_str(&format!("[image omitted: {mime_type}]"));
            }
            _ => {}
        }
    }
    out
}

fn yo_text(content: &[YContent]) -> String {
    let mut out = String::new();
    for block in content {
        match block {
            YContent::Text { text } => out.push_str(text),
            YContent::Thinking { thinking, .. } => out.push_str(thinking),
            YContent::ToolCall { name, .. } => out.push_str(&format!("[tool call: {name}]")),
            YContent::Image { mime_type, .. } => {
                out.push_str(&format!("[image omitted: {mime_type}]"));
            }
            _ => {}
        }
    }
    out
}

/// Mirror of the loop's own outcome classification: inspect the transcript
/// tail the way `run_outcome` does and map it to a Meta-Mind termination.
pub fn terminal_reason(
    transcript: &[YAgentMessage],
    cancel_requested: bool,
    loop_aborted: bool,
    loop_abort_reason: Option<&str>,
    input_rejected: Option<&str>,
) -> mm_agent::TerminationReason {
    use mm_agent::TerminationReason as R;
    if loop_aborted {
        let _ = loop_abort_reason;
        return R::MaxIterations;
    }
    if let Some(reason) = input_rejected {
        let _ = reason;
        return R::PolicyTerminated;
    }
    match transcript.last() {
        Some(YAgentMessage::Llm(YMessage::User { content, .. })) => match content.first() {
            Some(YContent::Text { text }) if text == CANCELLED_MARKER => R::Cancelled,
            Some(YContent::Text { text }) if text.starts_with(AGENT_STOPPED_PREFIX) => {
                stop_marker_reason(text)
            }
            _ if cancel_requested => R::Cancelled,
            _ => R::ModelStop,
        },
        Some(YAgentMessage::Llm(YMessage::Assistant { stop_reason, .. })) => match stop_reason {
            YStopReason::Aborted => R::Cancelled,
            YStopReason::Error => R::ProviderFailure,
            YStopReason::Stop | YStopReason::Length | YStopReason::Refusal => R::ModelStop,
            YStopReason::ToolUse => R::ToolFailure,
            _ => R::ModelStop,
        },
        _ if cancel_requested => R::Cancelled,
        _ => R::ModelStop,
    }
}

/// Map an `[Agent stopped: …]` marker to the budget that fired, by keyword.
fn stop_marker_reason(marker: &str) -> mm_agent::TerminationReason {
    use mm_agent::TerminationReason as R;
    let lower = marker.to_ascii_lowercase();
    if lower.contains("cancel") {
        R::Cancelled
    } else if lower.contains("token") {
        R::TokenBudgetExhausted
    } else if lower.contains("time") || lower.contains("duration") || lower.contains("deadline") {
        R::TimeBudgetExhausted
    } else {
        R::MaxIterations
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yoagent::types::{Message as YMessage, Usage as YUsage};

    fn assistant(stop_reason: YStopReason) -> YAgentMessage {
        YAgentMessage::Llm(YMessage::assistant(
            vec![YContent::Text {
                text: "done".into(),
            }],
            stop_reason,
            "m",
            "agentstream",
            YUsage::default(),
        ))
    }

    #[test]
    fn stop_marker_keywords_map_to_budgets() {
        use mm_agent::TerminationReason as R;
        assert_eq!(
            stop_marker_reason("[Agent stopped: cancelled]"),
            R::Cancelled
        );
        assert_eq!(
            stop_marker_reason("[Agent stopped: max turns (3) reached]"),
            R::MaxIterations
        );
        assert_eq!(
            stop_marker_reason("[Agent stopped: token budget exceeded]"),
            R::TokenBudgetExhausted
        );
        assert_eq!(
            stop_marker_reason("[Agent stopped: deadline reached]"),
            R::TimeBudgetExhausted
        );
    }

    #[test]
    fn terminal_mapping_mirrors_the_loop() {
        use mm_agent::TerminationReason as R;
        assert_eq!(
            terminal_reason(&[assistant(YStopReason::Stop)], false, false, None, None),
            R::ModelStop
        );
        assert_eq!(
            terminal_reason(&[assistant(YStopReason::Error)], false, false, None, None),
            R::ProviderFailure
        );
        assert_eq!(
            terminal_reason(&[assistant(YStopReason::Aborted)], false, false, None, None),
            R::Cancelled
        );
        assert_eq!(
            terminal_reason(&[assistant(YStopReason::Stop)], true, false, None, None),
            // A cancel after a finished model stop changes nothing.
            R::ModelStop
        );
        assert_eq!(terminal_reason(&[], true, false, None, None), R::Cancelled);
        assert_eq!(
            terminal_reason(
                &[assistant(YStopReason::Stop)],
                false,
                true,
                Some("x"),
                None
            ),
            R::MaxIterations
        );
        assert_eq!(
            terminal_reason(
                &[assistant(YStopReason::Stop)],
                false,
                false,
                None,
                Some("nope")
            ),
            R::PolicyTerminated
        );
    }
}
