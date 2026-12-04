//! P9 RDF increment (§13.18): `Need`, `NeedGraph`, `Territory`, `WorkerCard`.
//!
//! All four land in `urn:mm:graph:prim:task`. Shape coverage reuses the
//! P2–P5 validators (S2: every subject typed, no blank nodes; S12: dense
//! `sequence` under a parent). The added gate is Q10/Q11: the demand and
//! activation audit and the open-need list are computed from the graph, not
//! from telemetry logs. Worker activations are written as `Activation`
//! records carrying `prim:demandNeed`, which is what Q10 counts.

use std::collections::{BTreeMap, BTreeSet};

use cubecast::core::id::Id;
use cubecast::core::model::{GraphName, Quad, Term};
use serde::{Deserialize, Serialize};

use crate::card::WorkerCard;
use crate::need::{NeedGraph, Resolution};
use crate::space::TerritoryMap;
use crate::text::sanitize;
use crate::worker::EvidenceUnit;

/// Task graph for navigation records (§13.7).
pub const TASK_GRAPH: &str = "urn:mm:graph:prim:task";

fn iri(value: &str) -> Term {
    Term::Iri(Id::new(value).expect("valid IRI"))
}

fn literal(value: &str) -> Term {
    Term::string(value)
}

fn integer(value: usize) -> Term {
    // A lexical integer literal, as the P5/P8 encoders write counters.
    literal(&value.to_string())
}

fn predicate(local: &str) -> Id {
    Id::new(format!("urn:mm:prim:{local}")).expect("valid IRI")
}

fn graph() -> GraphName {
    GraphName::Iri(Id::new(TASK_GRAPH).expect("valid IRI"))
}

/// The graph every navigation record is written to.
#[must_use]
pub fn task_graph() -> GraphName {
    graph()
}

/// `NeedGraph` IRI.
#[must_use]
pub fn need_graph_iri(task: &str) -> String {
    format!("urn:mm:navigation:{task}:needs")
}

/// `Territory` IRI.
#[must_use]
pub fn territory_iri(task: &str, territory_id: &str) -> String {
    format!(
        "urn:mm:navigation:{task}:territory:{}",
        sanitize(territory_id)
    )
}

/// `WorkerCard` IRI.
#[must_use]
pub fn worker_iri(task: &str, territory_id: &str) -> String {
    format!("urn:mm:navigation:{task}:worker:{}", sanitize(territory_id))
}

/// `Need` IRI.
#[must_use]
pub fn need_iri(task: &str, need_id: &str) -> String {
    format!("urn:mm:navigation:{task}:need:{}", sanitize(need_id))
}

/// `Evidence` IRI for one navigation evidence unit.
#[must_use]
pub fn evidence_iri(task: &str, evidence_id: &str) -> String {
    format!("urn:mm:navigation:{task}:ev:{}", sanitize(evidence_id))
}

/// `Activation` IRI for one routing.
#[must_use]
pub fn activation_iri(task: &str, routing: u32) -> String {
    format!("urn:mm:navigation:{task}:node:{routing}")
}

/// Territory and WorkerCard quads: the interface routing read.
#[must_use]
pub fn territory_quads(task: &str, map: &TerritoryMap, cards: &[WorkerCard]) -> Vec<Quad> {
    let graph = graph();
    let task_iri = format!("urn:mm:task:{task}");
    let mut quads = Vec::new();
    for territory in &map.territories {
        let subject = territory_iri(task, &territory.id);
        for (predicate_name, object) in [
            ("type", iri("urn:mm:prim:Territory")),
            ("name", literal(&territory.key)),
            ("contentHash", literal(&territory.content_hash)),
            ("partOfTask", iri(&task_iri)),
            ("byteSize", integer(territory.size)),
            ("description", literal(&territory.description)),
            ("sequence", integer(territory.ordinal as usize)),
            ("versionLabel", literal(&map.version)),
        ] {
            quads.push(Quad::in_graph(
                iri(&subject),
                predicate(predicate_name),
                object,
                graph.clone(),
            ));
        }
    }
    for card in cards {
        let subject = worker_iri(task, &card.territory_id);
        for (predicate_name, object) in [
            ("type", iri("urn:mm:prim:WorkerCard")),
            ("description", literal(&card.description)),
            ("partOfTask", iri(&task_iri)),
            ("inTerritory", iri(&territory_iri(task, &card.territory_id))),
            ("byteSize", integer(card.size)),
        ] {
            quads.push(Quad::in_graph(
                iri(&subject),
                predicate(predicate_name),
                object,
                graph.clone(),
            ));
        }
        for topic in &card.topics {
            quads.push(Quad::in_graph(
                iri(&subject),
                predicate("topic"),
                literal(topic),
                graph.clone(),
            ));
        }
        for entity in &card.searchable_entities {
            quads.push(Quad::in_graph(
                iri(&subject),
                predicate("searchableEntity"),
                literal(entity),
                graph.clone(),
            ));
        }
    }
    quads
}

