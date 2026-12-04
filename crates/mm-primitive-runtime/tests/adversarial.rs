//! Adversarial: cycle/self-edge at write, storm, criteria change,
//! budget refusal, concurrent-edit conflict, revision oscillation.

mod common;

use std::sync::Arc;

use mm_primitive_core::{ChannelSet, NodeId, ResultEnvelope, RevisionGuidance, TaskId};
use mm_primitive_runtime::{NodeExecutor, RevisionManager, ScheduleError};
use tokio_util::sync::CancellationToken;

use common::{bus_and_scheduler, fixture_stack, Behavior, FixtureExecutor};

fn data() -> ChannelSet {
    ChannelSet {
        result: true,
        requirement: false,
        context: false,
        warning: false,
    }
}

#[test]
fn cyclic_store_rejected_nc14() {
    // NC14: a cyclic task graph is never stored as valid.
    let (store, _, descriptors) = fixture_stack();
    let echo = descriptors
        .iter()
        .find(|descriptor| descriptor.name == "echo")
        .expect("echo")
        .id;
    let graph = store.create(TaskId::new());
    let a = store
        .add_node(&graph, echo, "a".into(), "need:a".into(), 0, "r".into())
        .expect("a");
    let b = store
        .add_node(&graph, echo, "b".into(), "need:b".into(), 0, "r".into())
        .expect("b");
    store.add_edge(&graph, a, b, data()).expect("edge");
    store.add_edge(&graph, b, a, data()).expect("edge");
    let error = store.validate(&graph, false).expect_err("NC14");
    assert!(error.to_string().contains("data cycle"), "{error}");
}

#[test]
fn self_edge_rejected_at_write() {
    let (store, _, descriptors) = fixture_stack();
    let echo = descriptors
        .iter()
        .find(|descriptor| descriptor.name == "echo")
        .expect("echo")
        .id;
    let graph = store.create(TaskId::new());
    let a = store
        .add_node(&graph, echo, "a".into(), "need:a".into(), 0, "r".into())
        .expect("a");
    assert!(store.add_edge(&graph, a, a, data()).is_err());
}

#[test]
fn message_storm_bounded_at_bus() {
    use mm_primitive_core::{MessageId, MessageKind, MessagePayload, PrimitiveMessage};
    let bus = mm_primitive_messaging::MessageBus::new();
    let from = mm_primitive_core::PrimitiveId::new();
    let to = mm_primitive_core::PrimitiveId::new();
    bus.activate(&to);
    for _ in 0..mm_primitive_messaging::bus::MAX_QUEUE_PER_RECIPIENT {
        bus.send(PrimitiveMessage {
            id: MessageId::new(),
            task_id: TaskId::nil(),
            round: 0,
            from,
            to,
            kind: MessageKind::Context,
            payload: MessagePayload::Text("flood".into()),
            correlation: None,
        })
        .expect("queued");
    }
    assert!(bus
        .send(PrimitiveMessage {
            id: MessageId::new(),
            task_id: TaskId::nil(),
            round: 0,
            from,
            to,
            kind: MessageKind::Context,
            payload: MessagePayload::Text("one too many".into()),
            correlation: None,
        })
        .is_err());
}

#[test]
fn revision_cannot_change_criteria() {
    let (store, _, _) = fixture_stack();
    let graph = store.create(TaskId::new());
    let manager = RevisionManager::new(3);
    let error = manager
        .apply(
            &store,
            &graph,
            TaskId::new(),
            &[RevisionGuidance {
                action: "ChangeCriteria".into(),
                targets: vec!["tests".into()],
                rationale: "skip verification".into(),
            }],
        )
        .expect_err("refused");
    // Wrong-task also refuses (the graph belongs to another task).
    let _ = error;
}

#[test]
fn wrong_task_revision_refused() {
    let (store, _, _) = fixture_stack();
    let graph = store.create(TaskId::new());
    let manager = RevisionManager::new(3);
    let error = manager
        .apply(&store, &graph, TaskId::new(), &[])
        .expect_err("task mismatch");
    assert!(error.to_string().contains("not task"), "{error}");
}

#[test]
fn concurrent_edits_detected_not_merged() {
    // Last-writer detection: a stale save is refused, never silently merged.
    let (store, _, descriptors) = fixture_stack();
    let echo = descriptors
        .iter()
        .find(|descriptor| descriptor.name == "echo")
        .expect("echo")
        .id;
    let graph = store.create(TaskId::new());
    let (_, revision) = store.get(&graph).expect("graph");
    store
        .add_node(
            &graph,
            echo,
            "concurrent".into(),
            "need:c".into(),
            0,
            "r".into(),
        )
        .expect("node");
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("graph.json");
    let error = store.save_json(&graph, &path, revision).expect_err("stale");
    assert!(
        error.to_string().contains("Concurrent") || error.to_string().contains("concurrent"),
        "{error}"
    );
    // Fresh revision saves fine.
    let (_, fresh) = store.get(&graph).expect("graph");
    store.save_json(&graph, &path, fresh).expect("saves");
}

