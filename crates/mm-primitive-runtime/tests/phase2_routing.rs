//! Phase 2 routing regressions: self-send fold-in, node-keyed drains,
//! stale-mail backstop, dead letters, revision fidelity + dense attempts.
//!
//! Gates from `design/primitive/heelo_output_visibility_fix_plan.md`:
//! `self_send`, `same_primitive_two_nodes`, `delayed_delivery`,
//! `revision_fidelity`. (`drop_visibility` lives in `mm-serve`,
//! `context_identity` in `mm-serve`, `traffic_without_edge` in the
//! frontend suite.)

mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use mm_agentstream::EventType;
use mm_primitive_core::{
    ChannelSet, MessageId, MessageKind, MessagePayload, NodeId, PrimitiveId, PrimitiveMessage,
    PrimitiveOutput, ResultEnvelope, RevisionGuidance, TaskId, UsageRecord,
};
use mm_primitive_runtime::{
    split_revision_notes, NodeContext, NodeExecutor, RevisionManager, Scheduler, VecSink,
};
use tokio_util::sync::CancellationToken;

use common::{fixture_ids, fixture_stack};

fn data() -> ChannelSet {
    ChannelSet {
        result: true,
        requirement: false,
        context: false,
        warning: false,
    }
}

fn session_for(_: NodeId) -> String {
    "s1".to_string()
}

/// Fixture executor with per-node send/recording behavior.
#[derive(Debug, Default)]
struct Phase2Executor {
    /// Node -> (recipient primitive, text) to emit on execution.
    sends: Mutex<HashMap<NodeId, (PrimitiveId, String)>>,
    /// Node -> inbound payload texts observed.
    seen_inbound: Mutex<HashMap<NodeId, Vec<String>>>,
}

impl Phase2Executor {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn on_send(self: &Arc<Self>, node: NodeId, to: PrimitiveId, text: &str) -> Arc<Self> {
        self.sends
            .lock()
            .expect("lock")
            .insert(node, (to, text.into()));
        Arc::clone(self)
    }

    fn inbound_for(&self, node: &NodeId) -> Vec<String> {
        self.seen_inbound
            .lock()
            .expect("lock")
            .get(node)
            .cloned()
            .unwrap_or_default()
    }
}

fn output_for(producer: PrimitiveId, summary: &str) -> PrimitiveOutput {
    PrimitiveOutput {
        result: ResultEnvelope::Success,
        summary: Some(summary.into()),
        messages: vec![],
        artifacts: vec![],
        evidence: vec![],
        usage: UsageRecord::default(),
        session: None,
        producer,
        evidence_records: vec![],
        requested_timeout_ms: None,
    }
}

#[async_trait::async_trait]
impl NodeExecutor for Phase2Executor {
    async fn execute(
        &self,
        activation: &mm_primitive_core::Activation,
        ctx: NodeContext,
    ) -> PrimitiveOutput {
        let inbound: Vec<String> = ctx
            .inbound
            .iter()
            .filter_map(|message| match &message.payload {
                MessagePayload::Text(text) => Some(text.clone()),
                _ => None,
            })
            .collect();
        self.seen_inbound
            .lock()
            .expect("lock")
            .insert(activation.node, inbound);
        let mut output = output_for(activation.primitive, "consumed");
        if let Some((to, text)) = self.sends.lock().expect("lock").get(&activation.node) {
            output.messages.push(PrimitiveMessage {
                id: MessageId::new(),
                task_id: ctx.task,
                round: ctx.round,
                from: activation.primitive,
                to: *to,
                kind: MessageKind::Result,
                payload: MessagePayload::Text(text.clone()),
                correlation: Some(activation.node),
            });
        }
        output
    }
}

fn guidance(action: &str, targets: Vec<String>, rationale: &str) -> RevisionGuidance {
    RevisionGuidance {
        action: action.into(),
        targets,
        rationale: rationale.into(),
    }
}

/// Phase 2 `self_send`: a result to the sender's own primitive folds into
/// its own judged artifact — no bus queueing, no traffic edge, and the
/// payload stays visible on the node's own finish row.
#[tokio::test]
async fn self_send_folds_into_own_artifact() {
    let (store, _, descriptors) = fixture_stack();
    let ids = fixture_ids(&descriptors);
    let task = TaskId::new();
    let graph = store.create(task);
    let node = store
        .add_node(
            &graph,
            ids["echo"],
            "work".into(),
            "need:w".into(),
            0,
            "echo covers w".into(),
        )
        .expect("node");
    let executor = Phase2Executor::new().on_send(node, ids["echo"], "self-note");
    let bus = mm_primitive_messaging::MessageBus::new();
    let scheduler = Scheduler::new();
    let sink = VecSink::new();
    let outcome = scheduler
        .run_round_with_sink(
            &store,
            mm_primitive_runtime::RoundArgs {
                graph: &graph,
                round: 0,
                executor: &(Arc::clone(&executor) as Arc<dyn NodeExecutor>),
                bus: &bus,
                session_for: &session_for,
                budget: Default::default(),
                cancellation: CancellationToken::new(),
            },
            &sink,
        )
        .await
        .expect("round");
    assert_eq!(outcome.messages_sent, 0, "self-send never routes");
    assert_eq!(outcome.dead_letters, 0, "self-send is not a dead letter");
    assert!(
        !sink.wire_names().contains(&"primitive.edge_traffic"),
        "no from == to traffic row"
    );
    let output = &outcome.outputs[&node];
    assert_eq!(output.messages.len(), 1, "payload stays in own artifact");
    assert_eq!(
        output.messages[0].payload,
        MessagePayload::Text("self-note".into())
    );
    assert_eq!(bus.pending_count(&ids["echo"]), 0, "self-mail never queued");
}

