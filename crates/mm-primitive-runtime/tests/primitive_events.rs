//! Phase 1 acceptance: `primitive.*` emission order over a diamond graph.
//!
//! Asserts the plan's contract: `snapshot → started(A) → finished(A) →
//! started(B),started(C) → finished(B),finished(C) → started(D) →
//! finished(D)` with matching node ids, post-bump attempts, same-row
//! pairing keys, plus retry/timeout/abandon/revision coverage.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use mm_agentstream::EventType;
use mm_primitive_core::{ChannelSet, InvocationBudget, NodeId, TaskId};
use mm_primitive_runtime::{
    emit_abandoned_finishes, emit_snapshot, events as runtime_events, GraphStore, NodeExecutor,
    NodeFinishedStatus, Scheduler, VecSink,
};
use tokio_util::sync::CancellationToken;

fn data_channels() -> ChannelSet {
    ChannelSet {
        result: true,
        requirement: false,
        context: false,
        warning: false,
    }
}

struct OkExecutor;

#[async_trait::async_trait]
impl NodeExecutor for OkExecutor {
    async fn execute(
        &self,
        activation: &mm_primitive_core::Activation,
        _ctx: mm_primitive_runtime::NodeContext,
    ) -> mm_primitive_core::PrimitiveOutput {
        mm_primitive_core::PrimitiveOutput {
            result: mm_primitive_core::ResultEnvelope::Success,
            summary: Some(format!("did {}", activation.request)),
            messages: vec![],
            artifacts: vec![],
            evidence: vec![],
            usage: mm_primitive_core::UsageRecord::default(),
            session: None,
            producer: activation.primitive,
            evidence_records: vec![],
            requested_timeout_ms: None,
        }
    }
}

fn session_for(_: NodeId) -> String {
    "s1".to_string()
}

fn node_str(node: &NodeId) -> String {
    node.0.to_string().to_ascii_lowercase()
}