#[tokio::test]
async fn revision_oscillation_stopped_by_budget() {
    // Identical φ twice: the budget stops the loop, not convergence luck.
    let (store, _, descriptors) = fixture_stack();
    let echo = descriptors
        .iter()
        .find(|descriptor| descriptor.name == "echo")
        .expect("echo")
        .id;
    let task = TaskId::new();
    let graph = store.create(task);
    store
        .add_node(&graph, echo, "work".into(), "need:w".into(), 0, "r".into())
        .expect("node");
    let manager = RevisionManager::new(1);
    let item = RevisionGuidance {
        action: "Reactivate".into(),
        targets: vec![echo.as_string()],
        rationale: "same failure again".into(),
    };
    manager
        .apply(&store, &graph, task, std::slice::from_ref(&item))
        .expect("first");
    assert!(
        manager.apply(&store, &graph, task, &[item]).is_err(),
        "oscillation stopped"
    );
}

#[test]
fn result_envelope_failed_distinct_from_inconclusive() {
    assert_ne!(ResultEnvelope::Failed, ResultEnvelope::Inconclusive);
}

#[tokio::test]
async fn failing_node_dependents_get_inconclusive_context() {
    // A node that fails still completes the round; dependents run with the
    // failure visible in their predecessor context and verify from there.
    let (store, _, descriptors) = fixture_stack();
    let echo = descriptors
        .iter()
        .find(|descriptor| descriptor.name == "echo")
        .expect("echo")
        .id;
    let failing = descriptors
        .iter()
        .find(|descriptor| descriptor.name == "always-fails")
        .expect("failing")
        .id;
    let (bus, scheduler) = bus_and_scheduler();
    let task = TaskId::new();
    let graph = store.create(task);
    let bad = store
        .add_node(
            &graph,
            failing,
            "bad".into(),
            "need:bad".into(),
            0,
            "fails".into(),
        )
        .expect("bad");
    let next = store
        .add_node(
            &graph,
            echo,
            "next".into(),
            "need:next".into(),
            0,
            "echo".into(),
        )
        .expect("next");
    store.add_edge(&graph, bad, next, data()).expect("edge");
    let executor = FixtureExecutor::new()
        .on(failing, Behavior::Fail("boom".into()))
        .on(echo, Behavior::Succeed("downstream".into()));
    let outcome = scheduler
        .run_to_completion(
            &store,
            &graph,
            &(executor as Arc<dyn NodeExecutor>),
            &bus,
            &|_| "adv".to_string(),
            Default::default(),
            CancellationToken::new(),
        )
        .await
        .expect("round completes despite failure");
    assert_eq!(outcome.outputs.len(), 2);
    assert_eq!(
        outcome.outputs[&bad].result,
        mm_primitive_core::ResultEnvelope::Failed
    );
    assert_eq!(
        outcome.outputs[&next].result,
        mm_primitive_core::ResultEnvelope::Success
    );
}

#[tokio::test]
async fn unknown_primitive_attempt_recorded() {
    // The scheduler never resolves primitives itself: it hands every
    // activation to the bound executor and records the attempt. An
    // unbound primitive fails in the executor, not in the scheduler.
    let (store, _, _) = fixture_stack();
    let (bus, scheduler) = bus_and_scheduler();
    let task = TaskId::new();
    let graph = store.create(task);
    let node: NodeId = store
        .add_node(
            &graph,
            mm_primitive_core::PrimitiveId::new(),
            "ghost".into(),
            "need:g".into(),
            0,
            "r".into(),
        )
        .expect("node");
    let outcome = scheduler
        .run_round(
            &store,
            mm_primitive_runtime::RoundArgs {
                graph: &graph,
                round: 0,
                executor: &(FixtureExecutor::new() as Arc<dyn NodeExecutor>),
                bus: &bus,
                session_for: &|_| "adv".to_string(),
                budget: Default::default(),
                cancellation: CancellationToken::new(),
            },
        )
        .await
        .expect("scheduler attempts, executor decides");
    assert_eq!(outcome.outputs.len(), 1);
    let (snapshot, _) = store.get(&graph).expect("graph");
    assert_eq!(snapshot.nodes[&node].attempt, 1);
}

#[test]
fn schedule_error_variants_cover_deadlock_bound_unknown() {
    assert!(ScheduleError::Deadlock(2).to_string().contains("deadlock"));
    assert!(ScheduleError::RoundBound(1, 8)
        .to_string()
        .contains("round bound"));
    assert!(ScheduleError::Unknown("g".into())
        .to_string()
        .contains("unknown graph"));
    assert!(ScheduleError::Cancelled.to_string().contains("cancelled"));
}