/// NeedGraph, Need, and Evidence quads.
#[must_use]
pub fn need_quads(task: &str, graph_state: &NeedGraph, evidence: &[EvidenceUnit]) -> Vec<Quad> {
    let graph = graph();
    let task_iri = format!("urn:mm:task:{task}");
    let graph_node = need_graph_iri(task);
    let mut quads = vec![
        Quad::in_graph(
            iri(&graph_node),
            predicate("type"),
            iri("urn:mm:prim:NeedGraph"),
            graph.clone(),
        ),
        Quad::in_graph(
            iri(&graph_node),
            predicate("partOfTask"),
            iri(&task_iri),
            graph.clone(),
        ),
        Quad::in_graph(
            iri(&graph_node),
            predicate("initialDemand"),
            integer(graph_state.initial_demand),
            graph.clone(),
        ),
        Quad::in_graph(
            iri(&graph_node),
            predicate("name"),
            literal(&graph_state.task),
            graph.clone(),
        ),
    ];
    for need in &graph_state.needs {
        let subject = need_iri(task, &need.id);
        quads.push(Quad::in_graph(
            iri(&graph_node),
            predicate("hasNeed"),
            iri(&subject),
            graph.clone(),
        ));
        for (predicate_name, object) in [
            ("type", iri("urn:mm:prim:Need")),
            ("needId", literal(&need.id)),
            ("description", literal(&need.description)),
            ("resolution", iri(need.resolution.term_iri())),
            ("sequence", integer(need.sequence as usize)),
            ("partOfTask", iri(&task_iri)),
            ("attempt", integer(need.routings())),
        ] {
            quads.push(Quad::in_graph(
                iri(&subject),
                predicate(predicate_name),
                object,
                graph.clone(),
            ));
        }
        if need.required {
            quads.push(Quad::in_graph(
                iri(&subject),
                predicate("required"),
                literal("true"),
                graph.clone(),
            ));
        }
        for dependency in &need.dependencies {
            quads.push(Quad::in_graph(
                iri(&subject),
                predicate("dependsOn"),
                iri(&need_iri(task, dependency)),
                graph.clone(),
            ));
        }
        for id in &need.evidence {
            quads.push(Quad::in_graph(
                iri(&subject),
                predicate("resolutionEvidence"),
                iri(&evidence_iri(task, id)),
                graph.clone(),
            ));
        }
    }
    let mut owner: BTreeMap<&str, &str> = BTreeMap::new();
    for need in &graph_state.needs {
        for id in &need.evidence {
            owner.entry(id.as_str()).or_insert(need.id.as_str());
        }
    }
    for unit in evidence {
        let subject = evidence_iri(task, &unit.id);
        quads.push(Quad::in_graph(
            iri(&subject),
            predicate("type"),
            iri("urn:mm:prim:Evidence"),
            graph.clone(),
        ));
        quads.push(Quad::in_graph(
            iri(&subject),
            predicate("partOfTask"),
            iri(&task_iri),
            graph.clone(),
        ));
        quads.push(Quad::in_graph(
            iri(&subject),
            predicate("evidenceText"),
            literal(&unit.text),
            graph.clone(),
        ));
        quads.push(Quad::in_graph(
            iri(&subject),
            predicate("evidenceProvenance"),
            literal(unit.provenance.as_str()),
            graph.clone(),
        ));
        quads.push(Quad::in_graph(
            iri(&subject),
            predicate("evidenceSource"),
            iri("urn:mm:prim:sourceExternalService"),
            graph.clone(),
        ));
        quads.push(Quad::in_graph(
            iri(&subject),
            predicate("evidenceResult"),
            iri("urn:mm:prim:resultPass"),
            graph.clone(),
        ));
        if let Some(need) = owner.get(unit.id.as_str()) {
            quads.push(Quad::in_graph(
                iri(&subject),
                predicate("subjectNeed"),
                iri(&need_iri(task, need)),
                graph.clone(),
            ));
        }
        if unit.provenance == crate::worker::Provenance::Territory {
            quads.push(Quad::in_graph(
                iri(&subject),
                predicate("inTerritory"),
                iri(&territory_iri(task, &unit.territory)),
                graph.clone(),
            ));
        }
    }
    quads
}

