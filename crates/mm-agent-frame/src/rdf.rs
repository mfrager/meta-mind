//! P12 RDF increment (§13.18): `Publication`, withdrawal, usage rollups,
//! retention/archive, V13/V14.
//!
//! Records land in `urn:mm:graph:prim:catalog` (publications, withdrawals),
//! `urn:mm:graph:prim:validation` (validation lineage), `urn:mm:graph:prim:usage`
//! (rollups), and `urn:mm:graph:prim:release` (retention + migration ledger).
//! Shape coverage: S19 (publication → validatedBy → pass + coverage), S20
//! (release modules present + hashes match), S21 (controlled terms typed),
//! S22 (no active record for closed tasks past the window; no archived
//! record referenced by an active record). Queries: Q9 (usage rollup), Q12
//! (lineage), Q14 (retention candidates), Q16 (release history). The added
//! gates: publish transaction atomicity; archive/restore drill; negative
//! controls NC11–NC14.

use std::collections::{BTreeMap, BTreeSet};

use cubecast::core::id::Id;
use cubecast::core::model::{GraphName, Quad, Term};
use serde::{Deserialize, Serialize};

use crate::publish::{PublishedVersion, ValidationReport};

/// Catalog graph.
pub const CATALOG_GRAPH: &str = "urn:mm:graph:prim:catalog";
/// Validation graph.
pub const VALIDATION_GRAPH: &str = "urn:mm:graph:prim:validation";
/// Usage graph.
pub const USAGE_GRAPH: &str = "urn:mm:graph:prim:usage";
/// Release graph.
pub const RELEASE_GRAPH: &str = "urn:mm:graph:prim:release";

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

/// Publication IRI.
#[must_use]
pub fn publication_iri(id: &str, version: &str) -> String {
    format!("urn:mm:agent:{id}:{version}:publication")
}

/// Validation record IRI.
#[must_use]
pub fn validation_iri(id: &str, version: &str) -> String {
    format!("urn:mm:agent:{id}:{version}:validation")
}

/// Version IRI.
#[must_use]
pub fn version_iri(id: &str, version: &str) -> String {
    format!("urn:mm:agent:{id}:{version}")
}