#[tokio::test]
async fn diamond_emits_snapshot_started_finished_in_order() {
    let store = GraphStore::new();
    let task = TaskId::new();
    let primitive = mm_primitive_core::PrimitiveId::new();
    let graph = store.create(task);
    let root = store
        .add_node(
            &graph,
            primitive,
            "root work".into(),
            "need:root".into(),
            0,
            "echo covers root".into(),
        )
        .unwrap();
    let left = store
        .add_node(
            &graph,
            primitive,
            "left work".into(),
            "need:left".into(),
            0,
            "echo covers left".into(),
        )
        .unwrap();
    let right = store
        .add_node(
            &graph,
            primitive,
            "right work".into(),
            "need:right".into(),
            0,
            "echo covers right".into(),
        )
        .unwrap();
    let join = store
        .add_node(
            &graph,
            primitive,
            "join work".into(),
            "need:join".into(),
            0,
            "echo covers join".into(),
        )
        .unwrap();
    store.add_edge(&graph, root, left, data_channels()).unwrap();
    store
        .add_edge(&graph, root, right, data_channels())
        .unwrap();
    store.add_edge(&graph, left, join, data_channels()).unwrap();
    store
        .add_edge(&graph, right, join, data_channels())
        .unwrap();

    let sink = VecSink::new();
    let (snapshot, _) = store.get(&graph).unwrap();
    emit_snapshot(&sink, &snapshot);

    let scheduler = Scheduler::new();
    let bus = mm_primitive_messaging::MessageBus::new();
    let executor: Arc<dyn NodeExecutor> = Arc::new(OkExecutor);
    scheduler
        .run_to_completion_with_sink(
            &store,
            &graph,
            &executor,
            &bus,
            &session_for,
            InvocationBudget::default(),
            CancellationToken::new(),
            &sink,
        )
        .await
        .expect("run");

    let records = sink.records();
    assert!(!records.is_empty());
    // First event is the snapshot.
    assert_eq!(records[0].0, EventType::PrimitiveGraphSnapshot);
    let rest: Vec<_> = records[1..].to_vec();
    // 4 nodes x (started + finished) = 8 events.
    assert_eq!(
        rest.len(),
        8,
        "expected 8 started/finished events, got {rest:?}"
    );
    let wire: Vec<&str> = rest.iter().map(|(t, _, _)| t.as_str()).collect();
    assert_eq!(
        wire,
        vec![
            "primitive.node_started",
            "primitive.node_finished",
            "primitive.node_started",
            "primitive.node_started",
            "primitive.node_finished",
            "primitive.node_finished",
            "primitive.node_started",
            "primitive.node_finished",
        ]
    );
    // Pairing: every finished references the same node id as its start,
    // attempts match post-bump (>= 1), finish status is done.
    let mut started: HashMap<String, u32> = HashMap::new();
    let mut finished: HashSet<String> = HashSet::new();
    for (event_type, _, data) in &rest {
        let node = data["node"].as_str().unwrap().to_string();
        let attempt = data["attempt"].as_u64().unwrap() as u32;
        match *event_type {
            EventType::PrimitiveNodeStarted => {
                assert!(attempt >= 1, "node_started carries post-bump attempt");
                assert!(
                    !data["request"].as_str().unwrap().is_empty(),
                    "request text travels on started"
                );
                started.insert(node, attempt);
            }
            EventType::PrimitiveNodeFinished => {
                let start_attempt = started
                    .get(&node)
                    .unwrap_or_else(|| panic!("finished without start for {node}"));
                assert_eq!(
                    &attempt, start_attempt,
                    "same-row pairing: finished echoes start attempt for {node}"
                );
                assert_eq!(data["status"], "done");
                finished.insert(node);
            }
            other => panic!("unexpected event {other:?}"),
        }
    }
    assert_eq!(finished.len(), 4);
    assert!(finished.contains(&node_str(&root)));
    assert!(finished.contains(&node_str(&join)));
    // Root finishes before join starts (dependency order).
    let pos = |node: &str, kind: EventType| {
        rest.iter()
            .position(|(t, _, d)| *t == kind && d["node"] == node)
            .unwrap()
    };
    assert!(
        pos(&node_str(&root), EventType::PrimitiveNodeFinished)
            < pos(&node_str(&join), EventType::PrimitiveNodeStarted)
    );
}

#[tokio::test]
async fn timeout_maps_to_timeout_status_and_failure_to_failed() {
    use mm_primitive_core::{PrimitiveOutput, ResultEnvelope};
    struct Mixed;
    #[async_trait::async_trait]
    impl NodeExecutor for Mixed {
        async fn execute(
            &self,
            activation: &mm_primitive_core::Activation,
            _ctx: mm_primitive_runtime::NodeContext,
        ) -> PrimitiveOutput {
            if activation.request == "slow" {
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                PrimitiveOutput {
                    result: ResultEnvelope::Success,
                    summary: Some("slow".into()),
                    messages: vec![],
                    artifacts: vec![],
                    evidence: vec![],
                    usage: Default::default(),
                    session: None,
                    producer: activation.primitive,
                    evidence_records: vec![],
                    requested_timeout_ms: None,
                }
            } else {
                PrimitiveOutput {
                    result: ResultEnvelope::Failed,
                    summary: Some("bad".into()),
                    messages: vec![],
                    artifacts: vec![],
                    evidence: vec![],
                    usage: Default::default(),
                    session: None,
                    producer: activation.primitive,
                    evidence_records: vec![],
                    requested_timeout_ms: None,
                }
            }
        }
    }
    let store = mm_primitive_runtime::GraphStore::with_config(mm_primitive_runtime::GraphConfig {
        node_timeout_ms: 20,
        max_parallel: 1,
        ..Default::default()
    });
    let task = TaskId::new();
    let primitive = mm_primitive_core::PrimitiveId::new();
    let graph = store.create(task);
    let slow = store
        .add_node(
            &graph,
            primitive,
            "slow".into(),
            "need:slow".into(),
            0,
            "covers slow".into(),
        )
        .unwrap();
    let bad = store
        .add_node(
            &graph,
            primitive,
            "bad".into(),
            "need:bad".into(),
            0,
            "covers bad".into(),
        )
        .unwrap();
    let sink = VecSink::new();
    let scheduler = Scheduler::new();
    let bus = mm_primitive_messaging::MessageBus::new();
    let executor: Arc<dyn NodeExecutor> = Arc::new(Mixed);
    scheduler
        .run_to_completion_with_sink(
            &store,
            &graph,
            &executor,
            &bus,
            &session_for,
            InvocationBudget::default(),
            CancellationToken::new(),
            &sink,
        )
        .await
        .expect("run");
    let mut statuses: HashMap<String, String> = HashMap::new();
    for (t, _, d) in sink.records() {
        if t == EventType::PrimitiveNodeFinished {
            statuses.insert(
                d["node"].as_str().unwrap().to_string(),
                d["status"].as_str().unwrap().to_string(),
            );
        }
    }
    assert_eq!(statuses[&node_str(&slow)], "timeout");
    assert_eq!(statuses[&node_str(&bad)], "failed");
    // Wire helpers stay consistent.
    assert_eq!(NodeFinishedStatus::Timeout.as_str(), "timeout");
}

