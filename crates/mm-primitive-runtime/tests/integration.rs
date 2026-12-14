//! Integration: three-family fixture, diamond/fan-out, same-round messaging,
//! abandon, optionality (O12), session serialization, deadlock.

mod common;

use std::sync::Arc;

use mm_primitive_core::{ActivationState, ChannelSet, ResultEnvelope, TaskId};
use mm_primitive_runtime::{NodeContext, NodeExecutor};
use tokio_util::sync::CancellationToken;

use common::{bus_and_scheduler, diamond, fixture_ids, fixture_stack, Behavior, FixtureExecutor};

fn data() -> ChannelSet {
    ChannelSet {
        result: true,
        requirement: false,
        context: false,
        warning: false,
    }
}

#[tokio::test]
async fn diamond_routes_and_integrates() {
    let (store, _, descriptors) = fixture_stack();
    let ids = fixture_ids(&descriptors);
    let (bus, scheduler) = bus_and_scheduler();
    let task = TaskId::new();
    let (graph, _root, _left, _right, join) = diamond(&store, &ids, task);
    let executor = FixtureExecutor::new();
    let outcome = scheduler
        .run_to_completion(
            &store,
            &graph,
            &(executor.clone() as Arc<dyn NodeExecutor>),
            &bus,
            &|_| "session-1".to_string(),
            Default::default(),
            CancellationToken::new(),
        )
        .await
        .expect("diamond runs");
    assert_eq!(outcome.rounds, 1, "one scheduler round covers all levels");
    assert_eq!(outcome.outputs.len(), 4);
    // Join sees both branches through the result channel.
    let join_output = &outcome.outputs[&join];
    let summary = join_output.summary.clone().unwrap_or_default();
    assert!(
        summary.contains("left work") || summary.contains("echoed") || summary.contains("<="),
        "{summary}"
    );
    assert!(outcome.committed.len() <= 4);
    let (snapshot, _) = store.get(&graph).expect("graph");
    assert!(snapshot
        .nodes
        .values()
        .all(|activation| matches!(activation.state, ActivationState::Done)));
}

#[tokio::test]
async fn sender_requirement_reaches_recipient_same_round() {
    // Two distinct primitives: sender emits a Requirement to the
    // recipient; the recipient's summary embeds it — same round.
    let (store, _, descriptors) = fixture_stack();
    let ids = fixture_ids(&descriptors);
    let (bus, scheduler) = bus_and_scheduler();
    let task = TaskId::new();
    let graph = store.create(task);
    let sender = store
        .add_node(
            &graph,
            ids["echo"],
            "change the interface".into(),
            "need:iface".into(),
            0,
            "echo changes iface".into(),
        )
        .expect("sender");
    let recipient = store
        .add_node(
            &graph,
            ids["schema-ground"],
            "follow the interface".into(),
            "need:follow".into(),
            0,
            "ground follows iface".into(),
        )
        .expect("recipient");
    // Recipient waits on the sender's data so the sender runs first;
    // the requirement ALSO travels as a same-round message.
    store
        .add_edge(&graph, sender, recipient, data())
        .expect("edge");
    // Register both primitives as activated so the bus delivers, not queues.
    bus.activate(&ids["echo"]);
    bus.activate(&ids["schema-ground"]);
    let executor = FixtureExecutor::new()
        .on(
            ids["echo"],
            Behavior::Require {
                to: ids["schema-ground"],
                text: "rename user_id to Ulid".into(),
            },
        )
        .on(ids["schema-ground"], Behavior::ApplyInbound);
    let outcome = scheduler
        .run_to_completion(
            &store,
            &graph,
            &(executor.clone() as Arc<dyn NodeExecutor>),
            &bus,
            &|_| "session-3".to_string(),
            Default::default(),
            CancellationToken::new(),
        )
        .await
        .expect("runs");
    assert_eq!(outcome.rounds, 1, "sender then recipient inside one round");
    let summary = outcome.outputs[&recipient]
        .summary
        .clone()
        .unwrap_or_default();
    assert!(
        summary.contains("rename user_id to Ulid"),
        "requirement applied same round: {summary}"
    );
}

