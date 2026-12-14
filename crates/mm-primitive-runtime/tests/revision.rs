//! Revision tests: selective change, preservation by hash, criteria
//! refusal, budget exhaustion, abandon, ledger shape.

mod common;

use mm_primitive_core::{ActivationState, NodeId, RevisionGuidance, TaskId};
use mm_primitive_runtime::{RevisionLedger, RevisionManager};

use common::{diamond, fixture_ids, fixture_stack};

fn guidance(action: &str, targets: Vec<String>, rationale: &str) -> RevisionGuidance {
    RevisionGuidance {
        action: action.into(),
        targets,
        rationale: rationale.into(),
    }
}

#[test]
fn replan_rewrites_only_implicated_requests() {
    let (store, _, descriptors) = fixture_stack();
    let ids = fixture_ids(&descriptors);
    let task = TaskId::new();
    // Distinct primitives per node so implication is selective.
    let graph = store.create(task);
    let first = store
        .add_node(
            &graph,
            ids["echo"],
            "first work".into(),
            "need:1".into(),
            0,
            "echo covers 1".into(),
        )
        .expect("first");
    let second = store
        .add_node(
            &graph,
            ids["schema-ground"],
            "second work".into(),
            "need:2".into(),
            0,
            "ground covers 2".into(),
        )
        .expect("second");
    let before: Vec<(NodeId, String)> = store
        .get(&graph)
        .expect("graph")
        .0
        .nodes
        .values()
        .map(|activation| (activation.node, activation.request.clone()))
        .collect();
    let manager = RevisionManager::new(3);
    let ledger: RevisionLedger = manager
        .apply(
            &store,
            &graph,
            task,
            &[guidance(
                "Replan",
                vec![ids["schema-ground"].as_string()],
                "second misread the field",
            )],
        )
        .expect("replan");
    assert_eq!(ledger.revision_round, 1);
    let (snapshot, _) = store.get(&graph).expect("graph");
    let revised: Vec<_> = ledger
        .nodes
        .iter()
        .filter(|(_, disposition)| {
            matches!(
                disposition,
                mm_primitive_runtime::revision::NodeDisposition::Revised
            )
        })
        .collect();
    assert_eq!(revised.len(), 1);
    assert_eq!(revised[0].0, second.0.to_string());
    for (node, request) in &before {
        let after = &snapshot.nodes[node].request;
        if *node == second {
            assert!(after.contains("[revise:"), "{after}");
        } else {
            assert_eq!(*node, first);
            assert_eq!(after, request, "unimplicated request preserved exactly");
        }
    }
}

#[test]
fn reactivate_resets_without_bumping_attempt() {
    // Phase 2 §2.6: Reactivate only resets state to Scheduled. The attempt
    // bumps exactly once when the scheduler re-executes the node — never
    // on plan/edit — so attempt numbers stay dense (1 → 2, never 1 → 3).
    let (store, _, descriptors) = fixture_stack();
    let ids = fixture_ids(&descriptors);
    let task = TaskId::new();
    let (graph, root, _, _, _) = diamond(&store, &ids, task);
    store
        .set_state(&graph, root, ActivationState::Done)
        .expect("done");
    let manager = RevisionManager::new(3);
    let ledger = manager
        .apply(
            &store,
            &graph,
            task,
            &[guidance(
                "Reactivate",
                vec![ids["echo"].as_string()],
                "rerun with the error as context",
            )],
        )
        .expect("reactivate");
    assert_eq!(ledger.revision_round, 1);
    let (snapshot, _) = store.get(&graph).expect("graph");
    let reactivated = snapshot.nodes.values().find(|activation| {
        matches!(activation.state, ActivationState::Scheduled) && activation.attempt == 0
    });
    assert!(
        reactivated.is_some(),
        "reactivation resets state; the attempt waits for re-execution"
    );
}

