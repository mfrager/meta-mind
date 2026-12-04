//! P5 RDF increment (§13.18): graph resume, blocking-cycle rejection
//! (NC14), same-round message visible; Q6/Q10; S9–S13 spot checks.

mod common;

use std::collections::{HashMap, HashSet};

use cubecast::core::model::QuadPattern;
use cubecast::core::rdf::RdfStore;

use mm_primitive_core::{
    ChannelSet, MessageId, MessageKind, MessagePayload, PrimitiveMessage, TaskId,
};
use mm_primitive_runtime::rdf::{
    check_s10, check_s11, check_s12, check_s13, check_s9, graph_quads, message_quads, q10_demand,
    q6_activations, TASK_GRAPH,
};

use common::{diamond, fixture_ids, fixture_stack};

fn task_graph_name() -> cubecast::core::model::GraphName {
    cubecast::core::model::GraphName::Iri(
        cubecast::core::id::Id::new(TASK_GRAPH).expect("valid IRI"),
    )
}

fn store_of(quads: &[cubecast::core::model::Quad]) -> cubecast::rdf::OxigraphStore {
    let engine = cubecast::rdf::OxigraphStore::in_memory().expect("in-memory store");
    engine.insert(quads).expect("insert");
    engine
}

#[test]
fn graph_resume_identical() {
    let (store, _, descriptors) = fixture_stack();
    let ids = fixture_ids(&descriptors);
    let task = TaskId::new();
    let (graph, _, _, _, _) = diamond(&store, &ids, task);
    let (snapshot, revision) = store.get(&graph).expect("graph");
    let quads = graph_quads(&snapshot);
    assert!(!quads.is_empty());
    let engine = store_of(&quads);
    let dumped = engine
        .dump_to_string(cubecast::rdf::RdfFormat::NQuads)
        .expect("dump");
    assert!(dumped.contains("urn:mm:TaskGraph"));
    assert!(dumped.contains("urn:mm:Activation"));
    assert!(dumped.contains("urn:mm:TaskEdge"));
    let fresh = cubecast::rdf::OxigraphStore::in_memory().expect("fresh store");
    let loaded = fresh
        .load_from_slice(
            cubecast::rdf::RdfFormat::NQuads,
            dumped.as_bytes(),
            None,
            None,
        )
        .expect("reload");
    assert_eq!(loaded, quads.len() as u64);
    let back: Vec<_> = fresh
        .get(QuadPattern {
            subject: None,
            predicate: None,
            object: None,
            graph: Some(task_graph_name()),
        })
        .expect("read back");
    assert_eq!(back.len(), quads.len());
    // Q6 over the reloaded graph: same activation set and states.
    let live = q6_activations(&quads, &task.as_string());
    let reloaded = q6_activations(&back, &task.as_string());
    assert_eq!(live, reloaded, "resume reproduces the activation set");
    // Q10: demand audit from the graph.
    let demand = q10_demand(&back, &task.as_string(), 3);
    assert_eq!(demand.needs, 4);
    assert_eq!(demand.activations, 4);
    mm_primitive_runtime::check_demand(&demand).expect("bound holds");
    let _ = revision;
}

#[test]
fn blocking_cycle_rejected_nc14() {
    // NC14: a cyclic graph's quads fail S11; the store validator already
    // refuses to treat it as valid.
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
    let data = || ChannelSet {
        result: true,
        requirement: false,
        context: false,
        warning: false,
    };
    store.add_edge(&graph, a, b, data()).expect("edge");
    store.add_edge(&graph, b, a, data()).expect("edge");
    assert!(
        store.validate(&graph, false).is_err(),
        "store rejects the cycle"
    );
    let (snapshot, _) = store.get(&graph).expect("graph");
    let violations = check_s11(&graph_quads(&snapshot));
    assert!(
        !violations.is_empty(),
        "S11 catches the blocking cycle: {violations:?}"
    );
    assert!(
        violations
            .iter()
            .any(|violation| violation.contains("cyclic")),
        "{violations:?}"
    );
}

#[test]
fn same_round_message_visible_in_graph() {
    // A message sent during a round lands in the same task graph with a
    // single payload form (S13) and same-task scope.
    let task = TaskId::new().as_string();
    let from = mm_primitive_core::PrimitiveId::new();
    let to = mm_primitive_core::PrimitiveId::new();
    let message = PrimitiveMessage {
        id: MessageId::new(),
        task_id: task.parse().expect("task"),
        round: 1,
        from,
        to,
        kind: MessageKind::Requirement,
        payload: MessagePayload::Text("rename the field".into()),
        correlation: None,
    };
    let quads = message_quads(&task, &message);
    assert!(check_s13(&quads).is_empty(), "single payload form");
    let engine = store_of(&quads);
    let result = engine
        .query(&format!(
            "SELECT ?m WHERE {{ GRAPH <{TASK_GRAPH}> {{ ?m <urn:mm:kind> \"requirement\" }} }}"
        ))
        .expect("Q-shape lookup");
    match &result {
        cubecast::core::model::QueryResult::Solutions { rows, .. } => assert_eq!(rows.len(), 1),
        other => panic!("expected solutions, got {other:?}"),
    }
}

#[test]
fn shapes_spot_checks() {
    let (store, _, descriptors) = fixture_stack();
    let ids = fixture_ids(&descriptors);
    let task = TaskId::new();
    let (graph, _, _, _, _) = diamond(&store, &ids, task);
    let (snapshot, _) = store.get(&graph).expect("graph");
    let quads = graph_quads(&snapshot);
    // S9: fixture primitives are the catalog for this test.
    let catalog: HashSet<String> = ids
        .values()
        .map(|id| format!("urn:mm:primitive:{}", id.as_string()))
        .collect();
    assert!(check_s9(&quads, &catalog).is_empty(), "all versions known");
    assert!(
        check_s9(&quads, &HashSet::new()).len() == 4,
        "unknown version flagged"
    );
    assert!(check_s10(&quads).is_empty(), "activation/graph/task agree");
    assert!(
        check_s11(&quads).is_empty(),
        "edges well-formed, no blocking cycle"
    );
    assert!(check_s12(&quads).is_empty(), "sequences 0..n-1");
    // S13 over message quads with every payload form.
    let mut payload_cases = HashMap::new();
    payload_cases.insert("text", MessagePayload::Text("t".into()));
    payload_cases.insert(
        "json",
        MessagePayload::Structured(serde_json::json!({"a": 1})),
    );
    for (name, payload) in payload_cases {
        let message = PrimitiveMessage {
            id: MessageId::new(),
            task_id: task,
            round: 0,
            from: mm_primitive_core::PrimitiveId::new(),
            to: mm_primitive_core::PrimitiveId::new(),
            kind: MessageKind::Context,
            payload,
            correlation: None,
        };
        assert!(
            check_s13(&message_quads(&task.as_string(), &message)).is_empty(),
            "{name}"
        );
    }
}