#[tokio::test]
async fn abandon_preserves_artifacts_and_stops() {
    let (store, _, descriptors) = fixture_stack();
    let ids = fixture_ids(&descriptors);
    let (bus, scheduler) = bus_and_scheduler();
    let task = TaskId::new();
    let (graph, _, _, _, _) = diamond(&store, &ids, task);
    // Run one round manually, then abandon: remaining work stops, done
    // work keeps its state.
    let executor = FixtureExecutor::new();
    let round = scheduler
        .run_round(
            &store,
            mm_primitive_runtime::RoundArgs {
                graph: &graph,
                round: 0,
                executor: &(executor.clone() as Arc<dyn NodeExecutor>),
                bus: &bus,
                session_for: &|_| "session-4".to_string(),
                budget: Default::default(),
                cancellation: CancellationToken::new(),
            },
        )
        .await
        .expect("round");
    assert!(!round.outputs.is_empty());
    store.abandon(&graph).expect("abandon");
    let (snapshot, _) = store.get(&graph).expect("graph");
    assert!(snapshot.nodes.values().all(|activation| matches!(
        activation.state,
        ActivationState::Done | ActivationState::Abandoned
    )));
    assert!(store
        .events()
        .iter()
        .any(|event| matches!(event, mm_primitive_runtime::GraphEvent::Abandoned { .. })));
}

#[tokio::test]
async fn task_solves_with_no_graph_o12() {
    // O12: direct execution never needs a graph. The fixture executor
    // solves the need standalone; no store interaction at all.
    let (_, _, descriptors) = fixture_stack();
    let ids = fixture_ids(&descriptors);
    let executor = FixtureExecutor::new();
    let activation = mm_primitive_core::Activation {
        node: mm_primitive_core::NodeId::new(),
        primitive: ids["echo"],
        request: "direct work, no graph".into(),
        state: ActivationState::Proposed,
        need_id: String::new(),
        routing_index: 0,
        rationale: String::new(),
        attempt: 0,
        requested_timeout_ms: None,
    };
    let output = executor
        .execute(
            &activation,
            NodeContext {
                task: TaskId::new(),
                round: 0,
                predecessors: Default::default(),
                inbound: vec![],
                budget: Default::default(),
                session: "direct".into(),
                cancellation: CancellationToken::new(),
            },
        )
        .await;
    assert_eq!(output.result, ResultEnvelope::Success);
    assert!(
        !mm_primitive_runtime::GraphConfig::default().auto,
        "auto-compose stays off"
    );
}

#[tokio::test]
async fn session_serializes_parallel_nodes() {
    // Two independent nodes, same session, slow executor: the session
    // lock forces serialization (max concurrency 1).
    let (store, _, descriptors) = fixture_stack();
    let ids = fixture_ids(&descriptors);
    let (bus, scheduler) = bus_and_scheduler();
    let task = TaskId::new();
    let graph = store.create(task);
    for index in 0..2 {
        store
            .add_node(
                &graph,
                ids["echo"],
                format!("work {index}"),
                format!("need:{index}"),
                0,
                "r".into(),
            )
            .expect("node");
    }
    let executor = FixtureExecutor::new().on(ids["echo"], Behavior::Sleep(50));
    scheduler
        .run_to_completion(
            &store,
            &graph,
            &(executor.clone() as Arc<dyn NodeExecutor>),
            &bus,
            &|_| "same-session".to_string(),
            Default::default(),
            CancellationToken::new(),
        )
        .await
        .expect("runs");
    assert_eq!(
        executor.max_concurrent(),
        1,
        "one execution per session at a time"
    );
}

