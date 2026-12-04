//! Admission: offline mining path, online review queue (human approval),
//! matched-delta bar, immutable versions.

mod common;

use common::{matched_runs_passing, test_config};
use mm_harness_frame::{admit, Candidate};

fn candidate() -> Candidate {
    Candidate {
        id: "state-guard".into(),
        version: "1.0.0".into(),
        tests: vec!["guard_restores_protected".into()],
        tests_passing: vec!["guard_restores_protected".into()],
        scope_declared: true,
        contract_declared: true,
        matched_runs: matched_runs_passing(),
        approver: None,
    }
}

#[test]
fn offline_admission_accepts_with_delta() {
    let config = test_config();
    let record = admit(&candidate(), config.admission_min_delta, false).expect("offline admits");
    assert!(record.passed && !record.online);
    assert!(record.delta >= 0.0);
}

#[test]
fn online_admission_requires_human_approval() {
    let config = test_config();
    let error = admit(&candidate(), config.admission_min_delta, true)
        .expect_err("online without approval must fail");
    assert_eq!(error, mm_harness_frame::AdmissionError::ReviewRequired);
    let mut approved = candidate();
    approved.approver = Some("operator:alice".into());
    let record = admit(&approved, config.admission_min_delta, true).expect("approved admits");
    assert!(record.online && record.approver == "operator:alice");
}

#[test]
fn unvalidated_candidate_blocked_nc6_shape() {
    let config = test_config();
    // Failing mechanism test.
    let mut bad = candidate();
    bad.tests_passing = vec![];
    assert!(admit(&bad, config.admission_min_delta, false).is_err());
    // Missing scope/contract.
    let mut bad = candidate();
    bad.scope_declared = false;
    assert!(admit(&bad, config.admission_min_delta, false).is_err());
    // Too few runs.
    let mut bad = candidate();
    bad.matched_runs.truncate(2);
    assert!(admit(&bad, config.admission_min_delta, false).is_err());
    // Regressing delta.
    let mut bad = candidate();
    bad.matched_runs = (0..6)
        .map(|index| mm_harness_frame::MatchedRun {
            task: format!("dev-{index}"),
            baseline_pass: true,
            candidate_pass: false,
        })
        .collect();
    assert!(admit(&bad, config.admission_min_delta, false).is_err());
}
