//! Harness verification wired to Phase 4 (`Profile::Harness`).
//!
//! Required checks are `structural_validity` and `guard_integrity`. The
//! verdict comes from [`combine_verdict`]: a structurally invalid plan or a
//! violated guard is a hard `Fail`; a missing plan is `Inconclusive`.

use mm_primitive_core::{EvidenceResult, Verdict};
use mm_primitive_verify::{combine_verdict, CheckId, CheckOutcome};

/// The verification result for one compiled harness.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarnessVerification {
    /// Phase 4 verdict.
    pub verdict: Verdict,
    /// Per-check outcomes, in profile order.
    pub outcomes: Vec<CheckOutcome>,
}

/// Verify a compiled harness: structural validity + guard integrity.
#[must_use]
pub fn verify_harness(
    structurally_valid: bool,
    guard_intact: bool,
    compiled: bool,
) -> HarnessVerification {
    let structural = CheckOutcome {
        check: CheckId("structural_validity".into()),
        required: true,
        result: if !compiled {
            EvidenceResult::Inconclusive
        } else if structurally_valid {
            EvidenceResult::Pass
        } else {
            EvidenceResult::Fail
        },
        conflict: false,
    };
    let guard = CheckOutcome {
        check: CheckId("guard_integrity".into()),
        required: true,
        result: if !compiled {
            EvidenceResult::Inconclusive
        } else if guard_intact {
            EvidenceResult::Pass
        } else {
            EvidenceResult::Fail
        },
        conflict: !guard_intact && compiled,
    };
    let outcomes = vec![structural, guard];
    HarnessVerification {
        verdict: combine_verdict(&outcomes),
        outcomes,
    }
}
