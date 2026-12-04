//! Pattern verification: in-primitive checks wired to Phase 4.
//!
//! Planning/Execution end-states verify under `Profile::Workflow`
//! (`end_state_predicates`); Review/Voting verify through the critic and
//! selector contracts (reference + evidence citation), combined with
//! [`combine_verdict`] so a flattering critic or style-based pick fails.

use mm_primitive_core::{EvidenceResult, Verdict};
use mm_primitive_verify::{combine_verdict, CheckId, CheckOutcome};

/// Verification of one pattern run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatternVerification {
    /// Phase 4 verdict.
    pub verdict: Verdict,
    /// Per-check outcomes.
    pub outcomes: Vec<CheckOutcome>,
}

/// Verify a planning/execution end-state (predicates over declared artifacts).
#[must_use]
pub fn verify_end_state(predicates_hold: bool, ran: bool) -> PatternVerification {
    let outcome = CheckOutcome {
        check: CheckId("end_state_predicates".into()),
        required: true,
        result: if !ran {
            EvidenceResult::Inconclusive
        } else if predicates_hold {
            EvidenceResult::Pass
        } else {
            EvidenceResult::Fail
        },
        conflict: false,
    };
    let outcomes = vec![outcome];
    PatternVerification {
        verdict: combine_verdict(&outcomes),
        outcomes,
    }
}

/// Verify a review/voting outcome: critic referenced the candidate and the
/// selector cited evidence.
#[must_use]
pub fn verify_selection(
    critic_referenced: bool,
    selector_cited: bool,
    ran: bool,
) -> PatternVerification {
    let critic = CheckOutcome {
        check: CheckId("critic_references_artifact".into()),
        required: true,
        result: if !ran {
            EvidenceResult::Inconclusive
        } else if critic_referenced {
            EvidenceResult::Pass
        } else {
            EvidenceResult::Fail
        },
        conflict: false,
    };
    let selector = CheckOutcome {
        check: CheckId("selector_cites_evidence".into()),
        required: true,
        result: if !ran {
            EvidenceResult::Inconclusive
        } else if selector_cited {
            EvidenceResult::Pass
        } else {
            EvidenceResult::Fail
        },
        conflict: false,
    };
    let outcomes = vec![critic, selector];
    PatternVerification {
        verdict: combine_verdict(&outcomes),
        outcomes,
    }
}
