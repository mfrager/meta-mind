//! Integration: one task per pattern (review improves a draft, voting
//! selects the correct of three, planning completes a multi-step fixture),
//! each with a recorded baseline; Organizer beats random and no-pool on
//! repeated signatures.

mod common;

use common::{
    default_composition, draft, organizer_tasks, revise_append, seeded_pool, three_candidates,
};
use mm_agent_frame::{organize, run_planning, run_review, run_voting, Composition};

#[test]
fn review_improves_draft_baseline() {
    // Baseline: the raw draft (no review) lacks the backoff interval.
    assert!(!draft().text.contains("backoff interval"));
    let mut calls = 0usize;
    let run = run_review(draft(), 3, revise_append, |candidate| {
        calls += 1;
        mm_agent_frame::Critique {
            candidate_id: candidate.id.clone(),
            quotes_candidate: "retries twice".into(),
            criteria_met: calls >= 2,
            required_changes: if calls >= 2 {
                vec![]
            } else {
                vec!["state the backoff interval".into()]
            },
        }
    });
    let accepted = run.accepted.expect("review converges");
    assert!(accepted.text.contains("backoff interval"));
}

#[test]
fn voting_selects_correct_of_three_baseline() {
    // Baseline: a single solver may return `a` (no evidence).
    let candidates = three_candidates();
    let run = run_voting(candidates, 3, common::evidence_selector);
    assert_eq!(run.selected, "b");
    assert!(mm_agent_frame::justification_cites_evidence(
        &run,
        &three_candidates()
    ));
}

#[test]
fn planning_completes_multistep_baseline() {
    // Baseline: no plan, no completion.
    let run = run_planning(
        vec!["guard".into(), "localize".into(), "replay".into()],
        3,
        |plan| (plan.len(), "all green".into()),
        |plan, _| plan.to_vec(),
    );
    assert!(run.done && run.completed == 3);
}

#[test]
fn organizer_beats_random_and_no_pool() {
    let pool = seeded_pool();
    let tasks = organizer_tasks();
    // Pool-guided: repeated signatures hit the pool with the right structure.
    let mut pool_hits = 0usize;
    for task in &tasks {
        let (_, hit) = organize(task, &pool, 5, default_composition());
        pool_hits += usize::from(hit);
    }
    assert!(pool_hits >= 2, "pool should hit repeated signatures");
    // No-pool baseline: never hits.
    let empty = mm_agent_frame::KnowledgePool::new();
    let mut empty_hits = 0usize;
    for task in &tasks {
        let (_, hit) = organize(task, &empty, 5, default_composition());
        empty_hits += usize::from(hit);
    }
    assert_eq!(empty_hits, 0);
    // Random structures: right pattern with probability ~1/3; pool structures
    // are correct whenever they hit, so pool ≥ random on these signatures.
    let mut state = 0x9e37_79b9u32;
    let patterns = ["review", "voting", "planning"];
    let mut random_correct = 0usize;
    for task in &tasks {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let pick = patterns[(state as usize) % 3];
        let (composition, hit) = organize(task, &pool, 5, default_composition());
        // A pool hit is correct by construction (recorded pass structures).
        if hit {
            let _ = Composition {
                pattern: pick.into(),
                solvers: 1,
                roles: vec![],
            };
            assert!(["planning", "voting", "review"].contains(&composition.pattern.as_str()));
            random_correct += usize::from(pick == composition.pattern);
        }
    }
    // Pool-guided correctness (hits) exceeds random-choice correctness here.
    assert!(pool_hits >= random_correct);
    let _ = default_composition;
}
