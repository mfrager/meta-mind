//! P8 RDF increment (§13.18): `SourceModel`, `SourceRegion`,
//! `KnowledgeUnit`, `Citation`, `Claim`.
//!
//! All five land in `urn:mm:graph:prim:task`. Shape coverage reuses the
//! P2–P5 validators (S2: no blank nodes and one type per subject; S12:
//! a record names its owner). The added gate is Q7: the citation chain
//! reloads intact, and the unsupported-unit audit is computed from the
//! graph rather than from the in-memory model.

use std::collections::{BTreeMap, BTreeSet};

use cubecast::core::id::Id;
use cubecast::core::model::{GraphName, Quad, Term};
use serde::{Deserialize, Serialize};

use crate::answer::KnowledgeAnswer;
use crate::model::SourceModel;
use crate::source::{ContentHash, SourceIndex};

/// Task graph for knowledge records (§13.7).
pub const TASK_GRAPH: &str = "urn:mm:graph:prim:task";

fn iri(value: &str) -> Term {
    Term::Iri(Id::new(value).expect("valid IRI"))
}

fn literal(value: &str) -> Term {
    Term::string(value)
}

fn predicate(local: &str) -> Id {
    Id::new(format!("urn:mm:prim:{local}")).expect("valid IRI")
}

fn graph() -> GraphName {
    GraphName::Iri(Id::new(TASK_GRAPH).expect("valid IRI"))
}

/// The graph every knowledge record is written to.
#[must_use]
pub fn task_graph() -> GraphName {
    graph()
}

/// Sanitize an id for an IRI path segment (originals stay as literals).
#[must_use]
pub fn sanitize(id: &str) -> String {
    let mut out = String::new();
    let mut last_dash = true;
    for char in id.chars() {
        if char.is_alphanumeric() {
            out.push(char);
            last_dash = false;
        } else if !last_dash {
            out.push('-');
            last_dash = true;
        }
    }
    out.trim_matches('-').to_string()
}

/// `SourceModel` IRI.
#[must_use]
pub fn model_iri(task: &str, version: &str) -> String {
    format!("urn:mm:knowledge:{task}:model:{}", sanitize(version))
}

/// `SourceRegion` IRI.
#[must_use]
pub fn region_iri(task: &str, region_id: &str) -> String {
    format!("urn:mm:knowledge:{task}:region:{}", sanitize(region_id))
}

/// `KnowledgeUnit` IRI.
#[must_use]
pub fn unit_iri(task: &str, unit_id: &str) -> String {
    format!("urn:mm:knowledge:{task}:unit:{}", sanitize(unit_id))
}

/// `Citation` IRI (one per unit/citation ordinal).
#[must_use]
pub fn citation_iri(task: &str, unit_id: &str, ordinal: usize) -> String {
    format!(
        "urn:mm:knowledge:{task}:citation:{}:{ordinal}",
        sanitize(unit_id)
    )
}

/// `Claim` IRI.
#[must_use]
pub fn claim_iri(task: &str, ordinal: usize) -> String {
    format!("urn:mm:knowledge:{task}:claim:{ordinal}")
}

/// Model header quads.
#[must_use]
pub fn model_quads(task: &str, model: &SourceModel) -> Vec<Quad> {
    let graph = graph();
    let subject = model_iri(task, &model.model_version);
    let mut quads = vec![
        Quad::in_graph(
            iri(&subject),
            predicate("type"),
            iri("urn:mm:prim:SourceModel"),
            graph.clone(),
        ),
        Quad::in_graph(
            iri(&subject),
            predicate("sourceId"),
            literal(&model.source_id),
            graph.clone(),
        ),
        Quad::in_graph(
            iri(&subject),
            predicate("sourceVersion"),
            literal(&model.source_version),
            graph.clone(),
        ),
        Quad::in_graph(
            iri(&subject),
            predicate("sourceHash"),
            literal(&model.source_hash),
            graph.clone(),
        ),
        Quad::in_graph(
            iri(&subject),
            predicate("modelVersion"),
            literal(&model.model_version),
            graph.clone(),
        ),
        Quad::in_graph(
            iri(&subject),
            predicate("policyVersion"),
            literal(&model.policy.version.to_string()),
            graph.clone(),
        ),
        Quad::in_graph(
            iri(&subject),
            predicate("partOfTask"),
            iri(&format!("urn:mm:task:{task}")),
            graph.clone(),
        ),
    ];
    if let Some(commit) = &model.commit {
        quads.push(Quad::in_graph(
            iri(&subject),
            predicate("commitSequence"),
            literal(&commit.sequence.to_string()),
            graph.clone(),
        ));
    }
    quads
}

