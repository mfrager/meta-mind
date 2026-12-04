//! P11 RDF increment (§13.18): `HarnessOp` catalog records, `HarnessPlan`,
//! guard refs.
//!
//! Records land in `urn:mm:graph:prim:catalog` (ops, dependencies),
//! `urn:mm:graph:prim:task` (compiled plans — a plan is a graph record —
//! and seed-fallback records), and `urn:mm:graph:prim:validation`
//! (admission lineage). Shape coverage: S6 (`dependsOn` targets exist,
//! version parses as semver) and S19 (publication → validatedBy → verdict
//! `pass`, checks cover the profile). The added gate is Q3 (dependency
//! closure) + Q12 (admission lineage): the compiled plan is a graph record
//! and seed fallback is recorded, never silent.

use std::collections::{BTreeMap, BTreeSet};

use cubecast::core::id::Id;
use cubecast::core::model::{GraphName, Quad, Term};
use serde::{Deserialize, Serialize};

use crate::admission::AdmissionRecord;
use crate::op::HarnessOp;
use crate::plan::CompiledPlan;

/// Catalog graph for harness ops.
pub const CATALOG_GRAPH: &str = "urn:mm:graph:prim:catalog";
/// Task graph for plans and fallback records.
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

/// `HarnessOp` version IRI.
#[must_use]
pub fn op_version_iri(op_id: &str, version: &str) -> String {
    format!("urn:mm:harness:{op_id}:{version}")
}

/// `HarnessPlan` IRI for one task.
#[must_use]
pub fn plan_iri(task: &str) -> String {
    format!("urn:mm:harness:{task}:plan")
}

/// Seed-fallback record IRI.
#[must_use]
pub fn fallback_iri(task: &str) -> String {
    format!("urn:mm:harness:{task}:fallback")
}

/// Validation record IRI for an admission.
#[must_use]
pub fn validation_iri(op_id: &str, version: &str) -> String {
    format!("urn:mm:harness:{op_id}:{version}:validation")
}

/// Publication IRI for an admission.
#[must_use]
pub fn publication_iri(op_id: &str, version: &str) -> String {
    format!("urn:mm:harness:{op_id}:{version}:publication")
}

/// Op catalog quads: version, scope, contract, dependencies, guard refs.
#[must_use]
pub fn op_quads(op: &HarnessOp) -> Vec<Quad> {
    let graph = graph_named(CATALOG_GRAPH);
    let version = op_version_iri(&op.id, &op.version);
    let mut quads = vec![
        Quad::in_graph(
            iri(&version),
            predicate("type"),
            iri("urn:mm:prim:HarnessOp"),
            graph.clone(),
        ),
        Quad::in_graph(
            iri(&version),
            predicate("versionOf"),
            iri(&format!("urn:mm:harness:{}", op.id)),
            graph.clone(),
        ),
        Quad::in_graph(
            iri(&version),
            predicate("versionLabel"),
            literal(&op.version),
            graph.clone(),
        ),
        Quad::in_graph(
            iri(&version),
            predicate("name"),
            literal(&op.id),
            graph.clone(),
        ),
    ];
    for positive in &op.scope.positive {
        quads.push(Quad::in_graph(
            iri(&version),
            predicate("appliesWhen"),
            literal(positive),
            graph.clone(),
        ));
    }
    for exclusion in &op.scope.exclusions {
        quads.push(Quad::in_graph(
            iri(&version),
            predicate("notWhen"),
            literal(exclusion),
            graph.clone(),
        ));
    }
    for input in &op.contract.inputs {
        quads.push(Quad::in_graph(
            iri(&version),
            predicate("requiresInput"),
            literal(input),
            graph.clone(),
        ));
    }
    for output in &op.contract.outputs {
        quads.push(Quad::in_graph(
            iri(&version),
            predicate("producesOutput"),
            literal(output),
            graph.clone(),
        ));
    }
    for dependency in &op.contract.dependencies {
        quads.push(Quad::in_graph(
            iri(&version),
            predicate("dependsOn"),
            iri(&op_version_iri(dependency, &op.version)),
            graph.clone(),
        ));
    }
    for target in &op.targets {
        quads.push(Quad::in_graph(
            iri(&version),
            predicate("guardRef"),
            literal(target),
            graph.clone(),
        ));
    }
    quads
}