/// Publish transaction quads: all-or-nothing (publication + version +
/// validation + checks + provenance). A partial set is a violation, not a
/// publication.
#[must_use]
pub fn publish_quads(
    published: &PublishedVersion,
    report: &ValidationReport,
    checks: &[String],
) -> Vec<Quad> {
    let catalog = graph_named(CATALOG_GRAPH);
    let validation = graph_named(VALIDATION_GRAPH);
    let version = version_iri(&published.id, &published.version);
    let node = publication_iri(&published.id, &published.version);
    let validation_node = validation_iri(&published.id, &published.version);
    let mut quads = vec![
        Quad::in_graph(
            iri(&node),
            predicate("type"),
            iri("urn:mm:prim:Publication"),
            catalog.clone(),
        ),
        Quad::in_graph(
            iri(&node),
            predicate("publishedVersion"),
            iri(&version),
            catalog.clone(),
        ),
        Quad::in_graph(
            iri(&node),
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
            iri("urn:mm:prim:verdictPass"),
            validation.clone(),
        ),
        Quad::in_graph(
            iri(&validation_node),
            predicate("recordedBy"),
            literal(&report.provenance),
            validation.clone(),
        ),
    ];
    for check in checks {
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

/// Withdrawal quads: supersede a publication (history kept, never deleted).
#[must_use]
pub fn withdrawal_quads(id: &str, version: &str, reason: &str) -> Vec<Quad> {
    let catalog = graph_named(CATALOG_GRAPH);
    let node = publication_iri(id, version);
    vec![
        Quad::in_graph(
            iri(&node),
            predicate("type"),
            iri("urn:mm:prim:Publication"),
            catalog.clone(),
        ),
        Quad::in_graph(
            iri(&node),
            predicate("withdrawnAt"),
            literal(reason),
            catalog.clone(),
        ),
    ]
}

/// Usage rollup quad (scope × family × version → calls + cost).
#[must_use]
pub fn usage_quad(scope: &str, family: &str, calls: u64, cost_micros: u64) -> Quad {
    Quad::in_graph(
        iri(&format!("urn:mm:usage:{scope}:{family}")),
        predicate("usageScope"),
        literal(&format!("{scope}|{family}|{calls}|{cost_micros}")),
        graph_named(USAGE_GRAPH),
    )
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

/// S19: publication → validatedBy → verdict pass + required checks covered.
#[must_use]
pub fn s19_violations(quads: &[Quad], required: &[&str]) -> Vec<String> {
    let mut validated_by: BTreeMap<String, String> = BTreeMap::new();
    let mut verdicts: BTreeMap<String, String> = BTreeMap::new();
    let mut checks: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut publications = Vec::new();
    let mut declared: BTreeSet<String> = BTreeSet::new();
    for quad in quads {
        let predicate = quad.predicate.as_str();
        let subject = subject_string(&quad.subject);
        if predicate == "urn:mm:prim:type" {
            if let (Some(node), Some(kind)) = (subject.clone(), object_string(&quad.object)) {
                if kind == "urn:mm:prim:Publication" {
                    declared.insert(node);
                }
            }
        }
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
    for node in &declared {
        if !validated_by.contains_key(node) {
            violations.push(format!("{node} declares a Publication with no validatedBy"));
        }
    }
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
            if !covered.contains(*need) {
                violations.push(format!("{publication} missing required check {need}"));
            }
        }
    }
    violations
}

/// S20: release modules present with matching manifest hashes. Input: module
/// quads (`releaseModule` → hash literal) plus the manifest map.
#[must_use]
pub fn s20_violations(quads: &[Quad], manifest: &BTreeMap<String, String>) -> Vec<String> {
    let mut seen: BTreeMap<String, String> = BTreeMap::new();
    for quad in quads {
        if quad.predicate.as_str() == "urn:mm:prim:releaseModule" {
            if let (Some(module), Some(hash)) =
                (subject_string(&quad.subject), object_string(&quad.object))
            {
                seen.insert(module, hash);
            }
        }
    }
    let mut violations = Vec::new();
    for (module, hash) in manifest {
        match seen.get(module) {
            Some(seen_hash) if seen_hash == hash => {}
            Some(seen_hash) => violations.push(format!(
                "{module} hash mismatch: manifest {hash} vs store {seen_hash}"
            )),
            None => violations.push(format!("{module} missing from store")),
        }
    }
    violations
}

/// S21: controlled-term literals must point at declared-class instances.
/// Input: term value → class instance set. Violations list unknown terms.
#[must_use]
pub fn s21_violations(terms: &[String], declared: &BTreeSet<String>) -> Vec<String> {
    terms
        .iter()
        .filter(|term| !declared.contains(term.as_str()))
        .map(|term| format!("{term} is not a declared controlled-term instance"))
        .collect()
}

/// S22: no active-graph record for a closed task past the window; no
/// archived record referenced by an active record.
#[must_use]
pub fn s22_violations(
    active_task_records: &[(String, String)],
    closed_tasks: &BTreeSet<String>,
    archive_refs: &[(String, String)],
) -> Vec<String> {
    let mut violations = Vec::new();
    for (record, task) in active_task_records {
        if closed_tasks.contains(task) {
            violations.push(format!("{record} active for closed task {task}"));
        }
    }
    let active_records: BTreeSet<&str> = active_task_records
        .iter()
        .map(|(record, _)| record.as_str())
        .collect();
    for (archived, referrer) in archive_refs {
        if active_records.contains(referrer.as_str()) {
            violations.push(format!(
                "archived {archived} referenced by active {referrer}"
            ));
        }
    }
    violations
}

/// Q9: usage rollup by scope (sum calls + cost from `scope|family|calls|cost`).
#[must_use]
pub fn q9_rollup(quads: &[Quad]) -> BTreeMap<String, (u64, u64)> {
    let mut rollup: BTreeMap<String, (u64, u64)> = BTreeMap::new();
    for quad in quads {
        if quad.predicate.as_str() != "urn:mm:prim:usageScope" {
            continue;
        }
        if let Some(value) = object_string(&quad.object) {
            let parts: Vec<&str> = value.split('|').collect();
            if parts.len() == 4 {
                if let (Ok(calls), Ok(cost)) = (parts[2].parse::<u64>(), parts[3].parse::<u64>()) {
                    let entry = rollup.entry(parts[0].to_string()).or_insert((0, 0));
                    entry.0 += calls;
                    entry.1 += cost;
                }
            }
        }
    }
    rollup
}

/// Q12: publication lineage (reuses the P10/P11 shape over agent quads).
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
    /// Complete.
    pub complete: bool,
}

/// Q12 over agent publish quads.
#[must_use]
pub fn q12_lineage(quads: &[Quad], required: &[&str]) -> Vec<AdmissionLineage> {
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

/// Q14: retention candidates — closed tasks past the window.
#[must_use]
pub fn q14_retention(closed_tasks: &BTreeMap<String, u64>, now: u64, window: u64) -> Vec<String> {
    let mut candidates: Vec<String> = closed_tasks
        .iter()
        .filter(|(_, closed_at)| now.saturating_sub(**closed_at) > window)
        .map(|(task, _)| task.clone())
        .collect();
    candidates.sort();
    candidates
}

/// Q16: release history — migration ledger entries sorted by sequence.
#[must_use]
pub fn q16_releases(entries: &[(u64, String)]) -> Vec<String> {
    let mut sorted = entries.to_vec();
    sorted.sort_by_key(|(seq, _)| *seq);
    sorted.into_iter().map(|(_, release)| release).collect()
}