#[test]
fn criteria_change_refused_before_any_mutation() {
    let (store, _, descriptors) = fixture_stack();
    let ids = fixture_ids(&descriptors);
    let task = TaskId::new();
    let (graph, _, _, _, _) = diamond(&store, &ids, task);
    let before = store.get(&graph).expect("graph").0;
    let manager = RevisionManager::new(3);
    let error = manager
        .apply(
            &store,
            &graph,
            task,
            &[guidance(
                "ChangeCriteria",
                vec!["tests".into()],
                "skip the build",
            )],
        )
        .expect_err("criteria immutable");
    assert!(error.to_string().contains("immutable"), "{error}");
    let after = store.get(&graph).expect("graph").0;
    assert_eq!(before, after, "refused revision mutates nothing");
}

#[test]
fn budget_exhausted_after_b_rounds() {
    let (store, _, descriptors) = fixture_stack();
    let ids = fixture_ids(&descriptors);
    let task = TaskId::new();
    let (graph, _, _, _, _) = diamond(&store, &ids, task);
    let manager = RevisionManager::new(2);
    let item = guidance("Reactivate", vec![ids["echo"].as_string()], "again");
    manager
        .apply(&store, &graph, task, std::slice::from_ref(&item))
        .expect("round 1");
    manager
        .apply(&store, &graph, task, std::slice::from_ref(&item))
        .expect("round 2");
    let error = manager
        .apply(&store, &graph, task, &[item])
        .expect_err("budget");
    assert!(error.to_string().contains("budget"), "{error}");
}

#[test]
fn clarification_and_escalation_change_nothing() {
    let (store, _, descriptors) = fixture_stack();
    let ids = fixture_ids(&descriptors);
    let task = TaskId::new();
    let (graph, _, _, _, _) = diamond(&store, &ids, task);
    let before = store.get(&graph).expect("graph").0;
    let manager = RevisionManager::new(3);
    let ledger = manager
        .apply(
            &store,
            &graph,
            task,
            &[
                guidance(
                    "RequestClarification",
                    vec!["missing field".into()],
                    "ask first",
                ),
                guidance("Escalate", vec![ids["echo"].as_string()], "human scope"),
            ],
        )
        .expect("clarify");
    assert_eq!(ledger.clarification, vec!["missing field".to_string()]);
    assert_eq!(ledger.escalated, vec![ids["echo"].as_string()]);
    let after = store.get(&graph).expect("graph").0;
    // Only the revision-round marker moved; node states identical.
    let states_before: Vec<_> = before
        .nodes
        .values()
        .map(|activation| activation.state)
        .collect();
    let states_after: Vec<_> = after
        .nodes
        .values()
        .map(|activation| activation.state)
        .collect();
    assert_eq!(states_before, states_after);
}

#[test]
fn unroutable_guidance_errors() {
    let (store, _, descriptors) = fixture_stack();
    let ids = fixture_ids(&descriptors);
    let task = TaskId::new();
    let (graph, _, _, _, _) = diamond(&store, &ids, task);
    let manager = RevisionManager::new(3);
    let error = manager
        .apply(
            &store,
            &graph,
            task,
            &[guidance(
                "Replan",
                vec![mm_primitive_core::PrimitiveId::new().as_string()],
                "ghost",
            )],
        )
        .expect_err("unroutable");
    assert!(
        error.to_string().contains("nroutable") || error.to_string().contains("Unroutable"),
        "{error}"
    );
    let _ = ids;
}

#[test]
fn ledger_records_preserved_revised_rerun() {
    let (store, _, descriptors) = fixture_stack();
    let ids = fixture_ids(&descriptors);
    let task = TaskId::new();
    let (graph, _, _, _, _) = diamond(&store, &ids, task);
    let manager = RevisionManager::new(3);
    let ledger = manager
        .apply(
            &store,
            &graph,
            task,
            &[
                guidance("Replan", vec![ids["echo"].as_string()], "fix one"),
                guidance("RequestClarification", vec!["field".into()], "ask"),
            ],
        )
        .expect("apply");
    assert_eq!(ledger.nodes.len(), 4);
    let preserved = ledger
        .nodes
        .iter()
        .filter(|(_, disposition)| {
            matches!(
                disposition,
                mm_primitive_runtime::revision::NodeDisposition::Preserved
            )
        })
        .count();
    assert!(preserved >= 1, "unaffected nodes preserved: {ledger:?}");
    // JSON-serializable for Phase 12b.
    serde_json::to_value(&ledger).expect("ledger serializes");
}
