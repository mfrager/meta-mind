//! RDF increment tests (§13.18 P11): S6, S19, Q3, Q12; the compiled plan
//! is a graph record and seed fallback is recorded.

mod common;

use common::{available_all, library_8, test_config};
use mm_harness_frame::{
    admission_quads, compile, fallback_quads, op_quads, op_version_iri, plan::HarnessGraph,
    plan_quads, q12_lineage, q3_closure, s19_violations, s6_violations, AdmissionRecord,
};

fn admitted_record(id: &str) -> AdmissionRecord {
    AdmissionRecord {
        op_id: id.into(),
        version: "1.0.0".into(),
        checks: vec![
            "mechanism_tests".into(),
            "scope_contract".into(),
            "matched_delta".into(),
            "human_review".into(),
        ],
        delta: 0.2,
        online: true,
        approver: "operator:alice".into(),
        passed: true,
    }
}

#[test]
fn s6_clean_on_seed_library() {
    let mut quads = Vec::new();
    for op in library_8().iter().take(3) {
        quads.extend(op_quads(op));
    }
    assert!(s6_violations(&quads).is_empty());
}

#[test]
fn s6_catches_missing_target_and_bad_version() {
    let mut library = library_8();
    library[2].contract.dependencies = vec!["no-such-op".into()];
    library[2].version = "not-semver".into();
    let mut quads = Vec::new();
    for op in library.iter().take(3) {
        quads.extend(op_quads(op));
    }
    let violations = s6_violations(&quads);
    assert!(violations
        .iter()
        .any(|violation| violation.contains("missing target")));
    assert!(violations
        .iter()
        .any(|violation| violation.contains("not semver")));
}

#[test]
fn s19_accepts_complete_admission() {
    let mut quads = Vec::new();
    for op in library_8().iter().take(2) {
        quads.extend(op_quads(op));
    }
    quads.extend(admission_quads(&admitted_record("state-guard")));
    assert!(s19_violations(&quads).is_empty());
    let lineage = q12_lineage(&quads);
    assert_eq!(lineage.len(), 1);
    assert!(lineage[0].complete);
}

#[test]
fn s19_rejects_incomplete_checks() {
    let mut record = admitted_record("state-guard");
    record.checks = vec!["mechanism_tests".into()];
    let mut quads = Vec::new();
    for op in library_8().iter().take(1) {
        quads.extend(op_quads(op));
    }
    quads.extend(admission_quads(&record));
    assert!(!s19_violations(&quads).is_empty());
    assert!(!q12_lineage(&quads)[0].complete);
}

#[test]
fn q3_closure_follows_dependencies_cycle_safe() {
    let mut library = library_8();
    // coverage-gate -> first-failure-localizer; add a back-edge via lint-gate.
    library[3].contract.dependencies = vec!["coverage-gate".into()];
    let mut quads = Vec::new();
    for op in &library {
        quads.extend(op_quads(op));
    }
    let root = op_version_iri("lint-gate", "1.0.0");
    let closure = q3_closure(&quads, &root, 5);
    assert!(closure.contains(&op_version_iri("coverage-gate", "1.0.0")));
    assert!(closure.contains(&op_version_iri("first-failure-localizer", "1.0.0")));
}

#[test]
fn compiled_plan_is_graph_record_and_fallback_recorded() {
    let library = library_8();
    let config = test_config();
    let plan = compile(
        &config,
        &library,
        &HarnessGraph::seed(),
        &[
            "first-failure-localizer".to_string(),
            "check-replay".to_string(),
        ],
        &available_all(),
    )
    .expect("fixture intent compiles");
    let mut quads = plan_quads("t1", &plan, "task-01");
    assert!(!quads.is_empty());
    quads.extend(fallback_quads("t2", "task-02", "unknown-op"));
    // Fallback record present: seed fallback is recorded, never silent.
    assert!(quads
        .iter()
        .any(|quad| quad.predicate.as_str() == "urn:mm:prim:fallbackReason"));
}

#[test]
fn q12_lineage_sorted_and_complete() {
    let mut quads = Vec::new();
    for op in library_8().iter().take(2) {
        quads.extend(op_quads(op));
    }
    for id in ["check-replay", "state-guard"] {
        quads.extend(admission_quads(&admitted_record(id)));
    }
    let lineage = q12_lineage(&quads);
    assert_eq!(lineage.len(), 2);
    assert!(lineage.iter().all(|entry| entry.complete));
    assert!(lineage[0].publication < lineage[1].publication);
}
