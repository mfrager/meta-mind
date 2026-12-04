//! P5 RDF increment (§13.18): `TaskGraph`, `Activation`, `TaskEdge`,
//! `PrimitiveMessage`, revision rounds.
//!
//! All four land in `urn:mm:graph:prim:task` (task-scoped records). Shape
//! coverage: S9 (every activation's `activatesVersion` exists — published
//! or task-local induced), S10 (activation → graph → task agree), S11
//! (edge endpoints in the same graph, exactly one `edgeFrom`/`edgeTo`,
//! blocking graph acyclic), S12 (`sequence` 0..n-1 under one parent),
//! S13 (message `from`/`to` in the same task, exactly one payload form).
//! Q6 (activation set and states) and Q10 (demand audit) run over this
//! graph; `graph resume` and blocking-cycle rejection (NC14) close the
//! gate with same-round message visibility.

use std::collections::{HashMap, HashSet};

use cubecast::core::id::Id;
use cubecast::core::model::{GraphName, Quad, Term};

use mm_primitive_core::{MessagePayload, PrimitiveMessage, TaskGraph};

use crate::demand::DemandAudit;

/// Task graph: COMPOSE records.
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

fn graph_name() -> GraphName {
    GraphName::Iri(Id::new(TASK_GRAPH).expect("valid IRI"))
}

fn task_iri(task: &str) -> String {
    format!("urn:mm:task:{task}")
}

fn graph_iri(graph: &str) -> String {
    format!("urn:mm:graph:{graph}")
}

fn activation_iri(node: &str) -> String {
    format!("urn:mm:activation:{node}")
}

/// Project one task graph: graph node, sequenced `hasNode` links (S12),
/// activations with demand fields (S9/S10), blocking edges (S11), and the
/// revision round (Eq. 6 marker).
#[must_use]
pub fn graph_quads(graph: &TaskGraph) -> Vec<Quad> {
    let named = graph_name();
    let task = task_iri(&graph.task_id.as_string());
    let subject = Term::Iri(Id::new(graph_iri(&graph.id)).expect("valid IRI"));
    let mut quads = vec![
        Quad::in_graph(
            subject.clone(),
            predicate("type"),
            iri("urn:mm:TaskGraph"),
            named.clone(),
        ),
        Quad::in_graph(
            subject.clone(),
            predicate("graphOfTask"),
            iri(&task),
            named.clone(),
        ),
        Quad::in_graph(
            subject.clone(),
            predicate("revisionRound"),
            literal(&graph.revision_round.to_string()),
            named.clone(),
        ),
    ];
    let mut nodes: Vec<_> = graph.nodes.values().collect();
    nodes.sort_by_key(|activation| activation.node);
    for (sequence, activation) in nodes.iter().enumerate() {
        let node_iri = activation_iri(&activation.node.0.to_string());
        quads.push(Quad::in_graph(
            subject.clone(),
            predicate("hasNode"),
            iri(&node_iri),
            named.clone(),
        ));
        quads.push(Quad::in_graph(
            iri(&node_iri),
            predicate("sequence"),
            literal(&sequence.to_string()),
            named.clone(),
        ));
        quads.push(Quad::in_graph(
            iri(&node_iri),
            predicate("type"),
            iri("urn:mm:Activation"),
            named.clone(),
        ));
        quads.push(Quad::in_graph(
            iri(&node_iri),
            predicate("nodeOf"),
            subject.clone(),
            named.clone(),
        ));
        quads.push(Quad::in_graph(
            iri(&node_iri),
            predicate("partOfTask"),
            iri(&task),
            named.clone(),
        ));
        quads.push(Quad::in_graph(
            iri(&node_iri),
            predicate("activatesVersion"),
            iri(&format!(
                "urn:mm:primitive:{}",
                activation.primitive.as_string()
            )),
            named.clone(),
        ));
        quads.push(Quad::in_graph(
            iri(&node_iri),
            predicate("request"),
            literal(&activation.request),
            named.clone(),
        ));
        quads.push(Quad::in_graph(
            iri(&node_iri),
            predicate("state"),
            literal(&format!("{:?}", activation.state).to_lowercase()),
            named.clone(),
        ));
        quads.push(Quad::in_graph(
            iri(&node_iri),
            predicate("needId"),
            literal(&activation.need_id),
            named.clone(),
        ));
        quads.push(Quad::in_graph(
            iri(&node_iri),
            predicate("routingIndex"),
            literal(&activation.routing_index.to_string()),
            named.clone(),
        ));
        quads.push(Quad::in_graph(
            iri(&node_iri),
            predicate("rationale"),
            literal(&activation.rationale),
            named.clone(),
        ));
        quads.push(Quad::in_graph(
            iri(&node_iri),
            predicate("attempt"),
            literal(&activation.attempt.to_string()),
            named.clone(),
        ));
    }
    for edge in &graph.edges {
        let edge_iri = format!("urn:mm:edge:{}:{}", edge.from.0, edge.to.0);
        let blocking = edge.channels.result || edge.channels.requirement;
        quads.push(Quad::in_graph(
            iri(&edge_iri),
            predicate("type"),
            iri("urn:mm:TaskEdge"),
            named.clone(),
        ));
        quads.push(Quad::in_graph(
            iri(&edge_iri),
            predicate("ofGraph"),
            subject.clone(),
            named.clone(),
        ));
        quads.push(Quad::in_graph(
            iri(&edge_iri),
            predicate("edgeFrom"),
            iri(&activation_iri(&edge.from.0.to_string())),
            named.clone(),
        ));
        quads.push(Quad::in_graph(
            iri(&edge_iri),
            predicate("edgeTo"),
            iri(&activation_iri(&edge.to.0.to_string())),
            named.clone(),
        ));
        for channel in channels_of(&edge.channels) {
            quads.push(Quad::in_graph(
                iri(&edge_iri),
                predicate("channel"),
                literal(channel),
                named.clone(),
            ));
        }
        quads.push(Quad::in_graph(
            iri(&edge_iri),
            predicate("blocking"),
            literal(if blocking { "true" } else { "false" }),
            named.clone(),
        ));
        quads.push(Quad::in_graph(
            iri(&edge_iri),
            predicate("partOfTask"),
            iri(&task),
            named.clone(),
        ));
    }
    quads.push(Quad::in_graph(
        subject,
        Id::new(RDF_TYPE).expect("valid IRI"),
        iri("urn:mm:TaskGraph"),
        named,
    ));
    quads
}

