//! P4 RDF increment (§13.18): `Evidence`, `VerificationReport`,
//! `ObservedFailure`, `Implication`, `Guidance`.
//!
//! All five land in `urn:mm:graph:prim:task` (task-scoped records). Shape
//! coverage: S14 (evidence has exactly one subject predicate; source and
//! result are declared individuals), S15 (report evidence is in the same
//! task; verdict is a declared individual), S16 (implication targets exist:
//! activation in the same task, version in the catalog), S17 (guidance
//! target is an activation in the same task). Q7 (evidence about an
//! artifact/component/need) runs over this graph.

use cubecast::core::id::Id;
use cubecast::core::model::{GraphName, Quad, Term};

use mm_primitive_core::{Evidence, EvidenceResult, EvidenceSource};

use crate::attribution::Certainty;
use crate::report::{verdict_name, StoredReport};

/// Task graph: verification records.
pub const TASK_GRAPH: &str = "urn:mm:graph:prim:task";

const RDF_TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";

fn iri(value: &str) -> Term {
    Term::Iri(Id::new(value).expect("valid IRI"))
}

fn literal(value: &str) -> Term {
    Term::string(value)
}

fn predicate(local: &str) -> Id {
    Id::new(format!("urn:mm:{local}")).expect("valid IRI")
}

fn graph() -> GraphName {
    GraphName::Iri(Id::new(TASK_GRAPH).expect("valid IRI"))
}

/// Declared source individual name.
#[must_use]
pub fn source_name(source: EvidenceSource) -> &'static str {
    match source {
        EvidenceSource::Compiler => "compiler",
        EvidenceSource::TestRunner => "test_runner",
        EvidenceSource::Runtime => "runtime",
        EvidenceSource::ExternalService => "external_service",
        EvidenceSource::SchemaValidator => "schema_validator",
        EvidenceSource::ModelAssessment => "model_assessment",
        EvidenceSource::HumanApproval => "human_approval",
        EvidenceSource::Diff => "diff",
    }
}

/// Declared result individual name.
#[must_use]
pub fn result_name(result: EvidenceResult) -> &'static str {
    match result {
        EvidenceResult::Pass => "pass",
        EvidenceResult::Fail => "fail",
        EvidenceResult::Warning => "warning",
        EvidenceResult::Inconclusive => "inconclusive",
    }
}

/// Project one evidence record (S14: exactly one subject predicate;
/// source/result are declared individuals).
#[must_use]
pub fn evidence_quads(evidence: &Evidence) -> Vec<Quad> {
    let graph = graph();
    let subject =
        Term::Iri(Id::new(format!("urn:mm:evidence:{}", evidence.id.0)).expect("valid IRI"));
    let mut quads = vec![
        Quad::in_graph(
            subject.clone(),
            predicate("type"),
            iri("urn:mm:Evidence"),
            graph.clone(),
        ),
        Quad::in_graph(
            subject.clone(),
            predicate("task"),
            iri(&format!("urn:mm:task:{}", evidence.task_id.as_string())),
            graph.clone(),
        ),
        Quad::in_graph(
            subject.clone(),
            predicate("subject"),
            literal(&evidence.subject.subject),
            graph.clone(),
        ),
        Quad::in_graph(
            subject.clone(),
            predicate("source"),
            iri(&format!("urn:mm:source:{}", source_name(evidence.source))),
            graph.clone(),
        ),
        Quad::in_graph(
            subject.clone(),
            predicate("result"),
            iri(&format!("urn:mm:result:{}", result_name(evidence.result))),
            graph.clone(),
        ),
    ];
    if let Some(command) = &evidence.command {
        quads.push(Quad::in_graph(
            subject.clone(),
            predicate("command"),
            literal(command),
            graph.clone(),
        ));
    }
    if let Some(exit) = evidence.exit_code {
        quads.push(Quad::in_graph(
            subject.clone(),
            predicate("exitCode"),
            literal(&exit.to_string()),
            graph.clone(),
        ));
    }
    quads.push(Quad::in_graph(
        subject,
        Id::new(RDF_TYPE).expect("valid IRI"),
        iri("urn:mm:Evidence"),
        graph,
    ));
    quads
}

