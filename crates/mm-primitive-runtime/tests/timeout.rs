//! Phase 3 model-chosen per-node timeouts (Freehand §4): the model decides
//! the budget, the host enforces only the hard max. The scheduler honors a
//! stored request on re-execution and records a new request from output.

mod common;

use std::sync::Arc;

use common::{Behavior, FixtureExecutor};
use mm_primitive_core::{
    InvocationBudget, PrimitiveId, PrimitiveOutput, ResultEnvelope, TaskId, UsageRecord,
};
use mm_primitive_messaging::MessageBus;
use mm_primitive_runtime::{GraphConfig, GraphStore, NodeContext, Scheduler};
use tokio_util::sync::CancellationToken;

fn store_with_max(node_timeout_ms: u64) -> GraphStore {
    GraphStore::with_config(GraphConfig {
        node_timeout_ms,
        ..GraphConfig::default()
    })
}

fn one_node(store: &GraphStore, graph: &str) -> mm_primitive_core::NodeId {
    store
        .add_node(
            graph,
            PrimitiveId::new(),
            "do the work".into(),
            "need-1".into(),
            0,
            "covers the need".into(),
        )
        .expect("add node")
}

#[test]
fn requested_timeout_clamped_to_host_max() {
    let store = store_with_max(5_000);
    let graph = store.create(TaskId::new());
    let node = one_node(&store, &graph);
    assert_eq!(
        store
            .set_requested_timeout_ms(&graph, node, 1_000_000)
            .unwrap(),
        5_000,
        "host max caps the model request"
    );
    assert_eq!(
        store.set_requested_timeout_ms(&graph, node, 500).unwrap(),
        1_000,
        "requests below the 1s floor clamp up"
    );
    let (snapshot, _) = store.get(&graph).expect("snapshot");
    assert_eq!(snapshot.nodes[&node].requested_timeout_ms, Some(1_000));
}

#[test]
fn requested_timeout_unknown_node_fails_loudly() {
    let store = store_with_max(5_000);
    let graph = store.create(TaskId::new());
    assert!(store
        .set_requested_timeout_ms(&graph, mm_primitive_core::NodeId::new(), 2_000)
        .is_err());
}

#[tokio::test]
async fn scheduler_honors_a_stored_request_on_execution() {
    let store = store_with_max(60_000);
    let graph = store.create(TaskId::new());
    let primitive = PrimitiveId::new();
    // Re-point the node at the sleeping primitive after creation.
    let node = store
        .add_node(
            &graph,
            primitive,
            "slow work".into(),
            "need-1".into(),
            0,
            "covers the need".into(),
        )
        .expect("add node");
    store
        .set_requested_timeout_ms(&graph, node, 1_000)
        .expect("request");
    let executor = FixtureExecutor::new().on(primitive, Behavior::Sleep(1_500));
    let outcome = Scheduler::new()
        .run_to_completion(
            &store,
            &graph,
            &(executor as Arc<dyn mm_primitive_runtime::NodeExecutor>),
            &MessageBus::new(),
            &|_| "session-timeout".to_string(),
            InvocationBudget::default(),
            CancellationToken::new(),
        )
        .await
        .expect("runs");
    let output = &outcome.outputs[&node];
    assert_eq!(output.result, ResultEnvelope::Inconclusive);
    assert!(
        output
            .summary
            .as_deref()
            .unwrap_or_default()
            .contains("node timeout"),
        "requested 1s budget times out the 1.5s sleep: {:?}",
        output.summary
    );
}

/// Executor that returns a model-chosen timeout in its output.
#[derive(Debug)]
struct RequestingExecutor {
    requested_ms: u64,
}

#[async_trait::async_trait]
impl mm_primitive_runtime::NodeExecutor for RequestingExecutor {
    async fn execute(
        &self,
        activation: &mm_primitive_core::Activation,
        _ctx: NodeContext,
    ) -> PrimitiveOutput {
        PrimitiveOutput {
            result: ResultEnvelope::Success,
            summary: Some("done".into()),
            messages: vec![],
            artifacts: vec![],
            evidence: vec![],
            usage: UsageRecord::default(),
            session: None,
            producer: activation.primitive,
            evidence_records: vec![],
            requested_timeout_ms: Some(self.requested_ms),
        }
    }
}

#[tokio::test]
async fn scheduler_records_output_requested_timeout_clamped() {
    let store = store_with_max(5_000);
    let graph = store.create(TaskId::new());
    let node = one_node(&store, &graph);
    let executor: Arc<dyn mm_primitive_runtime::NodeExecutor> = Arc::new(RequestingExecutor {
        requested_ms: 999_999,
    });
    Scheduler::new()
        .run_to_completion(
            &store,
            &graph,
            &executor,
            &MessageBus::new(),
            &|_| "session-timeout".to_string(),
            InvocationBudget::default(),
            CancellationToken::new(),
        )
        .await
        .expect("runs");
    let (snapshot, _) = store.get(&graph).expect("snapshot");
    assert_eq!(
        snapshot.nodes[&node].requested_timeout_ms,
        Some(5_000),
        "output request stored, clamped to the host max"
    );
}
