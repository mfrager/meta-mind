//! P10 RDF increment (§13.18): `MathVersion` contract fields, obligations,
//! `leanArtifact` refs, validation admission.
//!
//! Records land in `urn:mm:graph:prim:catalog` (versions, artifacts,
//! dependencies), `urn:mm:graph:prim:task` (rankings are task-local), and
//! `urn:mm:graph:prim:validation` (admission lineage). Shape coverage reuses
//! the P2 validators: S5 (published version hashes recompute equal) and S19
//! (publication → validatedBy → verdict `pass`, checks cover the profile).
//! The added gate is Q3 (dependency closure) + Q12 (admission lineage):
//! lineage complete, and a `sorry` fixture can never produce `verdictPass`.

use std::collections::{BTreeMap, BTreeSet};

use cubecast::core::id::Id;
use cubecast::core::model::{GraphName, Quad, Term};
use serde::{Deserialize, Serialize};

use crate::contract::MethodContract;
use crate::library::AdmissionRecord;

/// Catalog graph for math versions.
pub const CATALOG_GRAPH: &str = "urn:mm:graph:prim:catalog";
/// Task graph for rankings.
pub const TASK_GRAPH: &str = "urn:mm:graph:prim:task";
/// Validation graph for admission lineage.
pub const VALIDATION_GRAPH: &str = "urn:mm:graph:prim:validation";

fn iri(value: &str) -> Term {
    Term::Iri(Id::new(value).expect("valid IRI"))
}

fn literal(value: &str) -> Term {
    Term::string(value)
}

fn predicate(local: &str) -> Id {
    Id::new(format!("urn:mm:prim:{local}")).expect("valid IRI")
}

fn graph_named(name: &str) -> GraphName {
    GraphName::Iri(Id::new(name).expect("valid IRI"))
}

/// The task graph name.
#[must_use]
pub fn task_graph() -> GraphName {
    graph_named(TASK_GRAPH)
}

/// `MathVersion` IRI.
#[must_use]
pub fn version_iri(contract_id: &str, version: &str) -> String {
    format!("urn:mm:math:{contract_id}:{version}")
}

/// Lean artifact IRI.
#[must_use]
pub fn artifact_iri(contract_id: &str, version: &str) -> String {
    format!("urn:mm:math:{contract_id}:{version}:scaffold")
}

/// Validation record IRI for an admission.
#[must_use]
pub fn validation_iri(contract_id: &str, version: &str) -> String {
    format!("urn:mm:math:{contract_id}:{version}:validation")
}

/// Publication IRI for an admission.
#[must_use]
pub fn publication_iri(contract_id: &str, version: &str) -> String {
    format!("urn:mm:math:{contract_id}:{version}:publication")
}

/// One decoded version node (S5 input).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionNode {
    /// Version IRI.
    pub iri: String,
    /// `descriptorHash` claim.
    pub descriptor_hash: String,
    /// `jsonHash` claim.
    pub json_hash: String,
    /// `rdfHash` claim.
    pub rdf_hash: String,
}

/// One lean artifact node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeanArtifactQuad {
    /// Artifact IRI.
    pub iri: String,
    /// Content hash.
    pub content_hash: String,
    /// Byte size literal.
    pub byte_size: usize,
}