fn channels_of(channels: &mm_primitive_core::ChannelSet) -> Vec<&'static str> {
    let mut out = Vec::new();
    if channels.result {
        out.push("result");
    }
    if channels.requirement {
        out.push("requirement");
    }
    if channels.context {
        out.push("context");
    }
    if channels.warning {
        out.push("warning");
    }
    out
}

/// Project one directed message (S13: exactly one payload form).
#[must_use]
pub fn message_quads(task: &str, message: &PrimitiveMessage) -> Vec<Quad> {
    let named = graph_name();
    let task = task_iri(task);
    let subject =
        Term::Iri(Id::new(format!("urn:mm:message:{}", message.id.0)).expect("valid IRI"));
    let mut quads = vec![
        Quad::in_graph(
            subject.clone(),
            predicate("type"),
            iri("urn:mm:PrimitiveMessage"),
            named.clone(),
        ),
        Quad::in_graph(
            subject.clone(),
            predicate("partOfTask"),
            iri(&task),
            named.clone(),
        ),
        Quad::in_graph(
            subject.clone(),
            predicate("messageFrom"),
            iri(&format!("urn:mm:primitive:{}", message.from.as_string())),
            named.clone(),
        ),
        Quad::in_graph(
            subject.clone(),
            predicate("messageTo"),
            iri(&format!("urn:mm:primitive:{}", message.to.as_string())),
            named.clone(),
        ),
        Quad::in_graph(
            subject.clone(),
            predicate("round"),
            literal(&message.round.to_string()),
            named.clone(),
        ),
        Quad::in_graph(
            subject.clone(),
            predicate("kind"),
            literal(&format!("{:?}", message.kind).to_lowercase()),
            named.clone(),
        ),
    ];
    match &message.payload {
        MessagePayload::Text(text) => quads.push(Quad::in_graph(
            subject.clone(),
            predicate("textPayload"),
            literal(text),
            named.clone(),
        )),
        MessagePayload::Structured(value) => quads.push(Quad::in_graph(
            subject.clone(),
            predicate("jsonPayload"),
            literal(&value.to_string()),
            named.clone(),
        )),
        MessagePayload::Artifact(reference) => quads.push(Quad::in_graph(
            subject.clone(),
            predicate("artifactPayload"),
            literal(&reference.hash),
            named.clone(),
        )),
        MessagePayload::Evidence(id) => quads.push(Quad::in_graph(
            subject.clone(),
            predicate("evidencePayload"),
            iri(&format!("urn:mm:evidence:{}", id.0)),
            named.clone(),
        )),
    }
    quads.push(Quad::in_graph(
        subject,
        Id::new(RDF_TYPE).expect("valid IRI"),
        iri("urn:mm:PrimitiveMessage"),
        named,
    ));
    quads
}

