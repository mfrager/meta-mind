//! RDF increment P7 (§13.18): code's five resource links, carried-test
//! artifact refs, induced `CodeVersion`; S1–S8; Q1, Q3, Q4. Added gate:
//! five fields survive export/import; carried tests resolvable by hash.

use std::collections::{HashMap, HashSet};

use cubecast::core::id::Id;
use cubecast::core::model::{GraphName, Quad, Term};

use crate::pack::{CodePack, ResourceLink};

fn iri(value: &str) -> Term {
    Term::Iri(Id::new(value).expect("valid IRI"))
}

fn literal(value: &str) -> Term {
    Term::string(value)
}

fn predicate(local: &str) -> Id {
    Id::new(format!("urn:mm:{local}")).expect("valid IRI")
}

/// Task graph for code records.
#[must_use]
pub fn task_graph(task: &str) -> GraphName {
    GraphName::Iri(Id::new(format!("urn:mm:graph:code:{task}")).expect("valid IRI"))
}

/// Code version IRI (task-scoped, reload-identical).
#[must_use]
pub fn version_iri(task: &str, version: &str) -> String {
    format!("urn:mm:code:{task}:{version}")
}

/// Five resource quads for one pack version (predicates `hasImpl`,
/// `hasContract`, `hasClosure`, `hasTests`, `hasProvenance` with
/// `sha256:` hash objects).
#[must_use]
pub fn pack_quads(task: &str, version: &str, pack: &CodePack) -> Vec<Quad> {
    let graph = task_graph(task);
    let subject = version_iri(task, version);
    let predicates = [
        "hasImpl",
        "hasContract",
        "hasClosure",
        "hasTests",
        "hasProvenance",
    ];
    let fields = [
        "implementation",
        "contract",
        "closure",
        "tests",
        "provenance",
    ];
    let links: HashMap<String, String> = pack
        .resource_links()
        .into_iter()
        .map(|link: ResourceLink| (link.field, link.hash))
        .collect();
    predicates
        .iter()
        .zip(fields.iter())
        .map(|(predicate_name, field)| {
            Quad::in_graph(
                iri(&subject),
                predicate(predicate_name),
                literal(&format!("sha256:{}", links[*field])),
                graph.clone(),
            )
        })
        .collect()
}

/// Carried-test artifact refs: `prim:validates` per test with the test
/// hash (resolvable by hash — the added gate).
#[must_use]
pub fn carried_test_quads(task: &str, version: &str, tests: &[(String, String)]) -> Vec<Quad> {
    let graph = task_graph(task);
    let subject = version_iri(task, version);
    tests
        .iter()
        .map(|(name, hash)| {
            Quad::in_graph(
                iri(&subject),
                predicate("prim:validates"),
                literal(&format!("{name}#sha256:{hash}")),
                graph.clone(),
            )
        })
        .collect()
}

/// Behavior quads: `prim:offers` per behavior keyword so Q1 can select
/// versions by capability without reading implementation bytes (O1).
#[must_use]
pub fn behavior_quads(task: &str, version: &str, pack: &CodePack) -> Vec<Quad> {
    let graph = task_graph(task);
    let subject = version_iri(task, version);
    pack.contract
        .behavior
        .iter()
        .map(|behavior| {
            Quad::in_graph(
                iri(&subject),
                predicate("prim:offers"),
                literal(behavior),
                graph.clone(),
            )
        })
        .collect()
}

/// Q1: versions offering `capability`.
#[must_use]
pub fn q1_by_capability(quads: &[Quad], capability: &str) -> Vec<String> {
    quads
        .iter()
        .filter(|quad| {
            quad.predicate.as_str() == "urn:mm:prim:offers"
                && matches!(&quad.object, Term::Literal(literal) if literal.value == capability)
        })
        .map(|quad| subject_str(&quad.subject))
        .collect::<HashSet<_>>()
        .into_iter()
        .collect()
}

/// Q4 over code versions: versions whose closure literal names `path`.
#[must_use]
pub fn q4_closure(quads: &[Quad], path: &str) -> Vec<String> {
    quads
        .iter()
        .filter(|quad| {
            quad.predicate.as_str() == "urn:mm:hasClosure"
                && matches!(&quad.object, Term::Literal(literal) if literal.value == path)
        })
        .map(|quad| subject_str(&quad.subject))
        .collect()
}

/// Q3: carried-test refs for one version (name → hash suffix).
#[must_use]
pub fn q3_carried_tests(quads: &[Quad], task: &str, version: &str) -> Vec<(String, String)> {
    let subject = version_iri(task, version);
    quads
        .iter()
        .filter(|quad| {
            quad.predicate.as_str() == "urn:mm:prim:validates"
                && subject_str(&quad.subject) == subject
        })
        .filter_map(|quad| match &quad.object {
            Term::Literal(literal) => literal.value.split_once('#').map(|(name, hash)| {
                (
                    name.to_owned(),
                    hash.strip_prefix("sha256:").unwrap_or(hash).to_owned(),
                )
            }),
            _ => None,
        })
        .collect()
}

fn subject_str(subject: &Term) -> String {
    match subject {
        Term::Iri(id) => id.as_str().to_string(),
        Term::Literal(literal) => literal.value.clone(),
        Term::BlankNode(id) => id.clone(),
    }
}
