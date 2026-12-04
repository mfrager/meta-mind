//! P3 RDF increment (§13.18): `ToolVersion` fields, `Session` for
//! clarification, `UsageRecord` for execution.
//!
//! Gate: tool descriptor golden; session resume after reload.

use cubecast::core::model::{QuadPattern, QueryResult};
use cubecast::core::rdf::RdfStore;

use mm_primitive_core::UsageRecord;
use mm_tool_frame::rdf::{
    decode_sessions, descriptor_hash, session_quads, tool_quads, usage_quads, ExecutionUsage,
    CATALOG_GRAPH, TASK_GRAPH, USAGE_GRAPH,
};
use mm_tool_frame::session::SessionStore;

mod common;

fn graph_pattern(graph: &str) -> QuadPattern {
    QuadPattern {
        subject: None,
        predicate: None,
        object: None,
        graph: Some(cubecast::core::model::GraphName::Iri(
            cubecast::core::id::Id::new(graph).expect("valid IRI"),
        )),
    }
}

#[test]
fn tool_descriptor_golden_is_hash_stable() {
    let schema = common::mail_search_schema();
    let first = tool_quads("mail.search", "1.0.0", &schema);
    let second = tool_quads("mail.search", "1.0.0", &schema);
    assert_eq!(first, second, "same tool version must yield same quads");
    // Type triple + identity fields + descriptor hash (S8).
    let predicates: Vec<String> = first
        .iter()
        .map(|quad| quad.predicate.as_str().into())
        .collect();
    for expected in [
        "urn:mm:type",
        "urn:mm:name",
        "urn:mm:version",
        "urn:mm:descriptorHash",
    ] {
        assert!(
            predicates.iter().any(|predicate| predicate == expected),
            "missing {expected}"
        );
    }
    let hash = descriptor_hash(&schema);
    assert_eq!(hash.len(), 64, "sha256 hex");
    assert!(hash.chars().all(|char| char.is_ascii_hexdigit()));
    // A different version is a different subject.
    let other = tool_quads("mail.search", "2.0.0", &schema);
    assert_ne!(first, other);
}

#[test]
fn catalog_selection_sees_tools() {
    // Q1/Q5 patterns over the catalog graph with an explicit GRAPH clause
    // (§13 decision-query rule: never query the union for decisions).
    let engine = cubecast::rdf::OxigraphStore::in_memory().expect("in-memory store");
    for (name, (schema, version, _)) in common::schema_table() {
        engine
            .insert(&tool_quads(&name, &version, &schema))
            .expect("insert tool");
    }
    // Q1: candidates in a family matching text.
    let result = engine
        .query(&format!(
            "SELECT ?tool WHERE {{ GRAPH <{CATALOG_GRAPH}> {{ \
               ?tool <urn:mm:type> <urn:mm:ToolVersion> . \
               ?tool <urn:mm:name> ?name . \
               FILTER(CONTAINS(LCASE(STR(?name)), \"mail\")) }} }}"
        ))
        .expect("Q1-style selection");
    match &result {
        QueryResult::Solutions { rows, .. } => assert_eq!(rows.len(), 3, "three mail.* tools"),
        other => panic!("expected solutions, got {other:?}"),
    }
    // Q2: interface-only descriptor (no resource/blob triples attached).
    let result = engine
        .query(&format!(
            "SELECT ?tool WHERE {{ GRAPH <{CATALOG_GRAPH}> {{ \
               ?tool <urn:mm:type> <urn:mm:ToolVersion> . \
               FILTER NOT EXISTS {{ ?tool <urn:mm:resource> ?r }} }} }}"
        ))
        .expect("Q2-style selection");
    match &result {
        QueryResult::Solutions { rows, .. } => {
            assert_eq!(rows.len(), 5, "all five tools interface-only")
        }
        other => panic!("expected solutions, got {other:?}"),
    }
}

#[test]
fn session_resume_after_reload() {
    let store = SessionStore::new();
    let partial = serde_json::json!({"from": "acme", "subject_contains": "invoice"});
    let id = store.open("mail.send", "Which accountant address?", partial.clone());

    // Export → reload into a fresh store (backup path, §11.7).
    let quads: Vec<_> = store.snapshots().iter().flat_map(session_quads).collect();
    assert!(!quads.is_empty());
    let engine = cubecast::rdf::OxigraphStore::in_memory().expect("in-memory store");
    engine.insert(&quads).expect("insert session");
    let dumped = engine
        .dump_to_string(cubecast::rdf::RdfFormat::NQuads)
        .expect("dump");
    assert!(dumped.contains("urn:mm:tool:session:"));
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

    // Decode from the reloaded task graph and resume in a new store.
    let reloaded = fresh.get(graph_pattern(TASK_GRAPH)).expect("read back");
    assert_eq!(reloaded.len(), quads.len());
    let snapshots = decode_sessions(&reloaded);
    assert_eq!(snapshots.len(), 1);
    assert_eq!(snapshots[0].partial, partial);

    let resumed_store = SessionStore::new();
    resumed_store.restore(snapshots.into_iter().next().expect("one snapshot"));
    let resumed = resumed_store
        .resume(&id, "accountant@example.com")
        .expect("resume after reload");
    assert_eq!(resumed.tool, "mail.send");
    assert_eq!(resumed.partial, partial);
    assert!(resumed_store
        .events()
        .iter()
        .any(|event| matches!(event, mm_tool_frame::session::SessionEvent::Resumed { .. })));
}

#[test]
fn expired_session_does_not_survive_reload() {
    use mm_tool_frame::rdf::SessionSnapshot;
    // A snapshot opened long ago is past the TTL at restore time.
    let stale = SessionSnapshot {
        id: "01J00000000000000000000000".into(),
        tool: "mail.send".into(),
        question: "Which address?".into(),
        partial: serde_json::json!({}),
        opened_epoch_s: 1,
    };
    let restored = SessionStore::new();
    restored.restore(stale);
    assert!(
        restored.is_empty(),
        "expired snapshot is dropped, not revived"
    );
    assert!(
        restored
            .events()
            .iter()
            .any(|event| matches!(event, mm_tool_frame::session::SessionEvent::Expired { .. })),
        "expiry is audited"
    );
}

#[test]
fn usage_record_declares_scope_with_nonnegative_numerics() {
    // S18: scope declared; every numeric field parses as u64 (non-negative).
    let record = ExecutionUsage {
        scope: "execution".into(),
        tool: "mail.send".into(),
        version: "1.0.0".into(),
        status: "ok".into(),
        latency_ms: 142,
        usage: UsageRecord {
            model_calls: 2,
            input_tokens: 900,
            output_tokens: 120,
            cost_micros: 37,
            wall_ms: 142,
            executions: 1,
        },
    };
    let quads = usage_quads(&record, "exec-1");
    assert!(!quads.is_empty());
    let engine = cubecast::rdf::OxigraphStore::in_memory().expect("in-memory store");
    engine.insert(&quads).expect("insert usage");
    let back = engine.get(graph_pattern(USAGE_GRAPH)).expect("read back");
    assert_eq!(back.len(), quads.len());
    let scopes: Vec<_> = back
        .iter()
        .filter(|quad| quad.predicate.as_str() == "urn:mm:scope")
        .collect();
    assert_eq!(scopes.len(), 1, "S18: exactly one scope");
}
