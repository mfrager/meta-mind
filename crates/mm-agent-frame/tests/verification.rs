//! Verification wiring: end-state predicates + critic/selector contracts
//! → [`combine_verdict`]; flattery and style picks fail.

use mm_agent_frame::{verify_end_state, verify_selection};
use mm_primitive_verify::{required_checks, Profile};

#[test]
fn workflow_profile_names_end_state_predicates() {
    let checks = required_checks(Profile::Workflow);
    let names: Vec<String> = checks.iter().map(|check| check.0.clone()).collect();
    assert_eq!(names, vec!["end_state_predicates"]);
}

#[test]
fn completed_end_state_passes() {
    let verification = verify_end_state(true, true);
    assert_eq!(verification.verdict, mm_primitive_core::Verdict::Pass);
}

#[test]
fn failed_end_state_fails() {
    let verification = verify_end_state(false, true);
    assert_eq!(verification.verdict, mm_primitive_core::Verdict::Fail);
}

#[test]
fn missing_run_is_inconclusive_never_pass() {
    let verification = verify_end_state(true, false);
    assert_eq!(
        verification.verdict,
        mm_primitive_core::Verdict::Inconclusive
    );
}

#[test]
fn flattering_critic_fails() {
    let verification = verify_selection(false, true, true);
    assert_eq!(verification.verdict, mm_primitive_core::Verdict::Fail);
}

#[test]
fn evidence_citing_selection_passes() {
    let verification = verify_selection(true, true, true);
    assert_eq!(verification.verdict, mm_primitive_core::Verdict::Pass);
}
