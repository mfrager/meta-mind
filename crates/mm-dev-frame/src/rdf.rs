//! P6 RDF increment (§13.18): `RepoComponent`, dev activation ownership,
//! re-plan edits, directed messages.
//!
//! Components and their dependency edges land in `urn:mm:graph:prim:task`.
//! Shape coverage reuses the P5 validators (S10–S13: activation/edge/
//! message well-formedness); dev adds Q4 (reverse dependents / impact) and
//! Q6 (activation set). The gate addition: the Q4 impact query over quads
//! equals the planner's dependency closure exactly.

use std::collections::{BTreeSet, HashMap, HashSet};

use cubecast::core::id::Id;
use cubecast::core::model::{GraphName, Quad, Term};

use crate::index::Component;

const TASK_GRAPH: &str = "urn:mm:graph:prim:task";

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

/// Component IRI (task-scoped, path-derived: reload-identical).
#[must_use]
pub fn component_iri(task: &str, path: &str) -> String {
    format!("urn:mm:component:{task}/{path}")
}

/// Project components with their dependency edges (Q4 shape: `?c
/// prim:hasDependency ?e . ?e prim:dependsOn ?other`).
#[must_use]
pub fn component_quads(task: &str, components: &[Component]) -> Vec<Quad> {
    let graph = graph();
    let task_iri = format!("urn:mm:task:{task}");
    let mut quads = Vec::new();
    for component in components {
        let subject = component_iri(task, &component.path);
        quads.push(Quad::in_graph(
            iri(&subject),
            predicate("type"),
            iri("urn:mm:RepoComponent"),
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
            predicate("componentPath"),
            literal(&component.path),
            graph.clone(),
        ));
        for dependency in &component.dependencies {
            let edge = format!("{subject}:dep:{dependency}");
            quads.push(Quad::in_graph(
                iri(&subject),
                predicate("hasDependency"),
                iri(&edge),
                graph.clone(),
            ));
            quads.push(Quad::in_graph(
                iri(&edge),
                predicate("dependsOn"),
                iri(&component_iri(task, dependency)),
                graph.clone(),
            ));
            quads.push(Quad::in_graph(
                iri(&edge),
                predicate("partOfTask"),
                iri(&task_iri),
                graph.clone(),
            ));
        }
        for test in &component.tests {
            quads.push(Quad::in_graph(
                iri(&subject),
                predicate("hasTest"),
                literal(test),
                graph.clone(),
            ));
        }
    }
    quads
}

/// Activation ownership: which activation owns which component, with its
/// local objective and the re-plan edit chain (`replanOf` links).
#[must_use]
pub fn ownership_quads(
    task: &str,
    activation: &str,
    component_path: &str,
    local_objective: &str,
    edit_round: u32,
    kind: &str,
) -> Vec<Quad> {
    let graph = graph();
    let task_iri = format!("urn:mm:task:{task}");
    let edit = format!("urn:mm:edit:{activation}:{edit_round}");
    vec![
        Quad::in_graph(
            iri(activation),
            predicate("activatesComponent"),
            iri(&component_iri(task, component_path)),
            graph.clone(),
        ),
        Quad::in_graph(
            iri(activation),
            predicate("localObjective"),
            literal(local_objective),
            graph.clone(),
        ),
        Quad::in_graph(
            iri(&edit),
            predicate("type"),
            iri("urn:mm:ComponentEdit"),
            graph.clone(),
        ),
        Quad::in_graph(
            iri(&edit),
            predicate("partOfTask"),
            iri(&task_iri),
            graph.clone(),
        ),
        Quad::in_graph(
            iri(&edit),
            predicate("ofComponent"),
            iri(&component_iri(task, component_path)),
            graph.clone(),
        ),
        Quad::in_graph(
            iri(&edit),
            predicate("editKind"),
            literal(kind),
            graph.clone(),
        ),
        Quad::in_graph(
            iri(&edit),
            predicate("editRound"),
            literal(&edit_round.to_string()),
            graph,
        ),
    ]
}

/// Q4 — reverse dependents (impact) of a component: transitive consumers
/// from the quad set. Must equal the planner's `impact_closure`.
#[must_use]
pub fn q4_impact(quads: &[Quad], task: &str, path: &str) -> BTreeSet<String> {
    // Edge node → target component.
    let mut edge_target: HashMap<String, String> = HashMap::new();
    // Component → edge nodes.
    let mut component_edges: HashMap<String, Vec<String>> = HashMap::new();
    for quad in quads {
        match quad.predicate.as_str() {
            "urn:mm:dependsOn" => {
                if let Term::Iri(id) = &quad.object {
                    edge_target.insert(subject_str(&quad.subject), id.as_str().to_string());
                }
            }
            "urn:mm:hasDependency" => {
                if let Term::Iri(id) = &quad.object {
                    component_edges
                        .entry(subject_str(&quad.subject))
                        .or_default()
                        .push(id.as_str().to_string());
                }
            }
            _ => {}
        }
    }
    // Reverse: target → dependents.
    let mut dependents: HashMap<String, Vec<String>> = HashMap::new();
    for (component, edges) in &component_edges {
        for edge in edges {
            if let Some(target) = edge_target.get(edge) {
                dependents
                    .entry(target.clone())
                    .or_default()
                    .push(component.clone());
            }
        }
    }
    // Transitive closure from the queried component.
    let start = component_iri(task, path);
    let mut closure = BTreeSet::new();
    let mut frontier = vec![start.clone()];
    while let Some(current) = frontier.pop() {
        if let Some(next) = dependents.get(&current) {
            for dependent in next {
                if dependent != &start && closure.insert(dependent.clone()) {
                    frontier.push(dependent.clone());
                }
            }
        }
    }
    // Return repo-relative paths.
    closure
        .into_iter()
        .filter_map(|iri| {
            iri.strip_prefix(&format!("urn:mm:component:{task}/"))
                .map(str::to_string)
        })
        .collect()
}

/// Q4 as IRIs (for tests that compare without path mapping).
#[must_use]
pub fn q4_impact_iris(quads: &[Quad], task: &str, path: &str) -> HashSet<String> {
    q4_impact(quads, task, path)
        .into_iter()
        .map(|path| component_iri(task, &path))
        .collect()
}

fn subject_str(subject: &Term) -> String {
    match subject {
        Term::Iri(id) => id.as_str().to_string(),
        Term::Literal(literal) => literal.value.clone(),
        Term::BlankNode(id) => id.clone(),
    }
}