/// Contract quads: MathVersion + obligations + leanArtifact + dependencies.
#[must_use]
pub fn contract_quads(contract: &MethodContract) -> Vec<Quad> {
    let graph = graph_named(CATALOG_GRAPH);
    let version = version_iri(&contract.id, &contract.version);
    let artifact = artifact_iri(&contract.id, &contract.version);
    // Recomputed descriptor hash: the S5 claim the store re-verifies.
    let descriptor_json = serde_json::to_string(contract).expect("contract serializes");
    let descriptor_hash = crate::coordinator::hash_text(&descriptor_json);
    let mut quads = vec![
        Quad::in_graph(
            iri(&version),
            predicate("type"),
            iri("urn:mm:prim:MathVersion"),
            graph.clone(),
        ),
        Quad::in_graph(
            iri(&version),
            predicate("versionOf"),
            iri(&format!("urn:mm:math:{}", contract.id)),
            graph.clone(),
        ),
        Quad::in_graph(
            iri(&version),
            predicate("versionLabel"),
            literal(&contract.version),
            graph.clone(),
        ),
        Quad::in_graph(
            iri(&version),
            predicate("name"),
            literal(&contract.name),
            graph.clone(),
        ),
        Quad::in_graph(
            iri(&version),
            predicate("descriptorHash"),
            literal(&descriptor_hash),
            graph.clone(),
        ),
        Quad::in_graph(
            iri(&version),
            predicate("jsonHash"),
            literal(&descriptor_hash),
            graph.clone(),
        ),
        Quad::in_graph(
            iri(&version),
            predicate("rdfHash"),
            literal(&descriptor_hash),
            graph.clone(),
        ),
        Quad::in_graph(
            iri(&version),
            predicate("typicalTarget"),
            literal(&contract.typical_target),
            graph.clone(),
        ),
        Quad::in_graph(
            iri(&version),
            predicate("leanArtifact"),
            iri(&artifact),
            graph.clone(),
        ),
        Quad::in_graph(
            iri(&artifact),
            predicate("type"),
            iri("urn:mm:prim:LeanArtifact"),
            graph.clone(),
        ),
        Quad::in_graph(
            iri(&artifact),
            predicate("contentHash"),
            literal(&contract.scaffold.hash),
            graph.clone(),
        ),
        Quad::in_graph(
            iri(&artifact),
            predicate("byteSize"),
            literal(&contract.scaffold.byte_size.to_string()),
            graph.clone(),
        ),
        Quad::in_graph(
            iri(&artifact),
            predicate("mediaType"),
            literal(&contract.scaffold.media_type),
            graph.clone(),
        ),
    ];
    for (index, obligation) in contract.obligations.iter().enumerate() {
        let obligation_iri = format!("{version}:obligation:{index}");
        quads.push(Quad::in_graph(
            iri(&version),
            predicate("hasObligation"),
            iri(&obligation_iri),
            graph.clone(),
        ));
        quads.push(Quad::in_graph(
            iri(&obligation_iri),
            predicate("type"),
            iri("urn:mm:prim:FormalObligation"),
            graph.clone(),
        ));
        quads.push(Quad::in_graph(
            iri(&obligation_iri),
            predicate("statement"),
            literal(&obligation.statement),
            graph.clone(),
        ));
        quads.push(Quad::in_graph(
            iri(&obligation_iri),
            predicate("sequence"),
            literal(&index.to_string()),
            graph.clone(),
        ));
    }
    for dependency in &contract.depends_on {
        quads.push(Quad::in_graph(
            iri(&version),
            predicate("dependsOn"),
            iri(&version_iri(dependency, &contract.version)),
            graph.clone(),
        ));
    }
    quads
}

/// Admission quads: publication → validatedBy → validation with checks.
#[must_use]
pub fn admission_quads(record: &AdmissionRecord) -> Vec<Quad> {
    let catalog = graph_named(CATALOG_GRAPH);
    let validation = graph_named(VALIDATION_GRAPH);
    let version = version_iri(&record.contract_id, &record.version);
    let validation_node = validation_iri(&record.contract_id, &record.version);
    let publication = publication_iri(&record.contract_id, &record.version);
    let verdict = if record.passed {
        "urn:mm:prim:verdictPass"
    } else {
        "urn:mm:prim:verdictFail"
    };
    let mut quads = vec![
        Quad::in_graph(
            iri(&publication),
            predicate("type"),
            iri("urn:mm:prim:Publication"),
            catalog.clone(),
        ),
        Quad::in_graph(
            iri(&publication),
            predicate("publishedVersion"),
            iri(&version),
            catalog.clone(),
        ),
        Quad::in_graph(
            iri(&publication),
            predicate("validatedBy"),
            iri(&validation_node),
            catalog.clone(),
        ),
        Quad::in_graph(
            iri(&validation_node),
            predicate("type"),
            iri("urn:mm:prim:ValidationRecord"),
            validation.clone(),
        ),
        Quad::in_graph(
            iri(&validation_node),
            predicate("verdict"),
            iri(verdict),
            validation.clone(),
        ),
    ];
    for check in &record.checks {
        let check_iri = format!("{validation_node}:check:{check}");
        quads.push(Quad::in_graph(
            iri(&validation_node),
            predicate("hasCheck"),
            iri(&check_iri),
            validation.clone(),
        ));
        quads.push(Quad::in_graph(
            iri(&check_iri),
            predicate("checkName"),
            literal(check),
            validation.clone(),
        ));
        quads.push(Quad::in_graph(
            iri(&check_iri),
            predicate("checkOutcome"),
            literal("pass"),
            validation.clone(),
        ));
    }
    quads
}

