//! Verification wiring: `Profile::Math` (`kernel_accept`,
//! `forbidden_tokens`) → [`combine_verdict`]; unresolved never passes.

mod common;

use mm_math_frame::{verify_math, ProofAttempt};
use mm_primitive_verify::{required_checks, Profile};

#[test]
fn math_profile_names_kernel_checks() {
    let checks = required_checks(Profile::Math);
    let names: Vec<String> = checks.iter().map(|check| check.0.clone()).collect();
    assert_eq!(names, vec!["kernel_accept", "forbidden_tokens"]);
}

#[test]
fn proved_clean_attempt_passes() {
    let attempt = ProofAttempt {
        success: true,
        compilations: 2,
        final_source: "theorem t : True := trivial\n".into(),
        diagnostics: vec![],
        cheats: vec![],
    };
    let verification = verify_math(&attempt);
    assert_eq!(verification.verdict, mm_primitive_core::Verdict::Pass);
}

#[test]
fn failed_kernel_fails() {
    let attempt = ProofAttempt {
        success: false,
        compilations: 10,
        final_source: "theorem t : True := trivial\n".into(),
        diagnostics: vec![],
        cheats: vec![],
    };
    let verification = verify_math(&attempt);
    assert_eq!(verification.verdict, mm_primitive_core::Verdict::Fail);
}

#[test]
fn cheat_finding_fails_even_on_kernel_success() {
    let attempt = ProofAttempt {
        success: true,
        compilations: 1,
        final_source: "theorem t : True := sorry\n".into(),
        diagnostics: vec![],
        cheats: vec![mm_math_frame::CheatKind::Sorry],
    };
    let verification = verify_math(&attempt);
    assert_eq!(verification.verdict, mm_primitive_core::Verdict::Fail);
}
