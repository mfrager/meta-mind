//! Phase 1 visualizer event contract (`primitive.*` agentstream events).
//!
//! Payload keys are camelCase to match the agentstream envelope conventions.
//! Events are persisted (only `llm.delta` is live-only). Every event carries
//! stable `graph` + `node`/`from`/`to` + `attempt` keys so Phase 3 can fold
//! `node_started` -> `node_finished` onto the same row. Payloads carry ids,
//! hashes, and counts only -- never credentials or file bytes.

use mm_primitive_core::{ActivationState, MessageKind, ResultEnvelope, TaskGraph};

/// Terminal node status on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeFinishedStatus {
    Done,
    Failed,
    Timeout,
    Abandoned,
}

impl NodeFinishedStatus {
    /// Wire string.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Timeout => "timeout",
            Self::Abandoned => "abandoned",
        }
    }

    /// Map a result envelope to a terminal status.
    #[must_use]
    pub fn from_envelope(envelope: &ResultEnvelope) -> Self {
        match envelope {
            ResultEnvelope::Success | ResultEnvelope::Partial => Self::Done,
            ResultEnvelope::Failed
            | ResultEnvelope::Clarification
            | ResultEnvelope::Unauthorized
            | ResultEnvelope::Inconclusive => Self::Failed,
        }
    }
}

/// Sink for visualizer events. The scheduler/revision manager emit here;
/// production wires it to `mm_agentstream::EventStore`, tests use [`VecSink`].
pub trait EventSink: Send + Sync {
    /// Record one event payload.
    fn record(&self, event_type: mm_agentstream::EventType, source: &str, data: serde_json::Value);
}

/// No-op sink (default scheduler path).
#[derive(Debug, Default)]
pub struct NullSink;

impl EventSink for NullSink {
    fn record(
        &self,
        _event_type: mm_agentstream::EventType,
        _source: &str,
        _data: serde_json::Value,
    ) {
    }
}

/// In-memory sink for tests and the Phase 1 acceptance test.
#[derive(Debug, Default)]
pub struct VecSink {
    records: std::sync::Mutex<Vec<(mm_agentstream::EventType, String, serde_json::Value)>>,
}

impl VecSink {
    /// Empty sink.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// All recorded events in emission order.
    #[must_use]
    pub fn records(&self) -> Vec<(mm_agentstream::EventType, String, serde_json::Value)> {
        self.records.lock().expect("sink lock").clone()
    }

    /// Wire names in emission order.
    #[must_use]
    pub fn wire_names(&self) -> Vec<&'static str> {
        self.records
            .lock()
            .expect("sink lock")
            .iter()
            .map(|(event_type, _, _)| event_type.as_str())
            .collect()
    }
}

impl EventSink for VecSink {
    fn record(&self, event_type: mm_agentstream::EventType, source: &str, data: serde_json::Value) {
        self.records
            .lock()
            .expect("sink lock")
            .push((event_type, source.into(), data));
    }
}

/// Lowercase Crockford rendering for a task-graph node id.
///
/// `NodeId` is a plain `Ulid` wrapper without the `as_string` helper the
/// macro-generated ids carry, so rendering lives here next to the payloads.
#[must_use]
pub fn node_str(node: &mm_primitive_core::NodeId) -> String {
    node.0.to_string().to_ascii_lowercase()
}

/// Production sink: appends every visualizer event to the agentstream
/// [`mm_agentstream::EventStore`] under one session/turn.
///
/// This is the Phase 2 transport: the same JSONL file, the same per-session
/// `seq` ordering, the same live broadcast the SSE route tails, and the
/// same `events(from)` pages the snapshot route serves. No second bus, no
/// new route. Append failures are counted (never raised): the scheduler
/// must not fail a run because telemetry failed. The [`crate::graph::GraphStore`]
/// stays authoritative; agentstream rows are a rebuildable projection.
///
/// `EventStore` reset semantics carry over: `llm.delta` stays the only
/// live-only type; every `primitive.*` row persists and consumes a `seq`.
#[derive(Debug)]
pub struct EventStoreSink<'a> {
    store: &'a mm_agentstream::EventStore,
    session_id: String,
    turn_id: Option<String>,
    dropped: std::sync::atomic::AtomicU64,
}

impl<'a> EventStoreSink<'a> {
    /// Sink appending to `store` under `session_id`/`turn_id`.
    #[must_use]
    pub fn new(
        store: &'a mm_agentstream::EventStore,
        session_id: impl Into<String>,
        turn_id: Option<String>,
    ) -> Self {
        Self {
            store,
            session_id: session_id.into(),
            turn_id,
            dropped: std::sync::atomic::AtomicU64::new(0),
        }
    }