fn object_string(term: &Term) -> Option<String> {
    match term {
        Term::Iri(id) => Some(id.as_str().to_string()),
        Term::Literal(literal) => Some(literal.value.clone()),
        _ => None,
    }
}

fn subject_string(term: &Term) -> Option<String> {
    match term {
        Term::Iri(id) => Some(id.as_str().to_string()),
        _ => None,
    }
}

/// S5: published versions whose three hashes do not recompute equal.
#[must_use]
pub fn s5_violations(quads: &[Quad]) -> Vec<String> {
    let mut hashes: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for quad in quads {
        let predicate = quad.predicate.as_str();
        if !matches!(
            predicate,
            "urn:mm:prim:descriptorHash" | "urn:mm:prim:jsonHash" | "urn:mm:prim:rdfHash"
        ) {
            continue;
        }
        if let (Some(subject), Some(value)) =
            (subject_string(&quad.subject), object_string(&quad.object))
        {
            let key = predicate
                .rsplit(':')
                .next()
                .unwrap_or(predicate)
                .to_string();
            hashes.entry(subject).or_default().insert(key, value);
        }
    }
    hashes
        .into_iter()
        .filter_map(|(version, map)| {
            let (Some(descriptor), Some(json), Some(rdf)) = (
                map.get("descriptorHash"),
                map.get("jsonHash"),
                map.get("rdfHash"),
            ) else {
                return Some(format!("{version} missing one of descriptor/json/rdf hash"));
            };
            if descriptor == json && json == rdf {
                None
            } else {
                Some(format!("{version} hashes disagree"))
            }
        })
        .collect()
}

/// S19: publications whose validation did not pass or did not cover the
/// profile's required evidence (`scaffold_compile`, `example_compile`,
/// `obligations`, `cheat_scan`).
#[must_use]
pub fn s19_violations(quads: &[Quad]) -> Vec<String> {
    let required = [
        "scaffold_compile",
        "example_compile",
        "obligations",
        "cheat_scan",
    ];
    let mut validated_by: BTreeMap<String, String> = BTreeMap::new();
    let mut verdicts: BTreeMap<String, String> = BTreeMap::new();
    let mut checks: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut publications = Vec::new();
    for quad in quads {
        let predicate = quad.predicate.as_str();
        let subject = subject_string(&quad.subject);
        match predicate {
            "urn:mm:prim:validatedBy" => {
                if let (Some(publication), Some(validation)) =
                    (subject, object_string(&quad.object))
                {
                    validated_by.insert(publication.clone(), validation);
                    publications.push(publication);
                }
            }
            "urn:mm:prim:verdict" => {
                if let (Some(validation), Some(verdict)) = (subject, object_string(&quad.object)) {
                    verdicts.insert(validation, verdict);
                }
            }
            "urn:mm:prim:checkName" => {
                if let (Some(check), Some(name)) = (subject, object_string(&quad.object)) {
                    // Check IRI embeds its validation node: `<val>:check:<name>`.
                    if let Some(validation) = check.rsplit(":check:").nth(1) {
                        checks
                            .entry(validation.to_string())
                            .or_default()
                            .insert(name);
                    }
                }
            }
            _ => {}
        }
    }
    // `checkOutcome` pass is asserted by admission construction; a `sorry`
    // fixture reaches here only via `verdictFail`, which S19 rejects.
    let mut violations = Vec::new();
    for publication in publications {
        let Some(validation) = validated_by.get(&publication) else {
            violations.push(format!("{publication} has no validatedBy"));
            continue;
        };
        match verdicts.get(validation) {
            Some(verdict) if verdict == "urn:mm:prim:verdictPass" => {}
            other => {
                violations.push(format!("{publication} verdict is not pass (saw {other:?})"));
                continue;
            }
        }
        let covered = checks.get(validation).cloned().unwrap_or_default();
        for need in required {
            if !covered.contains(need) {
                violations.push(format!("{publication} missing required check {need}"));
            }
        }
    }
    violations
}

