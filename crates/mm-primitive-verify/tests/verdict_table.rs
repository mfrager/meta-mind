//! Unit: verdict combination table (all 3^3 combinations for N=3 checks).
//!
//! Checks A and B are required, C is optional; each is Pass / Fail /
//! Missing. The table pins the rule: any required Fail ⇒ Fail; all
//! required settled Pass ⇒ Pass; else Inconclusive. Optional C never
//! moves the verdict.

use mm_primitive_core::{EvidenceResult, Verdict};
use mm_primitive_verify::profiles::CheckId;
use mm_primitive_verify::verdict::{combine_verdict, CheckOutcome};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    Pass,
    Fail,
    Missing,
}

/// A missing check is an explicit `Inconclusive` outcome: the combiner
/// only sees outcomes, so the engine materializes absence (the unit under
/// test here is the combination rule, not absence detection).
fn outcome(name: &str, required: bool, slot: Slot) -> CheckOutcome {
    let result = match slot {
        Slot::Missing => EvidenceResult::Inconclusive,
        Slot::Pass => EvidenceResult::Pass,
        Slot::Fail => EvidenceResult::Fail,
    };
    CheckOutcome {
        check: CheckId(name.into()),
        required,
        result,
        conflict: false,
    }
}

fn expected(a: Slot, b: Slot, c: Slot) -> Verdict {
    // Optional C never matters.
    let _ = c;
    match (a, b) {
        (Slot::Fail, _) | (_, Slot::Fail) => Verdict::Fail,
        (Slot::Pass, Slot::Pass) => Verdict::Pass,
        _ => Verdict::Inconclusive,
    }
}

#[test]
fn verdict_combination_table() {
    let slots = [Slot::Pass, Slot::Fail, Slot::Missing];
    let mut covered = 0;
    for a in slots {
        for b in slots {
            for c in slots {
                let outcomes = vec![
                    outcome("a", true, a),
                    outcome("b", true, b),
                    outcome("c", false, c),
                ];
                assert_eq!(
                    combine_verdict(&outcomes),
                    expected(a, b, c),
                    "combination a={a:?} b={b:?} c={c:?}"
                );
                covered += 1;
            }
        }
    }
    assert_eq!(covered, 27, "all 3^3 combinations");
}

#[test]
fn conflicting_records_fail_with_both_kept() {
    let outcomes = vec![CheckOutcome {
        check: CheckId("tests".into()),
        required: true,
        result: EvidenceResult::Fail,
        conflict: true,
    }];
    assert_eq!(combine_verdict(&outcomes), Verdict::Fail);
}

#[test]
fn warning_does_not_block_pass() {
    let outcomes = vec![
        CheckOutcome {
            check: CheckId("tests".into()),
            required: true,
            result: EvidenceResult::Warning,
            conflict: false,
        },
        CheckOutcome {
            check: CheckId("lint".into()),
            required: true,
            result: EvidenceResult::Pass,
            conflict: false,
        },
    ];
    assert_eq!(combine_verdict(&outcomes), Verdict::Pass);
}

#[test]
fn empty_required_set_is_inconclusive() {
    assert_eq!(combine_verdict(&[]), Verdict::Inconclusive);
}