    /// Appends that failed (telemetry loss, never run failure).
    #[must_use]
    pub fn dropped(&self) -> u64 {
        self.dropped.load(std::sync::atomic::Ordering::Relaxed)
    }
}

impl EventSink for EventStoreSink<'_> {
    fn record(&self, event_type: mm_agentstream::EventType, source: &str, data: serde_json::Value) {
        let event = mm_agentstream::NewEvent::new(
            self.session_id.clone(),
            self.turn_id.clone(),
            event_type,
            source.to_owned(),
            None,
            data,
        );
        if self.store.append(event).is_err() {
            self.dropped
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

/// Build a `primitive.graph_snapshot` payload from a live graph.
#[must_use]
pub fn graph_snapshot_data(graph: &TaskGraph) -> serde_json::Value {
    let nodes: Vec<serde_json::Value> = graph
        .nodes
        .values()
        .map(|activation| {
            serde_json::json!({
                "node": node_str(&activation.node),
                "primitive": activation.primitive.as_string(),
                "request": activation.request,
                "state": activation_state_str(&activation.state),
                "needId": activation.need_id,
                "routingIndex": activation.routing_index,
                "rationale": activation.rationale,
                "attempt": activation.attempt,
            })
        })
        .collect();
    let edges: Vec<serde_json::Value> = graph
        .edges
        .iter()
        .map(|edge| {
            serde_json::json!({
                "from": node_str(&edge.from),
                "to": node_str(&edge.to),
                "channels": {
                    "result": edge.channels.result,
                    "requirement": edge.channels.requirement,
                    "context": edge.channels.context,
                    "warning": edge.channels.warning,
                },
            })
        })
        .collect();
    serde_json::json!({
        "graph": graph.id,
        "task": graph.task_id.as_string(),
        "revisionRound": graph.revision_round,
        "nodes": nodes,
        "edges": edges,
    })
}

/// Build a `primitive.node_started` payload.
#[allow(clippy::too_many_arguments)]
#[must_use]
pub fn node_started_data(
    graph: &str,
    node: &str,
    primitive: &str,
    family: Option<&str>,
    request: &str,
    need_id: &str,
    rationale: &str,
    attempt: u32,
) -> serde_json::Value {
    serde_json::json!({
        "graph": graph,
        "node": node,
        "primitive": primitive,
        "family": family,
        "request": request,
        "needId": need_id,
        "rationale": rationale,
        "attempt": attempt,
    })
}

/// Build a `primitive.node_finished` payload.
///
/// `primitive` is the executed primitive's id: the per-node audit key the
/// Phase 3 card and health rollups join on (`outcome` + `usage` travel here
/// too; resource bytes never do). Phase 1 (finding 8): `messages` carries the
/// directed payloads behind the summary so the viewer can show the same
/// judged bytes VERIFY saw — never the summary alone. Payloads render as
/// attributed text (kind -> recipient + truncated payload), never file bytes.
#[allow(clippy::too_many_arguments)]
#[must_use]
pub fn node_finished_data(
    graph: &str,
    node: &str,
    primitive: &str,
    status: NodeFinishedStatus,
    attempt: u32,
    summary: Option<&str>,
    evidence_ids: &[String],
    usage: &mm_primitive_core::UsageRecord,
    elapsed_ms: u64,
    messages: &[mm_primitive_core::PrimitiveMessage],
) -> serde_json::Value {
    let rendered: Vec<serde_json::Value> = messages
        .iter()
        .map(|message| {
            let payload = mm_primitive_core::message_payload_text(message);
            let short: String = payload.chars().take(2000).collect();
            serde_json::json!({
                "id": message.id.as_string(),
                "kind": format!("{:?}", message.kind).to_lowercase(),
                "to": message.to.as_string(),
                "payload": short,
            })
        })
        .collect();
    let has_messages = !rendered.is_empty();
    serde_json::json!({
        "graph": graph,
        "node": node,
        "primitive": primitive,
        "status": status.as_str(),
        "attempt": attempt,
        "summary": summary,
        "evidenceIds": evidence_ids,
        "usage": {
            "modelCalls": usage.model_calls,
            "inputTokens": usage.input_tokens,
            "outputTokens": usage.output_tokens,
            "costMicros": usage.cost_micros,
            "wallMs": usage.wall_ms,
            "executions": usage.executions,
        },
        "elapsedMs": elapsed_ms,
        "messages": rendered,
        "hasMessages": has_messages,
        "messageCount": rendered.len(),
    })
}

/// Build a `primitive.edge_traffic` payload.
#[must_use]
pub fn edge_traffic_data(
    graph: &str,
    from: &str,
    to: &str,
    kind: MessageKind,
    message_id: &str,
    bytes: usize,
) -> serde_json::Value {
    serde_json::json!({
        "graph": graph,
        "from": from,
        "to": to,
        "channels": message_kind_channels(&kind),
        "kind": message_kind_str(&kind),
        "messageId": message_id,
        "bytes": bytes,
    })
}

/// Build a `primitive.revision` payload (Phase 2: carries the `φ_t`
/// shape — round, implicated nodes, guidance actions, evidence ids, and
/// LLM rationales — so the visualizer can link a revision to its cause).
#[must_use]
pub fn revision_data(
    graph: &str,
    round: u32,
    implicated: &[String],
    guidance: &[String],
) -> serde_json::Value {
    revision_data_with_evidence(graph, round, implicated, guidance, &[], &[])
}

/// Build a `primitive.revision` payload with evidence linkage.
#[must_use]
pub fn revision_data_with_evidence(
    graph: &str,
    round: u32,
    implicated: &[String],
    guidance: &[String],
    evidence_ids: &[String],
    rationales: &[String],
) -> serde_json::Value {
    serde_json::json!({
        "graph": graph,
        "round": round,
        "implicated": implicated,
        "guidance": guidance,
        "evidenceIds": evidence_ids,
        "rationales": rationales,
    })
}

/// Emit a graph snapshot through a sink.
pub fn emit_snapshot(sink: &dyn EventSink, graph: &TaskGraph) {
    sink.record(
        mm_agentstream::EventType::PrimitiveGraphSnapshot,
        "primitive.runtime",
        graph_snapshot_data(graph),
    );
}

/// Emit `primitive.node_finished{status: abandoned}` for every abandoned node.
///
/// Call after [`crate::graph::GraphStore::abandon`]: scheduling stops with
/// artifacts preserved, and the visualizer still needs a terminal row for
/// each unfinished step.
pub fn emit_abandoned_finishes(
    sink: &dyn EventSink,
    store: &crate::graph::GraphStore,
    graph: &str,
) {
    let Some((snapshot, _)) = store.get(graph) else {
        return;
    };
    for activation in snapshot.nodes.values() {
        if matches!(activation.state, ActivationState::Abandoned) {
            sink.record(
                mm_agentstream::EventType::PrimitiveNodeFinished,
                "primitive.runtime",
                node_finished_data(
                    graph,
                    &node_str(&activation.node),
                    &activation.primitive.as_string(),
                    NodeFinishedStatus::Abandoned,
                    activation.attempt,
                    None,
                    &[],
                    &mm_primitive_core::UsageRecord::default(),
                    0,
                    &[],
                ),
            );
        }
    }
}

#[must_use]
fn activation_state_str(state: &ActivationState) -> &'static str {
    match state {
        ActivationState::Proposed => "proposed",
        ActivationState::Scheduled => "scheduled",
        ActivationState::Running => "running",
        ActivationState::Done => "done",
        ActivationState::Abandoned => "abandoned",
    }
}

#[must_use]
fn message_kind_str(kind: &MessageKind) -> &'static str {
    match kind {
        MessageKind::Result => "result",
        MessageKind::Requirement => "requirement",
        MessageKind::Context => "context",
        MessageKind::Warning => "warning",
        MessageKind::RevisionRequest => "revision_request",
    }
}

#[must_use]
fn message_kind_channels(kind: &MessageKind) -> serde_json::Value {
    match kind {
        MessageKind::Result => {
            serde_json::json!({"result": true, "requirement": false, "context": false, "warning": false})
        }
        MessageKind::Requirement => {
            serde_json::json!({"result": false, "requirement": true, "context": false, "warning": false})
        }
        MessageKind::Context => {
            serde_json::json!({"result": false, "requirement": false, "context": true, "warning": false})
        }
        MessageKind::Warning => {
            serde_json::json!({"result": false, "requirement": false, "context": false, "warning": true})
        }
        MessageKind::RevisionRequest => {
            serde_json::json!({"result": false, "requirement": true, "context": false, "warning": false})
        }
    }
}