/// Plan quads: the compiled plan as a graph record (nodes, edges, seed flag).
#[must_use]
pub fn plan_quads(task: &str, plan: &CompiledPlan, task_id: &str) -> Vec<Quad> {
    let graph = graph_named(TASK_GRAPH);
    let node = plan_iri(task);
    let task_iri = format!("urn:mm:task:{task_id}");
    let mut quads = vec![
        Quad::in_graph(
            iri(&node),
            predicate("type"),
            iri("urn:mm:prim:HarnessPlan"),
            graph.clone(),
        ),
        Quad::in_graph(
            iri(&node),
            predicate("partOfTask"),
            iri(&task_iri),
            graph.clone(),
        ),
        Quad::in_graph(
            iri(&node),
            predicate("revisionRound"),
            literal(&plan.graph.revision_round.to_string()),
            graph.clone(),
        ),
    ];
    if plan.kept_seed {
        quads.push(Quad::in_graph(
            iri(&node),
            predicate("keptSeed"),
            literal("true"),
            graph.clone(),
        ));
    }
    for (index, op) in plan.ops.iter().enumerate() {
        quads.push(Quad::in_graph(
            iri(&node),
            predicate("hasNode"),
            iri(&format!("{node}:node:{index}")),
            graph.clone(),
        ));
        quads.push(Quad::in_graph(
            iri(&format!("{node}:node:{index}")),
            predicate("activatesOp"),
            literal(op),
            graph.clone(),
        ));
        quads.push(Quad::in_graph(
            iri(&format!("{node}:node:{index}")),
            predicate("sequence"),
            literal(&index.to_string()),
            graph.clone(),
        ));
    }
    quads
}

/// Seed-fallback record quads (fallback is recorded, never silent).
#[must_use]
pub fn fallback_quads(task: &str, task_id: &str, reason: &str) -> Vec<Quad> {
    let graph = graph_named(TASK_GRAPH);
    let node = fallback_iri(task);
    vec![
        Quad::in_graph(
            iri(&node),
            predicate("type"),
            iri("urn:mm:prim:SeedFallback"),
            graph.clone(),
        ),
        Quad::in_graph(
            iri(&node),
            predicate("partOfTask"),
            iri(&format!("urn:mm:task:{task_id}")),
            graph.clone(),
        ),
        Quad::in_graph(
            iri(&node),
            predicate("fallbackReason"),
            literal(reason),
            graph.clone(),
        ),
    ]
}

/// Admission quads: publication → validatedBy → validation with checks.
#[must_use]
pub fn admission_quads(record: &AdmissionRecord) -> Vec<Quad> {
    let catalog = graph_named(CATALOG_GRAPH);
    let validation = graph_named(VALIDATION_GRAPH);
    let version = op_version_iri(&record.op_id, &record.version);
    let validation_node = validation_iri(&record.op_id, &record.version);
    let publication = publication_iri(&record.op_id, &record.version);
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

/// `major.minor.patch` semver shape.
fn is_semver(version: &str) -> bool {
    let parts: Vec<&str> = version.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()))
}

/// S6: `dependsOn` targets that have no version record, plus version labels
/// that do not parse as semver.
#[must_use]
pub fn s6_violations(quads: &[Quad]) -> Vec<String> {
    let mut versions = BTreeSet::new();
    let mut labels: BTreeMap<String, String> = BTreeMap::new();
    let mut dependencies: Vec<(String, String)> = Vec::new();
    for quad in quads {
        let predicate = quad.predicate.as_str();
        let subject = subject_string(&quad.subject);
        match predicate {
            "urn:mm:prim:versionLabel" => {
                if let (Some(version), Some(label)) = (subject, object_string(&quad.object)) {
                    versions.insert(version.clone());
                    labels.insert(version, label);
                }
            }
            "urn:mm:prim:dependsOn" => {
                if let (Some(from), Some(to)) = (subject, object_string(&quad.object)) {
                    dependencies.push((from, to));
                }
            }
            _ => {}
        }
    }
    let mut violations = Vec::new();
    for (label_version, label) in &labels {
        if !is_semver(label) {
            violations.push(format!("{label_version} version `{label}` is not semver"));
        }
    }
    for (from, to) in &dependencies {
        if !versions.contains(to) {
            violations.push(format!("{from} dependsOn missing target {to}"));
        }
    }
    violations
}

/// S19: publications whose validation did not pass or did not cover the
/// profile's required evidence.
#[must_use]
pub fn s19_violations(quads: &[Quad]) -> Vec<String> {
    let required = ["mechanism_tests", "scope_contract", "matched_delta"];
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

/// Q3: dependency closure of an op version (depth ≤ 5, cycle-safe).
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
    let required = ["mechanism_tests", "scope_contract", "matched_delta"];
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