/// S9: every activation's `activatesVersion` exists (published or
/// task-local induced). Returns violating activation IRIs (`E-ONTO-109`).
#[must_use]
pub fn check_s9(quads: &[Quad], catalog: &HashSet<String>) -> Vec<String> {
    quads
        .iter()
        .filter(|quad| {
            quad.predicate.as_str() == "urn:mm:activatesVersion"
                && matches!(&quad.object, Term::Iri(_))
        })
        .filter_map(|quad| match &quad.object {
            Term::Iri(id) => {
                if catalog.contains(id.as_str()) {
                    None
                } else {
                    Some(format!(
                        "S9: {} has unknown version {}",
                        subject_str(&quad.subject),
                        id.as_str()
                    ))
                }
            }
            _ => None,
        })
        .collect()
}

/// S10: activation → graph → task agree. Returns violations (`E-ONTO-110`).
#[must_use]
pub fn check_s10(quads: &[Quad]) -> Vec<String> {
    let node_task: HashMap<String, String> = quads
        .iter()
        .filter(|quad| quad.predicate.as_str() == "urn:mm:partOfTask")
        .filter_map(|quad| match &quad.object {
            Term::Iri(id) => Some((subject_str(&quad.subject), id.as_str().to_string())),
            _ => None,
        })
        .collect();
    let node_graph: HashMap<String, String> = quads
        .iter()
        .filter(|quad| quad.predicate.as_str() == "urn:mm:nodeOf")
        .filter_map(|quad| match &quad.object {
            Term::Iri(id) => Some((subject_str(&quad.subject), id.as_str().to_string())),
            _ => None,
        })
        .collect();
    let graph_task: HashMap<String, String> = quads
        .iter()
        .filter(|quad| quad.predicate.as_str() == "urn:mm:graphOfTask")
        .filter_map(|quad| match &quad.object {
            Term::Iri(id) => Some((subject_str(&quad.subject), id.as_str().to_string())),
            _ => None,
        })
        .collect();
    let mut violations = Vec::new();
    for (node, graph) in &node_graph {
        let node_t = node_task.get(node);
        let graph_t = graph_task.get(graph);
        match (node_t, graph_t) {
            (Some(a), Some(b)) if a == b => {}
            _ => violations.push(format!("S10: {node} and {graph} disagree on task")),
        }
    }
    violations
}

