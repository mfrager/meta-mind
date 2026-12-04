//! Composer tests: incremental routing, dry-run, demand bound, budget
//! refusal, no-covering-primitive, proposal commit.

mod common;

use mm_primitive_core::TaskId;
use mm_primitive_runtime::{check_demand, DemandAudit};

use common::fixture_stack;

#[test]
fn dry_run_proposes_without_storing() {
    let (store, helper, _) = fixture_stack();
    let graph = store.create(TaskId::new());
    let proposal = helper
        .compose_step(
            &store,
            &graph,
            "echoes the input string",
            5,
            "covers the echo need",
            true,
        )
        .expect("dry run");
    assert_eq!(proposal.routed.len(), 1);
    assert!(proposal.routed[0].chosen.is_some());
    assert!(proposal.uncovered.is_empty());
    assert_eq!(proposal.demand.activations, 1);
    check_demand(&proposal.demand).expect("bound holds");
    let (snapshot, _) = store.get(&graph).expect("graph");
    assert!(snapshot.nodes.is_empty(), "dry-run stores nothing");
}

#[test]
fn commit_stores_node_with_localized_request() {
    let (store, helper, _) = fixture_stack();
    let graph = store.create(TaskId::new());
    let proposal = helper
        .compose_step(
            &store,
            &graph,
            "echoes the input string",
            5,
            "echo covers it",
            false,
        )
        .expect("commit");
    let need_id = proposal.routed[0].need_id.clone();
    let (snapshot, _) = store.get(&graph).expect("graph");
    assert_eq!(snapshot.nodes.len(), 1);
    let activation = snapshot.nodes.values().next().expect("node");
    assert!(
        activation.request.contains("echoes the input string"),
        "{}",
        activation.request
    );
    assert!(
        activation.request.contains("(via "),
        "localized: {}",
        activation.request
    );
    assert_eq!(activation.need_id, need_id);
    assert_eq!(activation.rationale, "echo covers it");
}

#[test]
fn reroute_same_need_reuses_need_id() {
    let (store, helper, _) = fixture_stack();
    let graph = store.create(TaskId::new());
    let first = helper
        .compose_step(
            &store,
            &graph,
            "echoes the input string",
            5,
            "first route",
            false,
        )
        .expect("first");
    let second = helper
        .compose_step(
            &store,
            &graph,
            "echoes the input string",
            5,
            "second route",
            false,
        )
        .expect("second");
    assert_eq!(first.routed[0].need_id, second.routed[0].need_id);
    assert_eq!(second.routed[0].routing_index, 1);
    let (snapshot, _) = store.get(&graph).expect("graph");
    assert_eq!(snapshot.nodes.len(), 2);
    check_demand(&helper.demand_of(&snapshot)).expect("bound holds");
}

#[test]
fn rho_guard_refuses_fourth_routing() {
    let (store, helper, _) = fixture_stack();
    let graph = store.create(TaskId::new());
    for _ in 0..3 {
        helper
            .compose_step(&store, &graph, "echoes the input string", 5, "route", false)
            .expect("route");
    }
    let error = helper
        .compose_step(&store, &graph, "echoes the input string", 5, "route", false)
        .expect_err("rho");
    assert!(
        error.to_string().contains("ρ=3") || error.to_string().contains("reframe"),
        "{error}"
    );
}

#[test]
fn uncovered_need_left_to_harness() {
    let (store, helper, _) = fixture_stack();
    let graph = store.create(TaskId::new());
    // Nothing in the fixture library covers quantum teleportation.
    let proposal = helper
        .compose_step(
            &store,
            &graph,
            "quantum teleportation logistics",
            5,
            "",
            true,
        )
        .expect("proposal");
    assert_eq!(
        proposal.uncovered,
        vec!["quantum teleportation logistics".to_string()]
    );
    assert_eq!(proposal.demand.activations, 0);
    let (snapshot, _) = store.get(&graph).expect("graph");
    assert!(snapshot.nodes.is_empty());
}

#[test]
fn derived_rationale_when_caller_silent() {
    let (store, helper, _) = fixture_stack();
    let graph = store.create(TaskId::new());
    let proposal = helper
        .compose_step(
            &store,
            &graph,
            "grounds typed arguments against a schema",
            5,
            "",
            false,
        )
        .expect("route");
    let rationale = &proposal.routed[0].rationale;
    assert!(!rationale.is_empty(), "rationale always recorded");
    assert!(rationale.chars().count() <= 280, "{rationale}");
}

#[test]
fn demand_bound_exact() {
    let ok = DemandAudit {
        needs: 4,
        routings: 6,
        activations: 6,
        rho: 3,
    };
    check_demand(&ok).expect("holds");
    let edge = DemandAudit {
        needs: 2,
        routings: 6,
        activations: 6,
        rho: 3,
    };
    check_demand(&edge).expect("K == rho*D holds");
    let over_routed = DemandAudit {
        needs: 2,
        routings: 7,
        activations: 7,
        rho: 3,
    };
    assert!(check_demand(&over_routed).is_err());
    let over_activated = DemandAudit {
        needs: 2,
        routings: 4,
        activations: 5,
        rho: 3,
    };
    assert!(check_demand(&over_activated).is_err());
}

#[test]
fn oversized_ask_refused_with_explanation() {
    // The activation budget refusal: a full graph refuses more with a
    // reason, never silently grows (the 200-node ask gets the same
    // refusal at the 33rd node).
    let (store, helper, _) = fixture_stack();
    let graph = store.create(TaskId::new());
    let mut refusal = None;
    for index in 0..40 {
        if let Err(error) = helper.compose_step(
            &store,
            &graph,
            &format!("distinct need number {index} echoes input"),
            5,
            "route",
            false,
        ) {
            refusal = Some(error.to_string());
            break;
        }
    }
    let refusal = refusal.expect("max_nodes=32 refuses growth");
    assert!(
        refusal.contains("max") && refusal.contains("prune"),
        "explains the cap: {refusal}"
    );
    let (snapshot, _) = store.get(&graph).expect("graph");
    assert_eq!(snapshot.nodes.len(), 32);
}