/// Activation records: one per routing, carrying `demandNeed` (Q10).
#[must_use]
pub fn activation_quads(task: &str, graph_state: &NeedGraph) -> Vec<Quad> {
    let graph = graph();
    let task_iri = format!("urn:mm:task:{task}");
    let mut quads = Vec::new();
    for need in &graph_state.needs {
        for attempt in &need.attempts {
            let subject = activation_iri(task, attempt.routing);
            quads.push(Quad::in_graph(
                iri(&subject),
                predicate("type"),
                iri("urn:mm:prim:Activation"),
                graph.clone(),
            ));
            quads.push(Quad::in_graph(
                iri(&subject),
                predicate("partOfTask"),
                iri(&task_iri),
                graph.clone(),
            ));
            quads.push(Quad::in_graph(
                iri(&subject),
                predicate("demandNeed"),
                iri(&need_iri(task, &need.id)),
                graph.clone(),
            ));
            quads.push(Quad::in_graph(
                iri(&subject),
                predicate("routingIndex"),
                integer(attempt.routing as usize),
                graph.clone(),
            ));
            quads.push(Quad::in_graph(
                iri(&subject),
                predicate("activationState"),
                iri("urn:mm:prim:stateDone"),
                graph.clone(),
            ));
            if !attempt.territory.is_empty() && attempt.territory != "fallback" {
                quads.push(Quad::in_graph(
                    iri(&subject),
                    predicate("inTerritory"),
                    iri(&territory_iri(task, &attempt.territory)),
                    graph.clone(),
                ));
            }
        }
    }
    quads
}

/// Q10 result: demand versus activation, computed from quads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DemandAudit {
    /// `D(q)`.
    pub demand: usize,
    /// `K(q)`: activation records.
    pub routings: usize,
    /// `|A_q|`: distinct territories activated.
    pub workers: usize,
    /// Routings per need IRI.
    pub per_need: BTreeMap<String, usize>,
    /// Bound or structure violations.
    pub violations: Vec<String>,
}

impl DemandAudit {
    /// `|A_q| ≤ K(q) ≤ ρD(q)` and a dense need sequence.
    #[must_use]
    pub fn inequality_holds(&self, rho: usize) -> bool {
        self.violations.is_empty()
            && self.workers <= self.routings
            && self.routings <= self.demand.saturating_mul(rho.max(1))
    }
}

fn object_iri(term: &Term) -> Option<String> {
    match term {
        Term::Iri(id) => Some(id.as_str().to_string()),
        _ => None,
    }
}

fn object_int(term: &Term) -> Option<usize> {
    match term {
        Term::Literal(literal) => literal.value.parse().ok(),
        _ => None,
    }
}

fn subject_iri(term: &Term) -> Option<String> {
    match term {
        Term::Iri(id) => Some(id.as_str().to_string()),
        _ => None,
    }
}