/// Phase 2 `same_primitive_two_nodes`: two nodes sharing one primitive in
/// one round each drain only their own correlated mail.
#[tokio::test]
async fn same_primitive_two_nodes_drain_only_own_mail() {
    let (store, _, descriptors) = fixture_stack();
    let ids = fixture_ids(&descriptors);
    let task = TaskId::new();
    let graph = store.create(task);
    // S1 -> N1, S2 -> N2. N1/N2 share `echo`; S1/S2 share `schema-ground`.
    let s1 = store
        .add_node(
            &graph,
            ids["schema-ground"],
            "s1".into(),
            "need:s1".into(),
            0,
            "g".into(),
        )
        .expect("s1");
    let s2 = store
        .add_node(
            &graph,
            ids["schema-ground"],
            "s2".into(),
            "need:s2".into(),
            0,
            "g".into(),
        )
        .expect("s2");
    let n1 = store
        .add_node(
            &graph,
            ids["echo"],
            "n1".into(),
            "need:n1".into(),
            0,
            "e".into(),
        )
        .expect("n1");
    let n2 = store
        .add_node(
            &graph,
            ids["echo"],
            "n2".into(),
            "need:n2".into(),
            0,
            "e".into(),
        )
        .expect("n2");
    store.add_edge(&graph, s1, n1, data()).expect("edge");
    store.add_edge(&graph, s2, n2, data()).expect("edge");
    let executor = Phase2Executor::new()
        .on_send(s1, ids["echo"], "mail-one")
        .on_send(s2, ids["echo"], "mail-two");
    let bus = mm_primitive_messaging::MessageBus::new();
    let scheduler = Scheduler::new();
    let sink = VecSink::new();
    scheduler
        .run_to_completion_with_sink(
            &store,
            &graph,
            &(Arc::clone(&executor) as Arc<dyn NodeExecutor>),
            &bus,
            &session_for,
            Default::default(),
            CancellationToken::new(),
            &sink,
        )
        .await
        .expect("run");
    assert_eq!(executor.inbound_for(&n1), vec!["mail-one".to_string()]);
    assert_eq!(executor.inbound_for(&n2), vec!["mail-two".to_string()]);
    // Traffic is node-to-node, one row per delivery, no cross rows.
    let traffic: Vec<_> = sink
        .records()
        .into_iter()
        .filter(|(t, _, _)| *t == EventType::PrimitiveEdgeTraffic)
        .collect();
    assert_eq!(traffic.len(), 2, "{traffic:?}");
}

/// Phase 2 `delayed_delivery`: mail to an unscheduled primitive is never
/// redelivered as another node's inbound, and mail to a primitive with no
/// node in the graph is a counted dead letter at send time.
#[tokio::test]
async fn delayed_delivery_never_misattributes_stray_mail() {
    let (store, _, descriptors) = fixture_stack();
    let ids = fixture_ids(&descriptors);
    let task = TaskId::new();
    let graph = store.create(task);
    let node = store
        .add_node(
            &graph,
            ids["echo"],
            "work".into(),
            "need:w".into(),
            0,
            "e".into(),
        )
        .expect("node");
    let ghost_primitive = PrimitiveId::new();
    let ghost_sender = NodeId::new();
    // Stray legacy mail for `echo`, correlated to a sender with no edge
    // into the node; plus the executor emits to a primitive with no node.
    let executor = Phase2Executor::new().on_send(node, ghost_primitive, "mail to nowhere");
    let bus = mm_primitive_messaging::MessageBus::new();
    bus.send(PrimitiveMessage {
        id: MessageId::new(),
        task_id: task,
        round: 0,
        from: ids["schema-ground"],
        to: ids["echo"],
        kind: MessageKind::Requirement,
        payload: MessagePayload::Text("stray".into()),
        correlation: Some(ghost_sender),
    })
    .expect("seed stray");
    let scheduler = Scheduler::new();
    let sink = VecSink::new();
    let outcome = scheduler
        .run_round_with_sink(
            &store,
            mm_primitive_runtime::RoundArgs {
                graph: &graph,
                round: 0,
                executor: &(Arc::clone(&executor) as Arc<dyn NodeExecutor>),
                bus: &bus,
                session_for: &session_for,
                budget: Default::default(),
                cancellation: CancellationToken::new(),
            },
            &sink,
        )
        .await
        .expect("round");
    assert_eq!(outcome.dead_letters, 1, "mail to nowhere is dead-lettered");
    assert_eq!(outcome.messages_sent, 0);
    assert!(
        executor.inbound_for(&node).is_empty(),
        "stray mail never becomes own inbound: {:?}",
        executor.inbound_for(&node)
    );
    assert_eq!(
        bus.pending_count(&ids["echo"]),
        1,
        "stray mail stays visibly queued, not vanished nor misdelivered"
    );
}

