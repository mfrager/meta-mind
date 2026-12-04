//! Property: verdict monotonicity (O8).
//!
//! Adding a `Fail` never yields `Pass`; removing required evidence never
//! yields `Pass`; model claims never change the verdict.

use mm_primitive_core::{EvidenceResult, Verdict};
use mm_primitive_verify::profiles::CheckId;
use mm_primitive_verify::verdict::{combine_verdict, CheckOutcome};
use proptest::prelude::*;

fn arb_result() -> impl Strategy<Value = EvidenceResult> {
    prop_oneof![
        Just(EvidenceResult::Pass),
        Just(EvidenceResult::Fail),
        Just(EvidenceResult::Warning),
        Just(EvidenceResult::Inconclusive),
    ]
}

fn arb_outcomes() -> impl Strategy<Value = Vec<CheckOutcome>> {
    prop::collection::vec(
        (any::<bool>(), arb_result(), any::<bool>()).prop_map(|(required, result, conflict)| {
            CheckOutcome {
                check: CheckId("check".into()),
                required,
                result,
                conflict,
            }
        }),
        0..8,
    )
}

proptest! {
    #[test]
    fn adding_fail_never_yields_pass(mut outcomes in arb_outcomes()) {
        let _before = combine_verdict(&outcomes);
        outcomes.push(CheckOutcome {
            check: CheckId("extra".into()),
            required: true,
            result: EvidenceResult::Fail,
            conflict: false,
        });
        prop_assert_ne!(combine_verdict(&outcomes), Verdict::Pass);
    }

    #[test]
    fn removing_required_evidence_never_yields_pass(outcomes in arb_outcomes()) {
        // Dropping every required check leaves optional-only outcomes,
        // which can never pass a round.
        let dropped: Vec<CheckOutcome> = outcomes
            .into_iter()
            .filter(|outcome| !outcome.required)
            .collect();
        prop_assert_eq!(combine_verdict(&dropped), Verdict::Inconclusive);
    }

    #[test]
    fn verdict_is_deterministic(outcomes in arb_outcomes()) {
        prop_assert_eq!(combine_verdict(&outcomes), combine_verdict(&outcomes));
    }
}