/// Region, unit, and citation quads for a model.
#[must_use]
pub fn structure_quads(task: &str, model: &SourceModel, index: &SourceIndex) -> Vec<Quad> {
    let graph = graph();
    let model_node = model_iri(task, &model.model_version);
    let mut quads = Vec::new();
    let mut emitted_regions = BTreeSet::new();
    for unit in &model.units {
        let unit_node = unit_iri(task, &unit.id);
        if emitted_regions.insert(unit.region_id.clone()) {
            let region_node = region_iri(task, &unit.region_id);
            quads.push(Quad::in_graph(
                iri(&region_node),
                predicate("type"),
                iri("urn:mm:prim:SourceRegion"),
                graph.clone(),
            ));
            quads.push(Quad::in_graph(
                iri(&region_node),
                predicate("regionId"),
                literal(&unit.region_id),
                graph.clone(),
            ));
            if let Some(region) = index.region(&unit.region_id) {
                quads.push(Quad::in_graph(
                    iri(&region_node),
                    predicate("regionTitle"),
                    literal(&region.title),
                    graph.clone(),
                ));
                quads.push(Quad::in_graph(
                    iri(&region_node),
                    predicate("regionOrdinal"),
                    literal(&region.ordinal.to_string()),
                    graph.clone(),
                ));
            }
            quads.push(Quad::in_graph(
                iri(&region_node),
                predicate("partOfModel"),
                iri(&model_node),
                graph.clone(),
            ));
        }
        quads.push(Quad::in_graph(
            iri(&unit_node),
            predicate("type"),
            iri("urn:mm:prim:KnowledgeUnit"),
            graph.clone(),
        ));
        quads.push(Quad::in_graph(
            iri(&unit_node),
            predicate("unitId"),
            literal(&unit.id),
            graph.clone(),
        ));
        quads.push(Quad::in_graph(
            iri(&unit_node),
            predicate("statement"),
            literal(&unit.statement),
            graph.clone(),
        ));
        quads.push(Quad::in_graph(
            iri(&unit_node),
            predicate("unitKind"),
            literal(unit.kind.as_str()),
            graph.clone(),
        ));
        quads.push(Quad::in_graph(
            iri(&unit_node),
            predicate("unitOrigin"),
            literal(unit.origin.as_str()),
            graph.clone(),
        ));
        quads.push(Quad::in_graph(
            iri(&unit_node),
            predicate("negative"),
            literal(if unit.is_negative() { "true" } else { "false" }),
            graph.clone(),
        ));
        quads.push(Quad::in_graph(
            iri(&unit_node),
            predicate("inRegion"),
            iri(&region_iri(task, &unit.region_id)),
            graph.clone(),
        ));
        quads.push(Quad::in_graph(
            iri(&unit_node),
            predicate("partOfModel"),
            iri(&model_node),
            graph.clone(),
        ));
        for (ordinal, citation) in unit.citations.iter().enumerate() {
            let citation_node = citation_iri(task, &unit.id, ordinal);
            quads.push(Quad::in_graph(
                iri(&citation_node),
                predicate("type"),
                iri("urn:mm:prim:Citation"),
                graph.clone(),
            ));
            quads.push(Quad::in_graph(
                iri(&citation_node),
                predicate("citesSpan"),
                literal(&citation.span_id),
                graph.clone(),
            ));
            quads.push(Quad::in_graph(
                iri(&citation_node),
                predicate("quoteHash"),
                literal(&ContentHash::of_text(&citation.quote)),
                graph.clone(),
            ));
            quads.push(Quad::in_graph(
                iri(&citation_node),
                predicate("supportsUnit"),
                iri(&unit_node),
                graph.clone(),
            ));
            quads.push(Quad::in_graph(
                iri(&citation_node),
                predicate("partOfTask"),
                iri(&format!("urn:mm:task:{task}")),
                graph.clone(),
            ));
        }
    }
    quads
}

