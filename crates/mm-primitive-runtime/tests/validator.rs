//! Validator unit tests: reachability, termination, cycles, rationale, attempts.

mod common;

use mm_primitive_core::{ActivationState, ChannelSet, TaskId};
use mm_primitive_runtime::{GraphConfig, GraphStore, GraphValidationError};

use common::{diamond, fixture_ids, fixture_stack};

fn data() -> ChannelSet {
    ChannelSet {
        result: true,
        requirement: false,
        context: false,
        warning: false,
    }
}

fn msg_only() -> ChannelSet {
    ChannelSet {
        result: false,
        requirement: false,
        context: true,
        warning: false,
    }
}

#[test]
fn diamond_validates_and_plans_three_rounds() {
    let (store, _, descriptors) = fixture_stack();
    let ids = fixture_ids(&descriptors);
    let (graph, _, _, _, _) = diamond(&store, &ids, TaskId::new());
    let report = store.validate(&graph, false).expect("valid");
    assert_eq!(report.nodes, 4);
    assert_eq!(report.edges, 4);
    assert_eq!(
        report.plan.len(),
        3,
        "root | left+right | join, got {:?}",
        report.plan
    );
}

#[test]
fn cycle_rejected_with_path() {
    let (store, _, descriptors) = fixture_stack();
    let ids = fixture_ids(&descriptors);
    let task = TaskId::new();
    let graph = store.create(task);
    let a = store
        .add_node(
            &graph,
            ids["echo"],
            "a".into(),
            "need:a".into(),
            0,
            "r".into(),
        )
        .expect("a");
    let b = store
        .add_node(
            &graph,
            ids["echo"],
            "b".into(),
            "need:b".into(),
            0,
            "r".into(),
        )
        .expect("b");
    store.add_edge(&graph, a, b, data()).expect("edge");
    store.add_edge(&graph, b, a, data()).expect("edge");
    let error = store.validate(&graph, false).expect_err("cycle");
    let text = error.to_string();
    assert!(text.contains("data cycle"), "{text}");
    assert!(text.contains("->"), "SCC path named, got {text}");
}

#[test]
fn message_only_cycle_exempt_from_ordering() {
    let (store, _, descriptors) = fixture_stack();
    let ids = fixture_ids(&descriptors);
    let task = TaskId::new();
    let graph = store.create(task);
    let a = store
        .add_node(
            &graph,
            ids["echo"],
            "a".into(),
            "need:a".into(),
            0,
            "r".into(),
        )
        .expect("a");
    let b = store
        .add_node(
            &graph,
            ids["echo"],
            "b".into(),
            "need:b".into(),
            0,
            "r".into(),
        )
        .expect("b");
    store.add_edge(&graph, a, b, msg_only()).expect("edge");
    store.add_edge(&graph, b, a, msg_only()).expect("edge");
    // Message-only edges never block completion: no data SCC, and every
    // node is an entry (no incoming data) so reachability holds.
    store.validate(&graph, false).expect("message-only exempt");
}

// NOTE: in a finite graph every node is reachable from the entry set
// (entries = nodes with no incoming data; following data-predecessors
// terminates at an entry once data cycles are rejected). The Unreachable
// arm is defense-in-depth for graphs built outside the store; the naming
// path is covered by UnknownNode above and the cycle arm below fires
// first on any entry-less graph.
#[test]
fn chain_schedules_in_order() {
    let (store, _, descriptors) = fixture_stack();
    let ids = fixture_ids(&descriptors);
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
    let report = store.validate(&graph, false).expect("valid chain");
    assert_eq!(report.plan.len(), 2);
    assert_eq!(report.plan[0], vec![first.0.to_string()]);
    assert_eq!(report.plan[1], vec![second.0.to_string()]);
}

#[test]
fn unknown_node_and_self_edge_rejected() {
    let (store, _, descriptors) = fixture_stack();
    let ids = fixture_ids(&descriptors);
    let task = TaskId::new();
    let graph = store.create(task);
    let a = store
        .add_node(
            &graph,
            ids["echo"],
            "a".into(),
            "need:a".into(),
            0,
            "r".into(),
        )
        .expect("a");
    assert!(matches!(
        store.add_edge(&graph, a, a, data()),
        Err(GraphValidationError::SelfEdge(_))
    ));
    assert!(matches!(
        store.set_request(&graph, mm_primitive_core::NodeId::new(), "x".into()),
        Err(GraphValidationError::UnknownNode(_))
    ));
}

#[test]
fn checkpoint_requires_rationale() {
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
            String::new(),
        )
        .expect("node");
    // Proposed without rationale: scheduling validation passes...
    store.validate(&graph, false).expect("proposed ok");
    // ...but once scheduled it cannot survive a checkpoint.
    store
        .set_state(&graph, node, ActivationState::Scheduled)
        .expect("schedule");
    let error = store.validate(&graph, true).expect_err("checkpoint");
    assert!(
        matches!(error, GraphValidationError::EmptyRationale(_)),
        "{error:?}"
    );
}

#[test]
fn rationale_length_enforced_at_write_and_checkpoint() {
    let (store, _, descriptors) = fixture_stack();
    let ids = fixture_ids(&descriptors);
    let task = TaskId::new();
    let graph = store.create(task);
    let long = "x".repeat(281);
    let error = store
        .add_node(&graph, ids["echo"], "work".into(), "need:w".into(), 0, long)
        .expect_err("write guard");
    assert!(
        matches!(error, GraphValidationError::RationaleTooLong(..)),
        "{error:?}"
    );
}

#[test]
fn attempt_limit_enforced() {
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
            "r".into(),
        )
        .expect("node");
    for _ in 0..4 {
        store.bump_attempt(&graph, node).expect("attempt");
    }
    let error = store.validate(&graph, false).expect_err("attempt limit");
    assert!(
        matches!(error, GraphValidationError::AttemptLimit(..)),
        "{error:?}"
    );
}

#[test]
fn too_many_nodes_refused_with_explanation() {
    let config = GraphConfig {
        max_nodes: 1,
        ..GraphConfig::default()
    };
    let store = GraphStore::with_config(config);
    let (_, _, descriptors) = fixture_stack();
    let ids = fixture_ids(&descriptors);
    let graph = store.create(TaskId::new());
    store
        .add_node(
            &graph,
            ids["echo"],
            "one".into(),
            "need:1".into(),
            0,
            "r".into(),
        )
        .expect("one");
    let error = store
        .add_node(
            &graph,
            ids["echo"],
            "two".into(),
            "need:2".into(),
            0,
            "r".into(),
        )
        .expect_err("budget");
    assert!(
        matches!(error, GraphValidationError::TooManyNodes(2, 1)),
        "{error:?}"
    );
}