/// Project one stored report with its failures, implications, and guidance
/// (S15–S17: same-task scoping; verdict declared; implication/guidance
/// targets are task-scoped activations).
#[must_use]
pub fn report_quads(report: &StoredReport) -> Vec<Quad> {
    let graph = graph();
    let task_iri = format!("urn:mm:task:{}", report.task.as_string());
    let subject = Term::Iri(Id::new(format!("urn:mm:report:{}", report.id.0)).expect("valid IRI"));
    let mut quads = vec![
        Quad::in_graph(
            subject.clone(),
            predicate("type"),
            iri("urn:mm:VerificationReport"),
            graph.clone(),
        ),
        Quad::in_graph(
            subject.clone(),
            predicate("task"),
            iri(&task_iri),
            graph.clone(),
        ),
        Quad::in_graph(
            subject.clone(),
            predicate("verdict"),
            iri(&format!(
                "urn:mm:verdict:{}",
                verdict_name(report.core.verdict)
            )),
            graph.clone(),
        ),
        Quad::in_graph(
            subject.clone(),
            predicate("profile"),
            literal(report.profile.name()),
            graph.clone(),
        ),
    ];
    for id in &report.core.evidence {
        quads.push(Quad::in_graph(
            subject.clone(),
            predicate("evidence"),
            iri(&format!("urn:mm:evidence:{id}", id = id.0)),
            graph.clone(),
        ));
    }
    for failure in &report.observed {
        let failure_subject = Term::Iri(
            Id::new(format!(
                "urn:mm:failure:{}:{}",
                report.id.0, failure.criterion
            ))
            .expect("valid IRI"),
        );
        quads.push(Quad::in_graph(
            failure_subject.clone(),
            predicate("type"),
            iri("urn:mm:ObservedFailure"),
            graph.clone(),
        ));
        quads.push(Quad::in_graph(
            failure_subject.clone(),
            predicate("task"),
            iri(&task_iri),
            graph.clone(),
        ));
        quads.push(Quad::in_graph(
            failure_subject.clone(),
            predicate("artifact"),
            literal(&failure.artifact),
            graph.clone(),
        ));
        quads.push(Quad::in_graph(
            failure_subject.clone(),
            predicate("criterion"),
            literal(&failure.criterion),
            graph.clone(),
        ));
        quads.push(Quad::in_graph(
            failure_subject.clone(),
            predicate("certainty"),
            literal(match failure.certainty {
                Certainty::Direct => "direct",
                Certainty::Suspected => "suspected",
            }),
            graph.clone(),
        ));
        quads.push(Quad::in_graph(
            failure_subject.clone(),
            predicate("ofReport"),
            subject.clone(),
            graph.clone(),
        ));
        // Implication: failure → primitive with certainty (S16).
        for implicated in failure.implicated() {
            let implication = Term::Iri(
                Id::new(format!(
                    "urn:mm:implication:{}:{}",
                    report.id.0,
                    implicated.id.as_string()
                ))
                .expect("valid IRI"),
            );
            quads.push(Quad::in_graph(
                implication.clone(),
                predicate("type"),
                iri("urn:mm:Implication"),
                graph.clone(),
            ));
            quads.push(Quad::in_graph(
                implication.clone(),
                predicate("task"),
                iri(&task_iri),
                graph.clone(),
            ));
            quads.push(Quad::in_graph(
                implication.clone(),
                predicate("ofFailure"),
                failure_subject.clone(),
                graph.clone(),
            ));
            quads.push(Quad::in_graph(
                implication.clone(),
                predicate("primitive"),
                iri(&format!("urn:mm:primitive:{}", implicated.id.as_string())),
                graph.clone(),
            ));
            quads.push(Quad::in_graph(
                implication.clone(),
                predicate("certainty"),
                literal(&implicated.certainty),
                graph.clone(),
            ));
        }
    }
    // Guidance records (S17: target scoped to the task via the report).
    for (index, guidance) in report.core.guidance.iter().enumerate() {
        let guidance_subject = Term::Iri(
            Id::new(format!("urn:mm:guidance:{}:{index}", report.id.0)).expect("valid IRI"),
        );
        quads.push(Quad::in_graph(
            guidance_subject.clone(),
            predicate("type"),
            iri("urn:mm:Guidance"),
            graph.clone(),
        ));
        quads.push(Quad::in_graph(
            guidance_subject.clone(),
            predicate("task"),
            iri(&task_iri),
            graph.clone(),
        ));
        quads.push(Quad::in_graph(
            guidance_subject.clone(),
            predicate("action"),
            literal(&guidance.action),
            graph.clone(),
        ));
        for target in &guidance.targets {
            quads.push(Quad::in_graph(
                guidance_subject.clone(),
                predicate("target"),
                literal(target),
                graph.clone(),
            ));
        }
        quads.push(Quad::in_graph(
            guidance_subject.clone(),
            predicate("ofReport"),
            subject.clone(),
            graph.clone(),
        ));
    }
    quads.push(Quad::in_graph(
        subject,
        Id::new(RDF_TYPE).expect("valid IRI"),
        iri("urn:mm:VerificationReport"),
        graph,
    ));
    quads
}

/// Decode evidence subjects cited by a report's quads (reload path: every
/// `evidence` link must resolve to an `Evidence` subject in the same set).
/// Link objects are IRIs by construction; a literal object (hand-written
/// data) is accepted too.
#[must_use]
pub fn report_evidence_links(quads: &[Quad], report_id: &str) -> Vec<String> {
    let marker = format!("urn:mm:report:{report_id}");
    quads
        .iter()
        .filter(|quad| {
            matches!(&quad.subject, Term::Iri(id) if id.as_str() == marker)
                && quad.predicate.as_str() == "urn:mm:evidence"
        })
        .filter_map(|quad| match &quad.object {
            Term::Iri(id) => Some(id.as_str().to_string()),
            Term::Literal(literal) => Some(literal.value.clone()),
            Term::BlankNode(_) => None,
        })
        .filter_map(|object| object.strip_prefix("urn:mm:evidence:").map(str::to_string))
        .collect()
}
