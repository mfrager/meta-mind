//! Phase 2 RDF mapping, revisions, index rebuild, and rollback.

mod common;

use common::{open_raw, open_with, set, value};
use talk_pack::data::rdf::read_graph_quads;
use talk_pack::runtime::DataStore;
use talk_pack::DataSettings;

fn literal_for<'a>(
    quads: &'a [cubecast::core::model::Quad],
    subject_contains: &str,
    predicate: &str,
) -> Vec<String> {
    quads
        .iter()
        .filter(|quad| quad.predicate.to_string() == predicate)
        .filter(|quad| quad.subject.to_string().contains(subject_contains))
        .filter_map(|quad| match &quad.object {
            cubecast::core::model::Term::Literal(literal) => Some(literal.value.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn data_rdf_roundtrip_and_rollback() {
    let (rdf, service) = open_raw(Some(common::PROMPT));

    // Data lives in the dedicated graph with internal metadata statements.
    let quads = read_graph_quads(&rdf).unwrap();
    assert!(quads.iter().all(|quad| quad.graph.to_string() == "urn:talk:graph:data"));
    assert!(quads
        .iter()
        .any(|quad| quad.subject.to_string().contains("urn:talk:data:root")));
    assert!(literal_for(&quads, "urn:talk:data:user", "urn:talk:kind").contains(&"directory".to_string()));
    assert!(literal_for(&quads, "urn:talk:data:user", "urn:talk:path")
        .iter()
        .any(|path| path == "user"));

    let before = service.snapshot().unwrap();
    let result = set(&service, "projects.language", "Rust");
    assert!(result.ok);
    assert_eq!(result.revision, before.revision + 1);
    assert_eq!(value(&service, "projects.language").as_deref(), Some("Rust"));

    let quads = read_graph_quads(&rdf).unwrap();
    for predicate in [
        "urn:talk:kind",
        "urn:talk:name",
        "urn:talk:parent",
        "urn:talk:path",
        "urn:talk:value",
        "urn:talk:datatype",
        "urn:talk:description",
        "urn:talk:updated_revision",
    ] {
        assert!(
            quads.iter().any(|quad| quad.predicate.to_string() == predicate),
            "missing predicate {predicate}"
        );
    }
    let revisions = literal_for(&quads, "urn:talk:data:projects/language", "urn:talk:updated_revision");
    assert_eq!(revisions, vec![result.revision.to_string()]);
    let content = literal_for(&quads, "urn:talk:data:projects/language", "urn:talk:value");
    assert_eq!(content, vec!["Rust".to_string()]);
    let metadata = literal_for(&quads, "urn:talk:meta:data", "urn:talk:data_revision");
    assert_eq!(metadata, vec![result.revision.to_string()]);

    // Injected commit failure restores old values and keeps the old revision.
    rdf.fail_next_commit();
    let failed = service
        .apply(&common::set_items(&[("projects.language", "Broken")]))
        .unwrap_err();
    assert!(failed.to_string().contains("commit failure"), "{failed}");
    assert_eq!(value(&service, "projects.language").as_deref(), Some("Rust"));
    assert_eq!(service.snapshot().unwrap().revision, result.revision);
    let quads = read_graph_quads(&rdf).unwrap();
    assert_eq!(
        literal_for(&quads, "urn:talk:data:projects/language", "urn:talk:value"),
        vec!["Rust".to_string()]
    );
    assert_eq!(
        literal_for(&quads, "urn:talk:meta:data", "urn:talk:data_revision"),
        vec![result.revision.to_string()]
    );

    // A second service changing RDF forces the first index to rebuild.
    let second = open_with(rdf.clone(), DataSettings::default(), None);
    let changed = set(&second, "conversation.topic", "Rebuilt");
    assert!(changed.ok);
    assert_eq!(value(&service, "conversation.topic").as_deref(), Some("Rebuilt"));
    assert_eq!(service.revision(), changed.revision);
}

#[test]
fn rdf_commit_failure_rolls_back() {
    let (rdf, service) = open_raw(Some(common::PROMPT));
    assert!(set(&service, "projects.language", "Rust").ok);
    let before = service.snapshot().unwrap();
    rdf.fail_next_commit();
    let error = service
        .apply(&common::set_items(&[("projects.language", "Other")]))
        .unwrap_err();
    assert!(error.to_string().contains("commit failure"), "{error}");
    let after = service.snapshot().unwrap();
    assert_eq!(after.revision, before.revision);
    assert_eq!(value(&service, "projects.language").as_deref(), Some("Rust"));
}