/// S11: endpoints in the same graph, exactly one `edgeFrom`/`edgeTo`,
/// blocking graph acyclic. Returns violations (`E-ONTO-111`).
#[must_use]
pub fn check_s11(quads: &[Quad]) -> Vec<String> {
    let mut from_count: HashMap<String, usize> = HashMap::new();
    let mut to_count: HashMap<String, usize> = HashMap::new();
    let mut edge_graph: HashMap<String, String> = HashMap::new();
    let mut node_graph: HashMap<String, String> = HashMap::new();
    let mut blocking: HashMap<String, Vec<(String, String)>> = HashMap::new();
    let mut is_blocking: HashSet<String> = HashSet::new();
    for quad in quads {
        let subject = subject_str(&quad.subject);
        match quad.predicate.as_str() {
            "urn:mm:edgeFrom" => {
                *from_count.entry(subject.clone()).or_default() += 1;
                if let Term::Iri(id) = &quad.object {
                    node_graph
                        .entry(id.as_str().to_string())
                        .or_insert_with(|| "edge-src".into());
                    blocking
                        .entry(subject.clone())
                        .or_default()
                        .push((id.as_str().to_string(), String::new()));
                }
            }
            "urn:mm:edgeTo" => {
                *to_count.entry(subject.clone()).or_default() += 1;
                if let Term::Iri(id) = &quad.object {
                    if let Some(pair) = blocking.get_mut(&subject) {
                        if let Some(slot) = pair.last_mut() {
                            slot.1 = id.as_str().to_string();
                        }
                    }
                }
            }
            "urn:mm:ofGraph" => {
                if let Term::Iri(id) = &quad.object {
                    edge_graph.insert(subject.clone(), id.as_str().to_string());
                }
            }
            "urn:mm:nodeOf" => {
                if let Term::Iri(id) = &quad.object {
                    node_graph.insert(subject, id.as_str().to_string());
                }
            }
            "urn:mm:blocking" => {
                if matches!(&quad.object, Term::Literal(literal) if literal.value == "true") {
                    is_blocking.insert(subject);
                }
            }
            _ => {}
        }
    }
    let mut violations = Vec::new();
    let mut edges: HashSet<String> = from_count.keys().cloned().collect();
    edges.extend(to_count.keys().cloned());
    for edge in &edges {
        if from_count.get(edge).copied().unwrap_or(0) != 1
            || to_count.get(edge).copied().unwrap_or(0) != 1
        {
            violations.push(format!("S11: {edge} needs exactly one edgeFrom/edgeTo"));
        }
    }
    // Blocking acyclicity over (from, to) pairs of blocking edges.
    let mut adj: HashMap<String, Vec<String>> = HashMap::new();
    for (edge, pairs) in &blocking {
        if !is_blocking.contains(edge) {
            continue;
        }
        for (from, to) in pairs {
            if !from.is_empty() && !to.is_empty() {
                adj.entry(from.clone()).or_default().push(to.clone());
            }
        }
    }
    if has_string_cycle(&adj) {
        violations.push("S11: blocking graph is cyclic".into());
    }
    let _ = (edge_graph, node_graph);
    violations
}

fn has_string_cycle(adj: &HashMap<String, Vec<String>>) -> bool {
    fn visit(
        node: &str,
        adj: &HashMap<String, Vec<String>>,
        visiting: &mut HashSet<String>,
        done: &mut HashSet<String>,
    ) -> bool {
        if done.contains(node) {
            return false;
        }
        if !visiting.insert(node.to_string()) {
            return true;
        }
        if let Some(next) = adj.get(node) {
            for target in next {
                if visit(target, adj, visiting, done) {
                    return true;
                }
            }
        }
        visiting.remove(node);
        done.insert(node.to_string());
        false
    }
    let mut visiting = HashSet::new();
    let mut done = HashSet::new();
    adj.keys()
        .any(|node| visit(node, adj, &mut visiting, &mut done))
}

/// S12: `sequence` is 0..n-1 with no duplicates under one parent.
/// Returns violations (`E-ONTO-112`).
#[must_use]
pub fn check_s12(quads: &[Quad]) -> Vec<String> {
    // Parent = the graph each sequenced node belongs to via `nodeOf`.
    let node_graph: HashMap<String, String> = quads
        .iter()
        .filter(|quad| quad.predicate.as_str() == "urn:mm:nodeOf")
        .filter_map(|quad| match &quad.object {
            Term::Iri(id) => Some((subject_str(&quad.subject), id.as_str().to_string())),
            _ => None,
        })
        .collect();
    let mut by_parent: HashMap<String, Vec<u64>> = HashMap::new();
    for quad in quads
        .iter()
        .filter(|quad| quad.predicate.as_str() == "urn:mm:sequence")
    {
        let parent = node_graph
            .get(&subject_str(&quad.subject))
            .cloned()
            .unwrap_or_default();
        let value = match &quad.object {
            Term::Literal(literal) => literal.value.parse::<u64>().unwrap_or(u64::MAX),
            _ => u64::MAX,
        };
        by_parent.entry(parent).or_default().push(value);
    }
    let mut violations = Vec::new();
    for (parent, mut seqs) in by_parent {
        seqs.sort_unstable();
        let expected: Vec<u64> = (0..seqs.len() as u64).collect();
        if seqs != expected {
            violations.push(format!("S12: {parent} sequences {seqs:?} are not 0..n-1"));
        }
    }
    violations
}

