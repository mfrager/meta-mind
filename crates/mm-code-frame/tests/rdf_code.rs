//! P7 RDF increment (§13.18): five links survive export/import, carried
//! tests resolvable by hash (added gate), Q1/Q3/Q4.

mod common;

use common::{arith_pack, licensed, write_donor_repo};

use cubecast::core::rdf::RdfStore;

#[test]
fn five_fields_survive_export_import() {
    let dir = tempfile::tempdir().expect("tempdir");
    let donor = write_donor_repo(dir.path());
    let pack = arith_pack(&donor);
    let task = "task-code-1";
    let mut quads = mm_code_frame::rdf::pack_quads(task, "v1", &pack);
    quads.extend(mm_code_frame::rdf::behavior_quads(task, "v1", &pack));
    assert_eq!(quads.len(), 6, "five links + one offers quad");
    let engine = cubecast::rdf::OxigraphStore::in_memory().expect("in-memory");
    engine.insert(&quads).expect("insert");
    let dumped = engine
        .dump_to_string(cubecast::rdf::RdfFormat::NQuads)
        .expect("dump");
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
        .get(cubecast::core::model::QuadPattern {
            subject: None,
            predicate: None,
            object: None,
            graph: Some(mm_code_frame::rdf::task_graph(task)),
        })
        .expect("read");
    assert_eq!(back.len(), quads.len());
    // Q1 selects the version by capability without reading source.
    let found = mm_code_frame::rdf::q1_by_capability(&back, "plus-one");
    assert_eq!(found, vec![mm_code_frame::rdf::version_iri(task, "v1")]);
    assert!(mm_code_frame::rdf::q1_by_capability(&back, "quantum-sort").is_empty());
    let _ = licensed();
}

#[test]
fn carried_tests_resolvable_by_hash() {
    let dir = tempfile::tempdir().expect("tempdir");
    let donor = write_donor_repo(dir.path());
    let mut pack = arith_pack(&donor);
    pack.carried_tests = vec![mm_code_frame::pack::CarriedTestSpec {
        name: "adds-suffix".into(),
        backend: "rust".into(),
        command: vec!["test".into()],
    }];
    let task = "task-code-2";
    let test_refs = vec![(
        "adds-suffix".to_string(),
        mm_code_frame::pack::hash_bytes(b"test-source"),
    )];
    let mut quads = mm_code_frame::rdf::pack_quads(task, "v1", &pack);
    quads.extend(mm_code_frame::rdf::carried_test_quads(
        task, "v1", &test_refs,
    ));
    // Q3 resolves the carried-test hash for the version.
    let resolved = mm_code_frame::rdf::q3_carried_tests(&quads, task, "v1");
    assert_eq!(resolved.len(), 1);
    assert_eq!(resolved[0].0, "adds-suffix");
    assert_eq!(resolved[0].1, test_refs[0].1);
    // Q4 over closures: versions whose closure names a path.
    let closure_quad = cubecast::core::model::Quad::in_graph(
        cubecast::core::model::Term::Iri(
            cubecast::core::id::Id::new(mm_code_frame::rdf::version_iri(task, "v1")).expect("iri"),
        ),
        cubecast::core::id::Id::new("urn:mm:hasClosure").expect("iri"),
        cubecast::core::model::Term::string("src/types.rs"),
        mm_code_frame::rdf::task_graph(task),
    );
    let mut with_closure = quads.clone();
    with_closure.push(closure_quad);
    let owners = mm_code_frame::rdf::q4_closure(&with_closure, "src/types.rs");
    assert_eq!(owners, vec![mm_code_frame::rdf::version_iri(task, "v1")]);
    assert!(mm_code_frame::rdf::q4_closure(&with_closure, "src/other.rs").is_empty());
}