/// Phase 2 `revision_fidelity`: the base request stays recoverable, a
/// re-emitted Replan is a no-op (no new round), and attempts stay dense
/// across revision + re-execution (1 → 2, never 1 → 3).
#[tokio::test]
async fn revision_fidelity_dense_attempts_and_recoverable_base() {
    let (base, notes) = split_revision_notes("do X [revise: fix Y] [revise: fix Z]");
    assert_eq!(base, "do X");
    assert_eq!(notes, vec!["fix Y]", "fix Z]"]);
    let (plain, none) = split_revision_notes("do X");
    assert_eq!((plain, none.len()), ("do X", 0));

    let (store, _, descriptors) = fixture_stack();
    let ids = fixture_ids(&descriptors);
    let task = TaskId::new();
    let graph = store.create(task);
    let node = store
        .add_node(
            &graph,
            ids["echo"],
            "do X".into(),
            "need:w".into(),
            0,
            "e".into(),
        )
        .expect("node");
    let manager = RevisionManager::new(3);
    let item = || guidance("Replan", vec![ids["echo"].as_string()], "fix Y");
    let first = manager
        .apply(&store, &graph, task, std::slice::from_ref(&item()))
        .expect("replan");
    assert_eq!(first.revision_round, 1);
    let (snapshot, _) = store.get(&graph).expect("graph");
    let request = snapshot.nodes[&node].request.clone();
    let (recovered, recorded) = split_revision_notes(&request);
    assert_eq!(recovered, "do X");
    assert_eq!(recorded.len(), 1);
    // Re-emitting the same guidance is a no-op: same round, Preserved.
    let second = manager
        .apply(&store, &graph, task, std::slice::from_ref(&item()))
        .expect("duplicate replan");
    assert_eq!(second.revision_round, 1, "no new revision id for a no-op");
    assert!(
        second.nodes.iter().all(|(_, d)| matches!(
            d,
            mm_primitive_runtime::revision::NodeDisposition::Preserved
        )),
        "{second:?}"
    );
    let (snapshot, _) = store.get(&graph).expect("graph");
    assert_eq!(snapshot.nodes[&node].request, request, "no duplicate entry");

    // Dense attempts: execute (1), Reactivate (still 1), re-execute (2).
    let executor = Phase2Executor::new();
    let bus = mm_primitive_messaging::MessageBus::new();
    let scheduler = Scheduler::new();
    let sink = VecSink::new();
    scheduler
        .run_round_with_sink(
            &store,
            mm_primitive_runtime::RoundArgs {
                graph: &graph,
                round: 0,
                executor: &(Arc::clone(&executor) as Arc<dyn NodeExecutor>),
                bus: &bus,
                session_for: &session_for,
                budget: Default::default(),
                cancellation: CancellationToken::new(),
            },
            &sink,
        )
        .await
        .expect("first run");
    manager
        .apply(
            &store,
            &graph,
            task,
            &[guidance(
                "Reactivate",
                vec![ids["echo"].as_string()],
                "retry with fix Y",
            )],
        )
        .expect("reactivate");
    let (snapshot, _) = store.get(&graph).expect("graph");
    assert_eq!(snapshot.nodes[&node].attempt, 1, "plan/edit never bumps");
    scheduler
        .run_round_with_sink(
            &store,
            mm_primitive_runtime::RoundArgs {
                graph: &graph,
                round: 1,
                executor: &(Arc::clone(&executor) as Arc<dyn NodeExecutor>),
                bus: &bus,
                session_for: &session_for,
                budget: Default::default(),
                cancellation: CancellationToken::new(),
            },
            &sink,
        )
        .await
        .expect("re-run");
    let attempts: Vec<u32> = sink
        .records()
        .into_iter()
        .filter(|(t, _, _)| *t == EventType::PrimitiveNodeStarted)
        .map(|(_, _, data)| data["attempt"].as_u64().unwrap() as u32)
        .collect();
    assert_eq!(attempts, vec![1, 2], "dense, no skipped numbers");
}