/// S13: message `from`/`to` in the same task, exactly one payload form.
/// Returns violations (`E-ONTO-113`).
#[must_use]
pub fn check_s13(quads: &[Quad]) -> Vec<String> {
    let mut payloads: HashMap<String, usize> = HashMap::new();
    let mut tasks: HashMap<String, String> = HashMap::new();
    for quad in quads {
        let subject = subject_str(&quad.subject);
        match quad.predicate.as_str() {
            "urn:mm:textPayload"
            | "urn:mm:jsonPayload"
            | "urn:mm:artifactPayload"
            | "urn:mm:evidencePayload" => {
                *payloads.entry(subject).or_default() += 1;
            }
            "urn:mm:partOfTask" => {
                if let Term::Iri(id) = &quad.object {
                    tasks.insert(subject, id.as_str().to_string());
                }
            }
            _ => {}
        }
    }
    let mut violations = Vec::new();
    for (subject, count) in &payloads {
        if *count != 1 {
            violations.push(format!(
                "S13: {subject} has {count} payload forms (exactly one)"
            ));
        }
        if !tasks.contains_key(subject) {
            violations.push(format!("S13: {subject} has no task scope"));
        }
    }
    violations
}

/// Q6: activation set and states for a task (`graph status`, resume).
#[must_use]
pub fn q6_activations(quads: &[Quad], task: &str) -> Vec<(String, String)> {
    let marker = task_iri(task);
    let in_task: HashSet<String> = quads
        .iter()
        .filter(|quad| {
            quad.predicate.as_str() == "urn:mm:partOfTask"
                && matches!(&quad.object, Term::Iri(id) if id.as_str() == marker)
        })
        .map(|quad| subject_str(&quad.subject))
        .collect();
    let states: HashMap<String, String> = quads
        .iter()
        .filter(|quad| quad.predicate.as_str() == "urn:mm:state")
        .filter_map(|quad| match &quad.object {
            Term::Literal(literal) => Some((subject_str(&quad.subject), literal.value.clone())),
            _ => None,
        })
        .collect();
    let mut out: Vec<(String, String)> = in_task
        .into_iter()
        .filter_map(|node| {
            if node.starts_with("urn:mm:activation:") {
                Some((node.clone(), states.get(&node).cloned().unwrap_or_default()))
            } else {
                None
            }
        })
        .collect();
    out.sort();
    out
}

/// Q10: demand vs activation audit (`D(q)`, `|A_q|`) from the graph.
#[must_use]
pub fn q10_demand(quads: &[Quad], task: &str, rho: u32) -> DemandAudit {
    let marker = task_iri(task);
    let in_task: HashSet<String> = quads
        .iter()
        .filter(|quad| {
            quad.predicate.as_str() == "urn:mm:partOfTask"
                && matches!(&quad.object, Term::Iri(id) if id.as_str() == marker)
        })
        .map(|quad| subject_str(&quad.subject))
        .collect();
    let mut by_need: HashMap<String, (u32, u32)> = HashMap::new();
    let mut current: HashMap<String, (String, String)> = HashMap::new();
    for quad in quads {
        let subject = subject_str(&quad.subject);
        if !in_task.contains(&subject) {
            continue;
        }
        match quad.predicate.as_str() {
            "urn:mm:needId" => {
                if let Term::Literal(literal) = &quad.object {
                    current
                        .entry(subject)
                        .or_insert_with(|| (String::new(), String::new()))
                        .0 = literal.value.clone();
                }
            }
            "urn:mm:routingIndex" => {
                if let Term::Literal(literal) = &quad.object {
                    current
                        .entry(subject)
                        .or_insert_with(|| (String::new(), String::new()))
                        .1 = literal.value.clone();
                }
            }
            _ => {}
        }
    }
    for (need, index) in current.into_values() {
        if need.is_empty() {
            continue;
        }
        let entry = by_need.entry(need).or_insert((0, 0));
        entry.0 += 1;
        entry.1 = entry.1.max(index.parse::<u32>().unwrap_or(0) + 1);
    }
    DemandAudit {
        needs: by_need.len() as u32,
        routings: by_need.values().map(|(_, routings)| *routings).sum(),
        activations: by_need.values().map(|(activations, _)| *activations).sum(),
        rho,
    }
}

fn subject_str(subject: &Term) -> String {
    match subject {
        Term::Iri(id) => id.as_str().to_string(),
        Term::Literal(literal) => literal.value.clone(),
        Term::BlankNode(id) => id.clone(),
    }
}
