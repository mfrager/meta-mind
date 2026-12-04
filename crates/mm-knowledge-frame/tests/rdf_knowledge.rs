//! P8 RDF increment (§13.18): the citation chain reloads intact and the
//! unsupported-unit audit is computed from the graph (Q7).

mod common;

use std::collections::BTreeSet;

use cubecast::core::model::QuadPattern;
use cubecast::core::rdf::RdfStore;
use mm_knowledge_frame::{
    activation::ActivationService, audit, audit_from_quads, claim_quads, model_quads,
    q7_citation_chain, q7_unsupported_units, structure_quads, KnowledgeConfig, Solver,
};

fn knowledge_quads() -> (
    mm_knowledge_frame::SourceModel,
    mm_knowledge_frame::SourceIndex,
    Vec<cubecast::core::model::Quad>,
) {
    let (index, model) = common::published_fixture();
    let task = "task-k1";
    let service = ActivationService::new(KnowledgeConfig::default());
    let bundle = service
        .activate(&model, &index, "How long is ledger retention?")
        .expect("activate");
    let answer = Solver::new().answer("How long is ledger retention?", &bundle, &model);
    let mut quads = model_quads(task, &model);
    quads.extend(structure_quads(task, &model, &index));
    quads.extend(claim_quads(task, &answer));
    (model, index, quads)
}

#[test]
fn citation_chain_reloads_and_audit_uses_q7() {
    let (model, index, quads) = knowledge_quads();
    let expected_citations: usize = model.units.iter().map(|unit| unit.citations.len()).sum();
    assert_eq!(q7_citation_chain(&quads).len(), expected_citations);

    let engine = cubecast::rdf::OxigraphStore::in_memory().expect("store");
    engine.insert(&quads).expect("insert");
    let dumped = engine
        .dump_to_string(cubecast::rdf::RdfFormat::NQuads)
        .expect("dump");
    let fresh = cubecast::rdf::OxigraphStore::in_memory().expect("fresh");
    fresh
        .load_from_slice(
            cubecast::rdf::RdfFormat::NQuads,
            dumped.as_bytes(),
            None,
            None,
        )
        .expect("reload");
    let back = fresh
        .get(QuadPattern {
            subject: None,
            predicate: None,
            object: None,
            graph: Some(mm_knowledge_frame::rdf::task_graph()),
        })
        .expect("read");
    assert_eq!(back.len(), quads.len());
    assert_eq!(q7_citation_chain(&back), q7_citation_chain(&quads));
    assert!(
        q7_unsupported_units(&back, &index.span_ids()).is_empty(),
        "every reloaded unit reaches a live span"
    );

    let graph_audit = audit_from_quads(&back, &index.span_ids());
    let memory_audit = audit(&model, &index);
    assert_eq!(graph_audit.units, memory_audit.units);
    assert_eq!(graph_audit.supported, memory_audit.supported);
    assert_eq!(graph_audit.fully_supported_share(), 1.0);
}

#[test]
fn a_broken_citation_chain_is_reported_by_q7() {
    let (model, index, quads) = knowledge_quads();
    let victim = model.units.first().expect("unit").id.clone();
    let victim_iri = mm_knowledge_frame::rdf::unit_iri("task-k1", &victim);
    // Drop the citation quads that support this unit (simulating a record
    // written without its evidence).
    let kept: Vec<_> = quads
        .into_iter()
        .filter(|quad| {
            let supports_victim = quad.predicate.as_str() == "urn:mm:prim:supportsUnit"
                && matches!(&quad.object, cubecast::core::model::Term::Iri(id) if id.as_str() == victim_iri);
            !supports_victim
        })
        .collect();
    let unsupported = q7_unsupported_units(&kept, &index.span_ids());
    assert_eq!(unsupported, vec![victim.clone()]);
    let report = audit_from_quads(&kept, &index.span_ids());
    assert_eq!(report.unsupported.len(), 1);
    assert!(report.unsupported_share() > 0.0);
}

#[test]
fn model_region_unit_and_claim_records_are_present() {
    let (model, _index, quads) = knowledge_quads();
    let predicates: BTreeSet<&str> = quads
        .iter()
        .map(|quad| quad.predicate.as_str())
        .filter(|predicate| predicate.starts_with("urn:mm:prim:"))
        .collect();
    for required in [
        "urn:mm:prim:type",
        "urn:mm:prim:sourceId",
        "urn:mm:prim:policyVersion",
        "urn:mm:prim:regionTitle",
        "urn:mm:prim:statement",
        "urn:mm:prim:unitKind",
        "urn:mm:prim:negative",
        "urn:mm:prim:citesSpan",
        "urn:mm:prim:quoteHash",
        "urn:mm:prim:claimText",
        "urn:mm:prim:supportedBy",
    ] {
        assert!(predicates.contains(required), "missing {required}");
    }
    let types: BTreeSet<String> = quads
        .iter()
        .filter(|quad| quad.predicate.as_str() == "urn:mm:prim:type")
        .filter_map(|quad| match &quad.object {
            cubecast::core::model::Term::Iri(id) => Some(id.as_str().to_string()),
            _ => None,
        })
        .collect();
    for required in [
        "urn:mm:prim:SourceModel",
        "urn:mm:prim:SourceRegion",
        "urn:mm:prim:KnowledgeUnit",
        "urn:mm:prim:Citation",
        "urn:mm:prim:Claim",
    ] {
        assert!(types.contains(required), "missing type {required}");
    }
    // One model header row, no blank nodes, and the model version is a
    // literal (S2: every subject has a type and a stable IRI).
    let models = quads
        .iter()
        .filter(|quad| quad.predicate.as_str() == "urn:mm:prim:modelVersion")
        .count();
    assert_eq!(models, 1);
    assert!(quads
        .iter()
        .all(|quad| { !matches!(quad.subject, cubecast::core::model::Term::BlankNode(_)) }));
    assert_eq!(
        q7_citation_chain(&quads)
            .iter()
            .filter(|edge| edge.unit_id.is_empty())
            .count(),
        0
    );
    let _ = model;
}