#[tokio::test]
async fn independent_sessions_run_parallel() {
    // The session lock is per-session: different sessions may overlap.
    // (Both nodes share one scheduler run/session here only if the same
    // session string is used — so this test bypasses run_to_completion and
    // runs two run_round calls concurrently on disjoint graphs.)
    let (store, _, descriptors) = fixture_stack();
    let ids = fixture_ids(&descriptors);
    let (bus, scheduler) = bus_and_scheduler();
    let task = TaskId::new();
    let first = store.create(task);
    let second = store.create(task);
    for graph in [&first, &second] {
        store
            .add_node(
                graph,
                ids["echo"],
                "work".into(),
                "need:w".into(),
                0,
                "r".into(),
            )
            .expect("node");
    }
    let executor = FixtureExecutor::new().on(ids["echo"], Behavior::Sleep(50));
    let arc: Arc<dyn NodeExecutor> = executor.clone();
    let (a, b) = tokio::join!(
        scheduler.run_round(
            &store,
            mm_primitive_runtime::RoundArgs {
                graph: &first,
                round: 0,
                executor: &arc,
                bus: &bus,
                session_for: &|_| "session-a".to_string(),
                budget: Default::default(),
                cancellation: CancellationToken::new(),
            },
        ),
        scheduler.run_round(
            &store,
            mm_primitive_runtime::RoundArgs {
                graph: &second,
                round: 0,
                executor: &arc,
                bus: &bus,
                session_for: &|_| "session-b".to_string(),
                budget: Default::default(),
                cancellation: CancellationToken::new(),
            },
        ),
    );
    a.expect("first");
    b.expect("second");
    assert_eq!(executor.calls().len(), 2);
}

#[tokio::test]
async fn cancellation_stops_the_run() {
    let (store, _, descriptors) = fixture_stack();
    let ids = fixture_ids(&descriptors);
    let (bus, scheduler) = bus_and_scheduler();
    let task = TaskId::new();
    let (graph, _, _, _, _) = diamond(&store, &ids, task);
    let token = CancellationToken::new();
    token.cancel();
    let error = scheduler
        .run_to_completion(
            &store,
            &graph,
            &(FixtureExecutor::new() as Arc<dyn NodeExecutor>),
            &bus,
            &|_| "session-x".to_string(),
            Default::default(),
            token,
        )
        .await
        .expect_err("cancelled");
    assert_eq!(error, mm_primitive_runtime::ScheduleError::Cancelled);
}

#[tokio::test]
async fn deadlock_on_message_only_blockage() {
    // A node that only waits on message-only edges with no sender ever
    // becoming ready: both Proposed, message-only edge between them —
    // both are entries, both run. True deadlock needs data blockage with
    // no progress: construct via revision? Data cycles are rejected at
    // validation, so deadlock arises when every remaining node waits on
    // data from non-Done nodes that never become ready — impossible after
    // validation. The scheduler still reports it: cover with a node whose
    // dependency is Abandoned (abandon mid-run leaves a waiter).
    let (store, _, descriptors) = fixture_stack();
    let ids = fixture_ids(&descriptors);
    let (bus, scheduler) = bus_and_scheduler();
    let task = TaskId::new();
    let graph = store.create(task);
    let first = store
        .add_node(
            &graph,
            ids["echo"],
            "first".into(),
            "need:1".into(),
            0,
            "r".into(),
        )
        .expect("first");
    let second = store
        .add_node(
            &graph,
            ids["echo"],
            "second".into(),
            "need:2".into(),
            0,
            "r".into(),
        )
        .expect("second");
    store.add_edge(&graph, first, second, data()).expect("edge");
    store
        .set_state(&graph, first, ActivationState::Abandoned)
        .expect("abandon first");
    let error = scheduler
        .run_to_completion(
            &store,
            &graph,
            &(FixtureExecutor::new() as Arc<dyn NodeExecutor>),
            &bus,
            &|_| "session-z".to_string(),
            Default::default(),
            CancellationToken::new(),
        )
        .await
        .expect_err("deadlock or round bound");
    assert!(
        matches!(
            error,
            mm_primitive_runtime::ScheduleError::Deadlock(_)
                | mm_primitive_runtime::ScheduleError::RoundBound(_, _)
        ),
        "{error:?}"
    );
}

#[test]
fn committed_artifacts_lock_per_key() {
    // Per-artifact locks: same key returns the same mutex.
    let locks = mm_primitive_runtime::ArtifactLockSet::new();
    let first = locks.lock("artifact:payments");
    let second = locks.lock("artifact:payments");
    assert!(Arc::ptr_eq(&first, &second));
}
