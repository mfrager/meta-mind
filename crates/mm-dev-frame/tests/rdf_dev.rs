//! P6 RDF increment (§13.18): component quads reload, Q4 impact equals
//! the planner's closure, Q6, S10–S13 on dev-augmented graphs.

mod common;

use std::collections::HashSet;

use cubecast::core::model::QuadPattern;
use cubecast::core::rdf::RdfStore;

use mm_primitive_core::TaskId;

use common::{index_repo, write_fixture_repo};

fn task_graph() -> cubecast::core::model::GraphName {
    cubecast::core::model::GraphName::Iri(
        cubecast::core::id::Id::new("urn:mm:graph:prim:task").expect("valid IRI"),
    )
}

#[test]
fn components_reload_and_q4_matches_planner() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = write_fixture_repo(dir.path());
    let index = index_repo(&root);
    let task = TaskId::new().as_string();
    let components: Vec<_> = index.components.values().cloned().collect();
    let quads = mm_dev_frame::rdf::component_quads(&task, &components);
    assert!(!quads.is_empty());
    let engine = cubecast::rdf::OxigraphStore::in_memory().expect("in-memory");
    engine.insert(&quads).expect("insert");
    let dumped = engine
        .dump_to_string(cubecast::rdf::RdfFormat::NQuads)
        .expect("dump");
    assert!(dumped.contains("urn:mm:RepoComponent"));
    let fresh = cubecast::rdf::OxigraphStore::in_memory().expect("fresh");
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
            graph: Some(task_graph()),
        })
        .expect("read");
    assert_eq!(back.len(), quads.len());

    // Gate addition: Q4 impact over quads == planner impact_closure.
    for seed in ["src/types.rs", "src/model.rs"] {
        let from_quads = mm_dev_frame::rdf::q4_impact(&back, &task, seed);
        let from_planner = index.impact_closure(&[seed.to_string()]);
        assert_eq!(from_quads, from_planner, "Q4 == planner closure for {seed}");
    }
    // A component with no consumers has empty impact.
    assert!(mm_dev_frame::rdf::q4_impact(&back, &task, "src/api.rs").is_empty());
}

#[test]
fn dev_augmented_graph_passes_shapes() {
    // Runtime graph quads + dev ownership quads for the same task satisfy
    // S10 (activation/graph/task agreement) jointly.
    use mm_primitive_runtime::rdf::{check_s10, check_s12, graph_quads};
    let dir = tempfile::tempdir().expect("tempdir");
    let root = write_fixture_repo(dir.path());
    let index = index_repo(&root);
    let task = TaskId::new();
    let store = mm_primitive_runtime::GraphStore::new();
    let graph = store.create(task);
    let primitive = mm_primitive_core::PrimitiveId::new();
    let node = store
        .add_node(
            &graph,
            primitive,
            "migrate types".into(),
            "need:types".into(),
            0,
            "types owns the alias".into(),
        )
        .expect("node");
    store
        .set_state(&graph, node, mm_primitive_core::ActivationState::Scheduled)
        .expect("schedule");
    let (snapshot, _) = store.get(&graph).expect("graph");
    let mut quads = graph_quads(&snapshot);
    let activation_iri = format!("urn:mm:activation:{}", node.0);
    quads.extend(mm_dev_frame::rdf::ownership_quads(
        &task.as_string(),
        &activation_iri,
        "src/types.rs",
        "migrate the alias",
        1,
        "modify",
    ));
    assert!(check_s10(&quads).is_empty(), "S10 joint agreement");
    assert!(check_s12(&quads).is_empty(), "S12 sequences");
    // S9: dev activation's version is the catalog primitive.
    let catalog: HashSet<String> = [format!("urn:mm:primitive:{}", primitive.as_string())]
        .into_iter()
        .collect();
    assert!(mm_primitive_runtime::rdf::check_s9(&quads, &catalog).is_empty());

    // Q6 sees the activation set for the task.
    let activations = mm_primitive_runtime::rdf::q6_activations(&quads, &task.as_string());
    assert_eq!(activations.len(), 1);
    assert_eq!(activations[0].1, "scheduled");
    let _ = index;
}