#[test]
fn abandon_emits_terminal_rows_and_revision_emits_implicated() {
    let store = GraphStore::new();
    let task = TaskId::new();
    let primitive = mm_primitive_core::PrimitiveId::new();
    let graph = store.create(task);
    let a = store
        .add_node(
            &graph,
            primitive,
            "a".into(),
            "need:a".into(),
            0,
            "covers a".into(),
        )
        .unwrap();
    let _b = store
        .add_node(
            &graph,
            primitive,
            "b".into(),
            "need:b".into(),
            0,
            "covers b".into(),
        )
        .unwrap();
    store.abandon(&graph).unwrap();
    let sink = VecSink::new();
    emit_abandoned_finishes(&sink, &store, &graph);
    let finished: Vec<_> = sink
        .records()
        .into_iter()
        .filter(|(t, _, _)| *t == EventType::PrimitiveNodeFinished)
        .collect();
    assert_eq!(finished.len(), 2);
    for (_, _, data) in &finished {
        assert_eq!(data["status"], "abandoned");
        assert_eq!(data["graph"], graph);
    }

    // Revision emission: reactivate one node, check implicated + round.
    let store2 = GraphStore::new();
    let graph2 = store2.create(task);
    let n = store2
        .add_node(
            &graph2,
            primitive,
            "work".into(),
            "need:w".into(),
            0,
            "covers w".into(),
        )
        .unwrap();
    let _ = (a, n);
    let manager = mm_primitive_runtime::RevisionManager::new(3);
    let sink2 = VecSink::new();
    let guidance = vec![mm_primitive_core::RevisionGuidance {
        action: "Reactivate".into(),
        targets: vec![primitive.as_string()],
        rationale: "retry it".into(),
    }];
    let ledger = manager
        .apply_with_sink(&store2, &graph2, task, &guidance, &sink2)
        .expect("revision");
    assert_eq!(ledger.revision_round, 1);
    let names = sink2.wire_names();
    assert!(names.contains(&"primitive.revision"));
    let (_, _, data) = sink2
        .records()
        .into_iter()
        .find(|(t, _, _)| *t == EventType::PrimitiveRevision)
        .unwrap();
    assert_eq!(data["round"], 1);
    assert!(data["implicated"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v == &node_str(&n)));
}

