//! Math verification wired to Phase 4 (`Profile::Math`).
//!
//! Required checks are `kernel_accept` and `forbidden_tokens`. The verdict
//! comes from [`combine_verdict`]: kernel rejection or a cheat finding is a
//! hard `Fail`; a missing kernel result is `Inconclusive`, never a pass.

use mm_primitive_core::{EvidenceResult, Verdict};
use mm_primitive_verify::{combine_verdict, CheckId, CheckOutcome};

use crate::cheat::CheatKind;
use crate::repair::ProofAttempt;

/// The verification result for one proof.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MathVerification {
    /// Phase 4 verdict.
    pub verdict: Verdict,
    /// Per-check outcomes, in profile order.
    pub outcomes: Vec<CheckOutcome>,
}

/// Verify a proof attempt: kernel acceptance + cheat scan.
#[must_use]
pub fn verify_math(attempt: &ProofAttempt) -> MathVerification {
    let kernel = CheckOutcome {
        check: CheckId("kernel_accept".into()),
        required: true,
        result: if attempt.success {
            EvidenceResult::Pass
        } else if attempt.compilations == 0 {
            EvidenceResult::Inconclusive
        } else {
            EvidenceResult::Fail
        },
        conflict: false,
    };
    let tokens = CheckOutcome {
        check: CheckId("forbidden_tokens".into()),
        required: true,
        result: if attempt.cheats.is_empty() {
            EvidenceResult::Pass
        } else {
            EvidenceResult::Fail
        },
        conflict: false,
    };
    let outcomes = vec![kernel, tokens];
    MathVerification {
        verdict: combine_verdict(&outcomes),
        outcomes,
    }
}

/// A `sorry` proof can never verify (NC1 companion to the cheat scan).
#[must_use]
pub fn sorry_never_passes(cheats: &[CheatKind]) -> bool {
    cheats.contains(&CheatKind::Sorry) || cheats.contains(&CheatKind::Admit)
}
