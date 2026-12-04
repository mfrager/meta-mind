//! Contract: golden `graph.json`, compiled plan, demand record.
//!
//! Inline snapshots pin the projection Phase 12 reads back.

mod common;

use mm_primitive_core::TaskId;

use common::{diamond, fixture_ids, fixture_stack};

#[test]
fn golden_graph_json_shape() {
    let (store, _, descriptors) = fixture_stack();
    let ids = fixture_ids(&descriptors);
    let (graph, _, _, _, _) = diamond(&store, &ids, TaskId::new());
    let (snapshot, revision) = store.get(&graph).expect("graph");
    let value = serde_json::to_value(&snapshot).expect("json");
    // Node ids and primitive ids are random: snapshot the stable shape.
    insta::assert_json_snapshot!(
        serde_json::json!({
            "revision_round": value["revision_round"],
            "node_count": value["nodes"].as_object().map(|object| object.len()),
            "edge_count": value["edges"].as_array().map(Vec::len),
            "node_fields": value["nodes"].as_object().and_then(|object| object.values().next()).map(|node| {
                let mut fields: Vec<&str> = node.as_object().map(|object| object.keys().map(String::as_str).collect()).unwrap_or_default();
                fields.sort_unstable();
                fields
            }),
            "edge_fields": value["edges"].as_array().and_then(|edges| edges.first()).map(|edge| {
                let mut fields: Vec<&str> = edge.as_object().map(|object| object.keys().map(String::as_str).collect()).unwrap_or_default();
                fields.sort_unstable();
                fields
            }),
            "task_matches": value["task_id"] == serde_json::to_value(snapshot.task_id).expect("task"),
            "revision": revision,
        }),
        @r###"
    {
      "edge_count": 4,
      "edge_fields": [
        "channels",
        "from",
        "to"
      ],
      "node_count": 4,
      "node_fields": [
        "attempt",
        "need_id",
        "node",
        "primitive",
        "rationale",
        "request",
        "routing_index",
        "state"
      ],
      "revision": 8,
      "revision_round": 0,
      "task_matches": true
    }
    "###);
}

#[test]
fn golden_compiled_plan_and_demand() {
    let (store, helper, descriptors) = fixture_stack();
    let ids = fixture_ids(&descriptors);
    let (graph, root, left, right, join) = diamond(&store, &ids, TaskId::new());
    let report = store.validate(&graph, false).expect("valid");
    // Node ids are random: assert structure programmatically, snapshot
    // only the stable shape.
    assert_eq!(report.plan.len(), 3);
    assert_eq!(report.plan[0], vec![root.0.to_string()]);
    assert_eq!(report.plan[2], vec![join.0.to_string()]);
    let mut middle = report.plan[1].clone();
    middle.sort();
    let mut expected = vec![left.0.to_string(), right.0.to_string()];
    expected.sort();
    assert_eq!(middle, expected);
    insta::assert_json_snapshot!(
        serde_json::json!({
            "rounds": report.plan.len(),
            "round_sizes": report.plan.iter().map(Vec::len).collect::<Vec<_>>(),
        }),
        @r###"
    {
      "round_sizes": [
        1,
        2,
        1
      ],
      "rounds": 3
    }
    "###);
    // Node ids are random: replace the middle pair snapshot manually.
    let (snapshot, _) = store.get(&graph).expect("graph");
    let demand = helper.demand_of(&snapshot);
    insta::assert_json_snapshot!(demand, @r###"
    {
      "needs": 4,
      "routings": 4,
      "activations": 4,
      "rho": 3
    }
    "###);
}