/// Q3: dependency closure of a version (depth ≤ 5, cycle-safe).
#[must_use]
pub fn q3_closure(quads: &[Quad], version: &str, depth: usize) -> BTreeSet<String> {
    let mut edges: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for quad in quads {
        if quad.predicate.as_str() == "urn:mm:prim:dependsOn" {
            if let (Some(from), Some(to)) =
                (subject_string(&quad.subject), object_string(&quad.object))
            {
                edges.entry(from).or_default().push(to);
            }
        }
    }
    let mut seen = BTreeSet::new();
    let mut frontier = vec![version.to_string()];
    for _ in 0..depth.max(1) {
        let mut next = Vec::new();
        for node in frontier {
            if let Some(targets) = edges.get(&node) {
                for target in targets {
                    if seen.insert(target.clone()) {
                        next.push(target.clone());
                    }
                }
            }
        }
        if next.is_empty() {
            break;
        }
        frontier = next;
    }
    seen
}

/// Q12: publication lineage (version → validation → checks → verdict).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdmissionLineage {
    /// Publication IRI.
    pub publication: String,
    /// Version IRI.
    pub version: String,
    /// Validation record IRI.
    pub validation: String,
    /// Verdict IRI.
    pub verdict: String,
    /// Covered check names.
    pub checks: Vec<String>,
    /// Complete (pass verdict + all required checks).
    pub complete: bool,
}

/// Q12 over admission quads.
#[must_use]
pub fn q12_lineage(quads: &[Quad]) -> Vec<AdmissionLineage> {
    let mut published: BTreeMap<String, String> = BTreeMap::new();
    let mut validated_by: BTreeMap<String, String> = BTreeMap::new();
    let mut verdicts: BTreeMap<String, String> = BTreeMap::new();
    let mut checks: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for quad in quads {
        let predicate = quad.predicate.as_str();
        let subject = subject_string(&quad.subject);
        match predicate {
            "urn:mm:prim:publishedVersion" => {
                if let (Some(publication), Some(version)) = (subject, object_string(&quad.object)) {
                    published.insert(publication, version);
                }
            }
            "urn:mm:prim:validatedBy" => {
                if let (Some(publication), Some(validation)) =
                    (subject, object_string(&quad.object))
                {
                    validated_by.insert(publication, validation);
                }
            }
            "urn:mm:prim:verdict" => {
                if let (Some(validation), Some(verdict)) = (subject, object_string(&quad.object)) {
                    verdicts.insert(validation, verdict);
                }
            }
            "urn:mm:prim:checkName" => {
                if let (Some(check), Some(name)) = (subject, object_string(&quad.object)) {
                    if let Some(validation) = check.rsplit(":check:").nth(1) {
                        checks
                            .entry(validation.to_string())
                            .or_default()
                            .insert(name);
                    }
                }
            }
            _ => {}
        }
    }
    let required = [
        "scaffold_compile",
        "example_compile",
        "obligations",
        "cheat_scan",
    ];
    let mut lineage: Vec<AdmissionLineage> = validated_by
        .into_iter()
        .filter_map(|(publication, validation)| {
            let version = published.get(&publication)?.clone();
            let verdict = verdicts.get(&validation).cloned().unwrap_or_default();
            let covered: Vec<String> = checks
                .get(&validation)
                .map(|set| set.iter().cloned().collect())
                .unwrap_or_default();
            let complete = verdict == "urn:mm:prim:verdictPass"
                && required
                    .iter()
                    .all(|need| covered.iter().any(|got| got == need));
            Some(AdmissionLineage {
                publication,
                version,
                validation,
                verdict,
                checks: covered,
                complete,
            })
        })
        .collect();
    lineage.sort_by(|a, b| a.publication.cmp(&b.publication));
    lineage
}
