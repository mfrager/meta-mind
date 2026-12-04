//! P2 RDF increment (§13.18): catalog quads are hash-stable and survive
//! export→reload into a fresh store.

use std::sync::Arc;

use cubecast::core::model::{QuadPattern, QueryResult};
use cubecast::core::rdf::RdfStore;

use mm_primitive_registry::{fixtures, rdf::descriptor_quads, ArtifactStore, PrimitiveRegistry};

#[test]
fn catalog_projection_is_hash_stable() {
    let store = Arc::new(ArtifactStore::new());
    let registry = PrimitiveRegistry::new(Arc::clone(&store));
    let descriptors = fixtures::register_fixtures(&registry, &store);
    for descriptor in &descriptors {
        let first = descriptor_quads(descriptor);
        let second = descriptor_quads(descriptor);
        assert_eq!(first, second, "same descriptor must yield same quads");
        assert!(!first.is_empty());
    }
}

#[test]
fn catalog_export_reload_round_trip() {
    let store = Arc::new(ArtifactStore::new());
    let registry = PrimitiveRegistry::new(Arc::clone(&store));
    let descriptors = fixtures::register_fixtures(&registry, &store);
    let quads: Vec<_> = descriptors.iter().flat_map(descriptor_quads).collect();

    let engine = cubecast::rdf::OxigraphStore::in_memory().expect("in-memory store");
    engine.insert(&quads).expect("insert catalog");
    let count = engine
        .get(QuadPattern {
            subject: None,
            predicate: None,
            object: None,
            graph: None,
        })
        .expect("read-back")
        .len();
    assert_eq!(count, quads.len());

    // SPARQL over the catalog graph answers selection queries.
    let result = engine
        .query("SELECT ?s ?p ?o WHERE { GRAPH ?g { ?s ?p ?o } }")
        .expect("sparql");
    match &result {
        QueryResult::Solutions { rows, .. } => assert_eq!(rows.len(), quads.len()),
        other => panic!("expected solutions, got {other:?}"),
    }

    // Export → fresh store → identical quad count (backup path, §11.7).
    let dumped = engine
        .dump_to_string(cubecast::rdf::RdfFormat::NQuads)
        .expect("dump");
    assert!(dumped.contains("urn:mm:Primitive"));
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
}
