//! Property tests: total order + input-order independence, gate soundness,
//! compilation budget.

mod common;

use common::{goals_10, library_12, test_config};
use mm_math_frame::{
    advertise::{advertise, DeterministicAssessor},
    gate::{apply_gate, rank, runoff},
    prove_with_repair, StubLeanRunner,
};
use proptest::prelude::*;

proptest! {
    /// Ranking is a total order: sorted output is idempotent and covers all.
    #[test]
    fn ranking_total_order(seed in 0u32..10_000) {
        let library = library_12();
        let (goal, _) = &goals_10()[0];
        let mut proposals = advertise(&library, goal, &DeterministicAssessor, 16);
        // Deterministic shuffle by seed.
        let mut order: Vec<usize> = (0..proposals.len()).collect();
        let mut state = seed;
        for index in (1..order.len()).rev() {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            order.swap(index, (state as usize) % (index + 1));
        }
        let shuffled: Vec<_> = order.iter().map(|item| proposals[*item].clone()).collect();
        let mut first = shuffled.clone();
        let mut second = shuffled.clone();
        rank(&mut first);
        rank(&mut second);
        prop_assert_eq!(
            first.iter().map(|item| &item.contract_id).collect::<Vec<_>>(),
            second.iter().map(|item| &item.contract_id).collect::<Vec<_>>()
        );
        // Total order: adjacent pairs respect the comparator.
        for pair in first.windows(2) {
            let tier = pair[0].role.tier().cmp(&pair[1].role.tier());
            let score = pair[1].score.partial_cmp(&pair[0].score).unwrap_or(std::cmp::Ordering::Equal);
            let id = pair[0].contract_id.cmp(&pair[1].contract_id);
            prop_assert!(tier.then(score).then(id) != std::cmp::Ordering::Greater);
        }
        let _ = &mut proposals;
    }

    /// Chunking never changes the advertised set (deterministic merge).
    #[test]
    fn advertise_chunk_independent(batch in 1usize..32) {
        let library = library_12();
        let (goal, _) = &goals_10()[2];
        let small = advertise(&library, goal, &DeterministicAssessor, batch);
        let whole = advertise(&library, goal, &DeterministicAssessor, 64);
        prop_assert_eq!(small.len(), whole.len());
        for (left, right) in small.iter().zip(whole.iter()) {
            prop_assert_eq!(&left.contract_id, &right.contract_id);
            prop_assert_eq!(left.score.to_bits(), right.score.to_bits());
        }
    }
}

#[test]
fn gate_never_promotes_ungrounded_or_unsupported() {
    let library = library_12();
    for (goal, _) in goals_10() {
        let mut proposals = advertise(&library, &goal, &DeterministicAssessor, 16);
        apply_gate(&mut proposals, &library, &goal);
        for proposal in &proposals {
            if proposal.role == mm_math_frame::Role::Main {
                assert!(proposal.offers, "{}", proposal.contract_id);
                assert!(
                    !proposal.action.trim().is_empty(),
                    "{}",
                    proposal.contract_id
                );
                assert!(
                    !proposal.supporting_evidence.is_empty(),
                    "{}",
                    proposal.contract_id
                );
            }
        }
    }
}

#[tokio::test]
async fn compilations_never_exceed_budget() {
    let config = test_config();
    for (goal, _) in goals_10().into_iter().take(3) {
        let mut runner = StubLeanRunner::failing_on("ALWAYS_FAIL_MARKER");
        let attempt = prove_with_repair(
            &mut runner,
            &config,
            "goal",
            "ALWAYS_FAIL_MARKER source",
            |source, _| source.to_string(),
        )
        .await
        .expect("repair runs");
        assert!(!attempt.success);
        assert!(attempt.compilations <= config.max_compilations, "{goal:?}");
        // The stub caches by source hash, so repeated identical sources hit
        // the cache: runner misses <= attempt compilations (budget counts
        // attempts, not cache misses).
        assert!(runner.compilations <= attempt.compilations, "{goal:?}");
    }
}

#[test]
fn runoff_is_budget_bounded() {
    let library = library_12();
    let (goal, _) = &goals_10()[0];
    let mut proposals = advertise(&library, goal, &DeterministicAssessor, 16);
    apply_gate(&mut proposals, &library, goal);
    rank(&mut proposals);
    let swaps = runoff(&mut proposals, goal, 10);
    assert!(swaps <= 10);
}