/// Q10: demand/activation audit from the graph.
#[must_use]
pub fn q10_demand_audit(quads: &[Quad], rho: usize) -> DemandAudit {
    let mut initial_demand: Option<usize> = None;
    let mut need_order: Vec<String> = Vec::new();
    let mut activation_need: BTreeMap<String, String> = BTreeMap::new();
    let mut sequences: BTreeMap<String, usize> = BTreeMap::new();
    let mut territories: BTreeSet<String> = BTreeSet::new();
    let mut violations = Vec::new();

    // Pass 1: the graph's needs and the demand each activation names.
    for quad in quads {
        let predicate = quad.predicate.as_str();
        let subject = subject_iri(&quad.subject);
        match predicate {
            "urn:mm:prim:initialDemand" => initial_demand = object_int(&quad.object),
            "urn:mm:prim:hasNeed" => {
                if let Some(need) = object_iri(&quad.object) {
                    need_order.push(need);
                }
            }
            "urn:mm:prim:demandNeed" => {
                if let (Some(activation), Some(need)) = (subject, object_iri(&quad.object)) {
                    activation_need.insert(activation, need);
                }
            }
            _ => {}
        }
    }
    let registered: BTreeSet<&str> = need_order.iter().map(String::as_str).collect();

    // Pass 2: order, resolution, and the territory each activation used.
    for quad in quads {
        let predicate = quad.predicate.as_str();
        let subject = subject_iri(&quad.subject);
        if predicate == "urn:mm:prim:sequence" {
            if let (Some(subject), Some(sequence)) = (subject, object_int(&quad.object)) {
                if registered.contains(subject.as_str()) {
                    sequences.insert(subject, sequence);
                }
            }
        } else if predicate == "urn:mm:prim:inTerritory" {
            if let (Some(subject), Some(territory)) = (subject, object_iri(&quad.object)) {
                if activation_need.contains_key(&subject) && territory.contains(":territory:") {
                    territories.insert(territory);
                }
            }
        }
    }

    let mut per_need: BTreeMap<String, usize> = BTreeMap::new();
    for need in activation_need.values() {
        *per_need.entry(need.clone()).or_insert(0) += 1;
    }
    for (need, count) in &per_need {
        if !registered.contains(need.as_str()) {
            violations.push(format!("activation demands unregistered need {need}"));
        }
        if *count > rho.max(1) {
            violations.push(format!(
                "need {need} has {count} routings (rho = {})",
                rho.max(1)
            ));
        }
    }
    let demand = initial_demand.unwrap_or(need_order.len());
    let routings = activation_need.len();
    let workers = territories.len();
    if workers > routings {
        violations.push(format!("{workers} workers exceed {routings} routings"));
    }
    if routings > demand.saturating_mul(rho.max(1)) {
        violations.push(format!(
            "{routings} routings exceed rho*demand {}",
            demand.saturating_mul(rho.max(1))
        ));
    }
    // S12's ordering rule for the graph's children.
    for (expected, need) in need_order.iter().enumerate() {
        match sequences.get(need) {
            Some(sequence) if *sequence == expected => {}
            Some(sequence) => {
                violations.push(format!(
                    "need {need} has sequence {sequence}, expected {expected}"
                ));
                break;
            }
            None => {}
        }
    }

    DemandAudit {
        demand,
        routings,
        workers,
        per_need,
        violations,
    }
}

/// Q11: needs that are not resolved, in sequence order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredNeed {
    /// Need IRI.
    pub iri: String,
    /// `needId` literal.
    pub id: String,
    /// Description.
    pub description: String,
    /// Resolution.
    pub resolution: Resolution,
    /// Graph sequence.
    pub sequence: u32,
    /// Resolution evidence IRIs.
    pub evidence: Vec<String>,
}

/// Q11: unresolved/partial needs from the graph.
#[must_use]
pub fn q11_open_needs(quads: &[Quad]) -> Vec<StoredNeed> {
    #[derive(Default)]
    struct Row {
        id: String,
        description: String,
        resolution: Option<Resolution>,
        sequence: u32,
        evidence: Vec<String>,
    }
    let mut rows: BTreeMap<String, Row> = BTreeMap::new();
    for quad in quads {
        let Some(subject) = subject_iri(&quad.subject) else {
            continue;
        };
        let predicate = quad.predicate.as_str();
        let row = rows.entry(subject.clone()).or_default();
        match predicate {
            "urn:mm:prim:needId" => {
                if let Term::Literal(literal) = &quad.object {
                    row.id = literal.value.clone();
                }
            }
            "urn:mm:prim:description" => {
                if let Term::Literal(literal) = &quad.object {
                    row.description = literal.value.clone();
                }
            }
            "urn:mm:prim:resolution" => {
                if let Some(iri) = object_iri(&quad.object) {
                    row.resolution = Resolution::from_term_iri(&iri);
                }
            }
            "urn:mm:prim:sequence" => {
                if let Some(sequence) = object_int(&quad.object) {
                    row.sequence = u32::try_from(sequence).unwrap_or(u32::MAX);
                }
            }
            "urn:mm:prim:resolutionEvidence" => {
                if let Some(iri) = object_iri(&quad.object) {
                    row.evidence.push(iri);
                }
            }
            _ => {}
        }
    }
    let mut open: Vec<StoredNeed> = rows
        .into_iter()
        .filter_map(|(iri, row)| {
            let resolution = row.resolution?;
            if row.id.is_empty() || resolution == Resolution::Resolved {
                return None;
            }
            Some(StoredNeed {
                iri,
                id: row.id,
                description: row.description,
                resolution,
                sequence: row.sequence,
                evidence: row.evidence,
            })
        })
        .collect();
    open.sort_by_key(|need| need.sequence);
    open
}