/// Claim quads for one answer (claim → unit/span support).
#[must_use]
pub fn claim_quads(task: &str, answer: &KnowledgeAnswer) -> Vec<Quad> {
    let graph = graph();
    let mut quads = Vec::new();
    for (ordinal, claim) in answer.claims.iter().enumerate() {
        let node = claim_iri(task, ordinal);
        quads.push(Quad::in_graph(
            iri(&node),
            predicate("type"),
            iri("urn:mm:prim:Claim"),
            graph.clone(),
        ));
        quads.push(Quad::in_graph(
            iri(&node),
            predicate("claimText"),
            literal(&claim.text),
            graph.clone(),
        ));
        for support in &claim.support {
            let value = match support.kind {
                crate::answer::SupportKind::Unit => format!("unit:{}", support.id),
                crate::answer::SupportKind::Span => format!("span:{}", support.id),
            };
            quads.push(Quad::in_graph(
                iri(&node),
                predicate("supportedBy"),
                literal(&value),
                graph.clone(),
            ));
        }
        quads.push(Quad::in_graph(
            iri(&node),
            predicate("partOfTask"),
            iri(&format!("urn:mm:task:{task}")),
            graph.clone(),
        ));
    }
    quads
}

/// One edge of the citation chain (Q7).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct CitationEdge {
    /// Unit IRI.
    pub unit: String,
    /// Unit id literal.
    pub unit_id: String,
    /// Cited span id.
    pub span_id: String,
    /// Stored quote hash.
    pub quote_hash: String,
}

/// Q7: the unit → citation → span chain in a quad set.
#[must_use]
pub fn q7_citation_chain(quads: &[Quad]) -> Vec<CitationEdge> {
    let mut unit_ids: BTreeMap<String, String> = BTreeMap::new();
    for quad in quads {
        if quad.predicate.as_str() == "urn:mm:prim:unitId" {
            if let Term::Literal(literal) = &quad.object {
                unit_ids.insert(subject_str(&quad.subject), literal.value.clone());
            }
        }
    }
    let mut citations: BTreeMap<String, (String, String)> = BTreeMap::new();
    let mut citation_owner: BTreeMap<String, String> = BTreeMap::new();
    for quad in quads {
        let predicate = quad.predicate.as_str();
        if predicate == "urn:mm:prim:citesSpan" {
            if let Term::Literal(literal) = &quad.object {
                citations.entry(subject_str(&quad.subject)).or_default().0 = literal.value.clone();
            }
        } else if predicate == "urn:mm:prim:quoteHash" {
            if let Term::Literal(literal) = &quad.object {
                citations.entry(subject_str(&quad.subject)).or_default().1 = literal.value.clone();
            }
        } else if predicate == "urn:mm:prim:supportsUnit" {
            if let Term::Iri(owner) = &quad.object {
                citation_owner.insert(subject_str(&quad.subject), owner.as_str().to_string());
            }
        }
    }
    let mut edges = Vec::new();
    for (citation, (span_id, quote_hash)) in citations {
        if let Some(unit) = citation_owner.get(&citation) {
            edges.push(CitationEdge {
                unit: unit.clone(),
                unit_id: unit_ids.get(unit).cloned().unwrap_or_default(),
                span_id,
                quote_hash,
            });
        }
    }
    edges.sort();
    edges
}

/// Q7 audit: units whose citation chain does not reach a live span.
#[must_use]
pub fn q7_unsupported_units(quads: &[Quad], span_ids: &BTreeSet<String>) -> Vec<String> {
    let mut units: BTreeMap<String, String> = BTreeMap::new();
    let mut supported: BTreeSet<String> = BTreeSet::new();
    let mut citations: BTreeMap<String, String> = BTreeMap::new();
    let mut owners: BTreeMap<String, String> = BTreeMap::new();
    for quad in quads {
        match quad.predicate.as_str() {
            "urn:mm:prim:unitId" => {
                if let Term::Literal(literal) = &quad.object {
                    units.insert(subject_str(&quad.subject), literal.value.clone());
                }
            }
            "urn:mm:prim:citesSpan" => {
                if let Term::Literal(literal) = &quad.object {
                    citations.insert(subject_str(&quad.subject), literal.value.clone());
                }
            }
            "urn:mm:prim:supportsUnit" => {
                if let Term::Iri(owner) = &quad.object {
                    owners.insert(subject_str(&quad.subject), owner.as_str().to_string());
                }
            }
            _ => {}
        }
    }
    for (citation, span_id) in citations {
        if !span_ids.contains(&span_id) {
            continue;
        }
        if let Some(unit) = owners.get(&citation) {
            supported.insert(unit.clone());
        }
    }
    let mut unsupported: Vec<String> = units
        .iter()
        .filter(|(node, _)| !supported.contains(*node))
        .map(|(_, id)| id.clone())
        .collect();
    unsupported.sort();
    unsupported
}

fn subject_str(subject: &Term) -> String {
    match subject {
        Term::Iri(id) => id.as_str().to_string(),
        Term::Literal(literal) => literal.value.clone(),
        Term::BlankNode(id) => id.clone(),
    }
}