#[test]
fn primitive_event_payload_builders_carry_stable_keys() {
    let data =
        runtime_events::node_started_data("g", "n", "p", None, "do the thing", "need:1", "why", 1);
    assert_eq!(data["graph"], "g");
    assert_eq!(data["node"], "n");
    assert_eq!(data["request"], "do the thing");
    let fin = runtime_events::node_finished_data(
        "g",
        "n",
        "p",
        NodeFinishedStatus::Done,
        1,
        Some("ok"),
        &[],
        &Default::default(),
        12,
        &[],
    );
    assert_eq!(fin["status"], "done");
    assert_eq!(fin["primitive"], "p");
    assert_eq!(
        fin["node"], data["node"],
        "started/finished share node key for in-place row update"
    );
}

/// Phase 3 payload audit: snapshots and finished rows carry ids, text, and
/// counts only — never resource bytes, blobs, or credentials.
#[test]
fn primitive_payloads_carry_no_resource_bytes_or_secrets() {
    let store = GraphStore::new();
    let graph = store.create(TaskId::new());
    let primitive = mm_primitive_core::PrimitiveId::new();
    store
        .add_node(
            &graph,
            primitive,
            "do the thing".into(),
            "need:1".into(),
            0,
            "covers it".into(),
        )
        .unwrap();
    let (snapshot, _) = store.get(&graph).unwrap();
    let payload = runtime_events::graph_snapshot_data(&snapshot);
    let serialized = payload.to_string().to_ascii_lowercase();
    for forbidden in ["resource", "blob", "bytes", "secret", "token", "key"] {
        assert!(
            !serialized.contains(forbidden),
            "snapshot payload leaks `{forbidden}`: {serialized}"
        );
    }
    let nodes = payload["nodes"].as_array().unwrap();
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["primitive"], primitive.as_string());
    assert_eq!(nodes[0]["request"], "do the thing");

    let fin = runtime_events::node_finished_data(
        &graph,
        "n",
        &primitive.as_string(),
        NodeFinishedStatus::Done,
        1,
        Some("ok"),
        &["ev1".to_owned()],
        &Default::default(),
        12,
        &[],
    );
    let serialized = fin.to_string().to_ascii_lowercase();
    for forbidden in ["resource", "blob", "bytes", "secret", "api_key", "apikey"] {
        assert!(
            !serialized.contains(forbidden),
            "finished payload leaks `{forbidden}`: {serialized}"
        );
    }
    assert_eq!(fin["primitive"], primitive.as_string());
    for key in [
        "modelCalls",
        "inputTokens",
        "outputTokens",
        "costMicros",
        "wallMs",
        "executions",
    ] {
        assert!(
            fin["usage"][key].is_number(),
            "usage carries `{key}` for the per-turn rollup"
        );
    }
}

#[test]
fn primitive_types_are_persisted_and_round_trip() {
    for t in [
        EventType::PrimitiveGraphSnapshot,
        EventType::PrimitiveNodeStarted,
        EventType::PrimitiveNodeFinished,
        EventType::PrimitiveEdgeTraffic,
        EventType::PrimitiveRevision,
    ] {
        assert!(
            t.is_persisted(),
            "{t:?} must persist (only llm.delta is live-only)"
        );
        assert_eq!(EventType::parse(t.as_str()), Some(t));
    }
    // Constructors pin the envelope type/source.
    let e = mm_agentstream::primitive_node_started(
        "s",
        Some("t".into()),
        serde_json::json!({"graph": "g"}),
    );
    assert_eq!(e.event_type, EventType::PrimitiveNodeStarted);
    let e = mm_agentstream::primitive_graph_snapshot("s", None, serde_json::json!({}));
    assert_eq!(e.event_type, EventType::PrimitiveGraphSnapshot);
    let e = mm_agentstream::primitive_node_finished("s", None, serde_json::json!({}));
    assert_eq!(e.event_type, EventType::PrimitiveNodeFinished);
    let e = mm_agentstream::primitive_edge_traffic("s", None, serde_json::json!({}));
    assert_eq!(e.event_type, EventType::PrimitiveEdgeTraffic);
    let e = mm_agentstream::primitive_revision("s", None, serde_json::json!({}));
    assert_eq!(e.event_type, EventType::PrimitiveRevision);
}
