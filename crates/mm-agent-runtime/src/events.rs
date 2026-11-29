//! The correlated trace: drain, count, correlate.
//!
//! The coordinator hands the loop an [`AgentEventSink`] and spawns
//! [`drain_events`] before the run starts, so slow reasoning never blocks on
//! a full channel. The drain collects the loop's normalized events into the
//! run's event log; high-frequency transient deltas (chunks, progress) flow
//! through the same sink but only counts are kept durably — the coordinator
//! decides persistence, per the durable-vs-transient split.
//!
//! [`model_request_ids`] recovers the Agentstream request ids observed in
//! the stream, in first-seen order, so the trace joins model calls to
//! journaled gateway requests without trusting any single event.
//!
//! [`AgentEventSink`]: mm_agent::AgentEventSink

use std::collections::HashSet;

use mm_agent::AgentEvent;
use tracing::debug;

/// Drain the loop's event stream into the run log.
///
/// Ends when every sender is dropped (the loop returns and the coordinator
/// releases its own sink). Emitting loops never observe this task: a closed
/// receiver would already have failed their `emit`, which is a harness bug,
/// not a run outcome.
pub async fn drain_events(receiver: tokio::sync::mpsc::Receiver<AgentEvent>) -> Vec<AgentEvent> {
    drain_events_with_tap(receiver, None).await
}

/// Drain the loop's event stream, forwarding each event to `tap` live (in
/// arrival order) before collecting it. The tap lets the serve layer persist
/// `run.tool_call` / `run.tool_result` interleaved with the gateway's
/// `llm.*` events instead of bursting them after the run.
pub async fn drain_events_with_tap(
    mut receiver: tokio::sync::mpsc::Receiver<AgentEvent>,
    tap: Option<std::sync::Arc<dyn Fn(&AgentEvent) + Send + Sync>>,
) -> Vec<AgentEvent> {
    let mut log = Vec::new();
    while let Some(event) = receiver.recv().await {
        if let Some(tap) = &tap {
            tap(&event);
        }
        log.push(event);
    }
    debug!(events = log.len(), "event drain finished");
    log
}

/// Agentstream request ids observed in the stream, in first-seen order.
pub fn model_request_ids(events: &[AgentEvent]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut ordered = Vec::new();
    for event in events {
        if let Some(id) = &event.model_request_id {
            if seen.insert(id.clone()) {
                ordered.push(id.clone());
            }
        }
    }
    ordered
}

/// Count events per kind, sorted by kind name.
pub fn count_by_kind(events: &[AgentEvent]) -> Vec<(String, u64)> {
    let mut counts: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
    for event in events {
        *counts.entry(format!("{:?}", event.kind)).or_default() += 1;
    }
    let mut counted: Vec<(String, u64)> = counts.into_iter().collect();
    counted.sort();
    counted
}

#[cfg(test)]
mod tests {
    use super::*;
    use mm_agent::{AgentEventKind, AgentEventSink, RunId};
    use mm_core::SessionId;

    fn event(seq: u64, model_request_id: Option<&str>) -> AgentEvent {
        AgentEvent {
            run_id: RunId::new("r"),
            session_id: SessionId::new("s"),
            turn_id: None,
            seq,
            iteration: 0,
            kind: AgentEventKind::LoopContinued,
            parent_seq: seq.checked_sub(1),
            model_request_id: model_request_id.map(str::to_owned),
            tool_call_id: None,
            detail: serde_json::Value::Null,
        }
    }

    #[tokio::test]
    async fn drain_collects_everything_in_order() {
        let (sink, receiver) = AgentEventSink::for_test();
        sink.emit(event(0, Some("m1"))).await.unwrap();
        sink.emit(event(1, Some("m1"))).await.unwrap();
        sink.emit(event(2, Some("m2"))).await.unwrap();
        drop(sink);
        let log = drain_events(receiver).await;
        assert_eq!(log.len(), 3);
        assert_eq!(
            model_request_ids(&log),
            vec!["m1".to_owned(), "m2".to_owned()]
        );
        let counts = count_by_kind(&log);
        assert_eq!(counts, vec![("LoopContinued".to_owned(), 3)]);
    }
}
