//! Verification wiring: `Profile::Harness` (`structural_validity`,
//! `guard_integrity`) → [`combine_verdict`].

use mm_harness_frame::verify_harness;
use mm_primitive_verify::{required_checks, Profile};

#[test]
fn harness_profile_names_checks() {
    let checks = required_checks(Profile::Harness);
    let names: Vec<String> = checks.iter().map(|check| check.0.clone()).collect();
    assert_eq!(names, vec!["structural_validity", "guard_integrity"]);
}

#[test]
fn valid_plan_with_intact_guard_passes() {
    let verification = verify_harness(true, true, true);
    assert_eq!(verification.verdict, mm_primitive_core::Verdict::Pass);
}

#[test]
fn violated_guard_fails() {
    let verification = verify_harness(true, false, true);
    assert_eq!(verification.verdict, mm_primitive_core::Verdict::Fail);
}

#[test]
fn invalid_plan_fails() {
    let verification = verify_harness(false, true, true);
    assert_eq!(verification.verdict, mm_primitive_core::Verdict::Fail);
}

#[test]
fn missing_plan_is_inconclusive_never_pass() {
    let verification = verify_harness(false, false, false);
    assert_eq!(
        verification.verdict,
        mm_primitive_core::Verdict::Inconclusive
    );
}
