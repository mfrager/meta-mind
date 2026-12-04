//! P4 RDF increment (§13.18): report with implications reloads identically;
//! NC13; Q7 evidence lookup; S14/S15 spot checks.

mod common;

use std::collections::HashMap;

use cubecast::core::model::{QuadPattern, QueryResult};
use cubecast::core::rdf::RdfStore;

use mm_primitive_core::{EvidenceResult, PrimitiveId, TaskId, Verdict};
use mm_primitive_verify::rdf::{evidence_quads, report_evidence_links, report_quads, TASK_GRAPH};

fn failing_report() -> (
    mm_primitive_verify::report::StoredReport,
    Vec<mm_primitive_core::Evidence>,
) {
    let task = TaskId::new();
    let (mut evidence, mut artifacts) =
        common::passing_set(&task, mm_primitive_verify::Profile::Software);
    let (record, subject, hash) = common::check_evidence(&task, "tests", EvidenceResult::Fail);
    evidence.push(record);
    artifacts.insert(subject, hash);
    let producer = PrimitiveId::new();
    let mut producers = HashMap::new();
    producers.insert("tests".into(), producer);
    let (store, report) = common::verify_round_full(
        &task,
        mm_primitive_verify::Profile::Software,
        evidence,
        artifacts,
        producers,
        vec![],
    );
    assert_eq!(report.core.verdict, Verdict::Fail);
    assert!(!report.observed.is_empty());
    let records = store.evidence_for_task(&task);
    assert_eq!(records.len(), report.core.evidence.len());
    (report, records)
}

fn task_pattern() -> QuadPattern {
    QuadPattern {
        subject: None,
        predicate: None,
        object: None,
        graph: Some(cubecast::core::model::GraphName::Iri(
            cubecast::core::id::Id::new(TASK_GRAPH).expect("valid IRI"),
        )),
    }
}

#[test]
fn report_with_implications_reloads_identically() {
    let (report, records) = failing_report();
    let mut quads = Vec::new();
    for record in &records {
        quads.extend(evidence_quads(record));
    }
    quads.extend(report_quads(&report));
    let engine = cubecast::rdf::OxigraphStore::in_memory().expect("in-memory store");
    engine.insert(&quads).expect("insert report");

    let dumped = engine
        .dump_to_string(cubecast::rdf::RdfFormat::NQuads)
        .expect("dump");
    assert!(dumped.contains("urn:mm:VerificationReport"));
    assert!(dumped.contains("urn:mm:Implication"));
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

    // Every evidence link resolves inside the reloaded set (S15: report
    // evidence is in the same task).
    let back = fresh.get(task_pattern()).expect("read back");
    assert_eq!(back.len(), quads.len());
    let links = report_evidence_links(&back, &report.id.0);
    assert_eq!(links.len(), report.core.evidence.len());
    let task_iri = format!("urn:mm:task:{}", report.task.as_string());
    for link in &links {
        let subject_iri = format!("urn:mm:evidence:{link}");
        let targets: Vec<_> = back
            .iter()
            .filter(|quad| {
                matches!(&quad.subject, cubecast::core::model::Term::Iri(id)
                    if id.as_str() == subject_iri)
            })
            .collect();
        assert!(!targets.is_empty(), "link {link} resolves");
        assert!(
            targets.iter().any(|quad| {
                quad.predicate.as_str() == "urn:mm:task"
                    && matches!(&quad.object, cubecast::core::model::Term::Iri(id)
                        if id.as_str() == task_iri)
            }),
            "S15: evidence {link} is in the report's task"
        );
    }
}

#[test]
fn q7_finds_evidence_about_an_artifact() {
    use mm_primitive_verify::rdf::evidence_quads;
    let task = TaskId::new();
    let (record, _, _) = common::check_evidence(&task, "tests", EvidenceResult::Fail);
    let quads = evidence_quads(&record);
    let engine = cubecast::rdf::OxigraphStore::in_memory().expect("in-memory store");
    engine.insert(&quads).expect("insert evidence");
    // Q7: evidence about an artifact/component/need (explicit GRAPH, §13).
    let result = engine
        .query(&format!(
            "SELECT ?e ?s WHERE {{ GRAPH <{TASK_GRAPH}> {{ \
               ?e <urn:mm:type> <urn:mm:Evidence> . \
               ?e <urn:mm:subject> ?s }} }}"
        ))
        .expect("Q7-style lookup");
    match &result {
        QueryResult::Solutions { rows, .. } => {
            assert_eq!(rows.len(), 1);
        }
        other => panic!("expected solutions, got {other:?}"),
    }
}

#[test]
fn evidence_quad_has_exactly_one_subject() {
    // S14: exactly one subject predicate per evidence record.
    let task = TaskId::new();
    let (record, _, _) = common::check_evidence(&task, "tests", EvidenceResult::Pass);
    let quads = evidence_quads(&record);
    let subjects = quads
        .iter()
        .filter(|quad| quad.predicate.as_str() == "urn:mm:subject")
        .count();
    assert_eq!(subjects, 1);
    // Declared individuals for source and result.
    let sources: Vec<_> = quads
        .iter()
        .filter(|quad| quad.predicate.as_str() == "urn:mm:source")
        .collect();
    assert_eq!(sources.len(), 1);
    let results: Vec<_> = quads
        .iter()
        .filter(|quad| quad.predicate.as_str() == "urn:mm:result")
        .collect();
    assert_eq!(results.len(), 1);
}
