//! Phase 2: `primitive.*` rides the existing agentstream pipe.
//!
//! - Same JSONL file, same per-session `seq` ordering as every other event.
//! - Same live broadcast the SSE route tails; same `events(from, limit)`
//!   pages the snapshot route serves.
//! - Reload re-reads identical rows; reconnect from a cursor returns the
//!   suffix with no duplicate `seq`s.
//! - Old projections (`CleanLog`) ignore the new rows.
//! - Snapshots stay bounded by `GraphConfig.max_nodes`.

use std::sync::Arc;

use mm_agentstream::{CleanLog, EventStore, EventType};
use mm_primitive_core::{ChannelSet, InvocationBudget, NodeId, TaskId};
use mm_primitive_runtime::{
    emit_snapshot, EventStoreSink, GraphConfig, GraphStore, NodeExecutor, Scheduler,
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

/// Build a 4-node diamond and return `(graph, task)`.
fn diamond(store: &GraphStore, task: TaskId) -> String {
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
    for (from, to) in [(root, left), (root, right), (left, join), (right, join)] {
        store.add_edge(&graph, from, to, data_channels()).unwrap();
    }
    graph
}

#[tokio::test]
async fn primitive_run_persists_replays_and_streams() {
    let dir = tempfile::tempdir().unwrap();
    let journal = EventStore::new(dir.path()).unwrap();
    journal.ensure_session("s", "u", None).unwrap();
    // Subscribe after the session row: the live tail must carry exactly the
    // run's rows, in order.
    let mut live = journal.subscribe();

    let graphs = GraphStore::new();
    let task = TaskId::new();
    let graph = diamond(&graphs, task);
    let sink = EventStoreSink::new(&journal, "s", Some("t".into()));
    let (snapshot, _) = graphs.get(&graph).unwrap();
    emit_snapshot(&sink, &snapshot);

    let scheduler = Scheduler::new();
    let bus = mm_primitive_messaging::MessageBus::new();
    let executor: Arc<dyn NodeExecutor> = Arc::new(OkExecutor);
    scheduler
        .run_to_completion_with_sink(
            &graphs,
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
    assert_eq!(sink.dropped(), 0, "no telemetry loss on a healthy store");

    // 2.1 — persisted with the same seq ordering as everything else.
    let events = journal.events("s", 1, None).unwrap();
    let types: Vec<EventType> = events.iter().map(|event| event.event_type).collect();
    assert_eq!(
        types,
        vec![
            EventType::SessionStarted,
            EventType::PrimitiveGraphSnapshot,
            EventType::PrimitiveNodeStarted,
            EventType::PrimitiveNodeFinished,
            EventType::PrimitiveNodeStarted,
            EventType::PrimitiveNodeStarted,
            EventType::PrimitiveNodeFinished,
            EventType::PrimitiveNodeFinished,
            EventType::PrimitiveNodeStarted,
            EventType::PrimitiveNodeFinished,
        ]
    );
    let seqs: Vec<u64> = events.iter().map(|event| event.seq).collect();
    assert_eq!(seqs, (1..=10).collect::<Vec<_>>());
    for event in events.iter().skip(1) {
        assert_eq!(
            event.turn_id.as_deref(),
            Some("t"),
            "every primitive row carries its turn"
        );
        assert_eq!(event.session_id, "s");
    }

    // 2.2 — the live broadcast carried the same rows the file holds.
    let mut tailed = Vec::new();
    while let Ok(event) = live.try_recv() {
        tailed.push(event);
    }
    let tailed_types: Vec<EventType> = tailed.iter().map(|event| event.event_type).collect();
    assert_eq!(tailed_types, types[1..], "SSE tail replays the run rows");

    // Reload mid-run state: reopening the dir re-reads identical rows and
    // the next append continues the cursor (backfill rule input).
    drop(journal);
    let reopened = EventStore::new(dir.path()).unwrap();
    let replayed = reopened.events("s", 1, None).unwrap();
    assert_eq!(
        serde_json::to_value(&replayed).unwrap(),
        serde_json::to_value(&events).unwrap(),
        "reload reconstructs the graph + log identically"
    );
    assert_eq!(reopened.last_seq("s").unwrap(), 10);
    let next = reopened
        .append(mm_agentstream::agent_message("s", "t", "done", false))
        .unwrap();
    assert_eq!(next.seq, 11);

    // Reconnect from a cursor: the suffix only, no duplicate seqs.
    let suffix = reopened.events("s", 8, None).unwrap();
    assert_eq!(
        suffix.iter().map(|event| event.seq).collect::<Vec<_>>(),
        vec![8, 9, 10, 11]
    );
    let mut seen = std::collections::HashSet::new();
    for event in reopened.events("s", 1, None).unwrap() {
        assert!(seen.insert(event.seq), "no duplicate seq on re-read");
    }

    // Old readers are unaffected: the clean log skips primitive rows.
    let log = CleanLog::from_events(&replayed, mm_agentstream::projection::CLEAN_LOG_MAX_CHARS);
    assert!(log.is_empty());
}

#[test]
fn snapshot_stays_bounded_by_max_nodes() {
    let graphs = GraphStore::with_config(GraphConfig {
        max_nodes: 2,
        ..GraphConfig::default()
    });
    let task = TaskId::new();
    let primitive = mm_primitive_core::PrimitiveId::new();
    let graph = graphs.create(task);
    for index in 0..2 {
        graphs
            .add_node(
                &graph,
                primitive,
                format!("work {index}"),
                format!("need:{index}"),
                0,
                "covers".into(),
            )
            .unwrap();
    }
    assert!(graphs
        .add_node(
            &graph,
            primitive,
            "third".into(),
            "need:2".into(),
            0,
            "covers".into()
        )
        .is_err());
    let (snapshot, _) = graphs.get(&graph).unwrap();
    let payload = mm_primitive_runtime::graph_snapshot_data(&snapshot);
    assert_eq!(payload["nodes"].as_array().unwrap().len(), 2);
}
