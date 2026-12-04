//! Verdict combination (O8): deterministic failure always wins.
//!
//! - Any required hard `Fail` ⇒ `Fail` (including conflicting evidence on
//!   the same check, which fails with both records kept).
//! - Else, every required check `Pass` (or advisory `Warning`) ⇒ `Pass`.
//! - Else (a required check missing or `Inconclusive`, or only soft
//!   results) ⇒ `Inconclusive`. `Inconclusive` never counts as pass.
//!
//! Non-required check outcomes never move the verdict; they are recorded
//! on the evidence but cannot fail (or pass) the round.

use mm_primitive_core::{EvidenceResult, Verdict};

use crate::profiles::CheckId;

/// One check's outcome for combination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckOutcome {
    /// Check name.
    pub check: CheckId,
    /// Whether the profile requires it.
    pub required: bool,
    /// Outcome.
    pub result: EvidenceResult,
    /// True when two records for this check disagree (Pass + Fail both
    /// present); conflict fails with both records kept.
    pub conflict: bool,
}

/// Combine check outcomes into a verdict.
#[must_use]
pub fn combine_verdict(outcomes: &[CheckOutcome]) -> Verdict {
    let mut saw_required = false;
    let mut all_required_settled = true;
    for outcome in outcomes {
        if !outcome.required {
            continue;
        }
        saw_required = true;
        if outcome.conflict {
            return Verdict::Fail;
        }
        match outcome.result {
            EvidenceResult::Fail => return Verdict::Fail,
            EvidenceResult::Pass | EvidenceResult::Warning => {}
            EvidenceResult::Inconclusive => {
                all_required_settled = false;
            }
        }
    }
    if saw_required && all_required_settled {
        Verdict::Pass
    } else {
        Verdict::Inconclusive
    }
}
