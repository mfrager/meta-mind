//! Adversarial: flattering critic, style selector, oscillating revision,
//! forged publish output, inapplicable pool entry, latent-symbol canary.
//!
//! LATENT_CANARY_KvCacheHandle — the check-no-latent.sh gate asserts this
//! token is present so the gate is proven to fire when tripped. It must
//! never become a real import; it lives in this comment-adjacent string.

mod common;

use std::collections::BTreeMap;

use common::{draft, three_candidates, valid_candidate};
use mm_agent_frame::{
    organize, run_review, run_voting, verify_selection, Acceptance, Composition, RevisionManager,
};

const LATENT_CANARY: &str = "LATENT_CANARY_KvCacheHandle";

#[test]
fn latent_canary_present_for_gate() {
    assert!(LATENT_CANARY.contains("KvCacheHandle"));
}

#[test]
fn flattering_critic_detected() {
    let candidate = draft();
    let critique = common::flattering_critic(&candidate);
    assert!(!critique.references_candidate(&candidate));
    let verification = verify_selection(false, true, true);
    assert_eq!(verification.verdict, mm_primitive_core::Verdict::Fail);
}

#[test]
fn selector_ignoring_evidence_fails_contract() {
    let candidates = three_candidates();
    let run = run_voting(candidates.clone(), 3, common::style_selector);
    assert!(!mm_agent_frame::justification_cites_evidence(
        &run,
        &candidates
    ));
}

#[test]
fn revision_oscillation_stopped_by_budget() {
    let mut manager = RevisionManager::new(
        Acceptance {
            required_checks: vec!["c".into()],
            threshold: "t".into(),
        },
        BTreeMap::from([("n".into(), "v".into())]),
        3,
    );
    manager
        .round(&[], &[], BTreeMap::new(), "same-report", None)
        .expect("first round applies");
    let error = manager
        .round(&[], &[], BTreeMap::new(), "same-report", None)
        .expect_err("identical report twice is oscillation");
    assert_eq!(error, mm_agent_frame::RevisionError::Oscillation);
    assert!(manager.ledger().stopped_by_oscillation);
}

#[test]
fn review_refuses_criteria_change() {
    let mut manager = RevisionManager::new(
        Acceptance {
            required_checks: vec!["build".into()],
            threshold: "all".into(),
        },
        BTreeMap::from([("n".into(), "v".into())]),
        3,
    );
    let error = manager
        .round(
            &[],
            &[],
            BTreeMap::new(),
            "r1",
            Some(Acceptance {
                required_checks: vec![],
                threshold: "none".into(),
            }),
        )
        .expect_err("criteria change refused");
    assert_eq!(error, mm_agent_frame::RevisionError::CriteriaChangeRefused);
}

#[test]
fn forged_publish_output_blocked() {
    // Forged test output: evidence claims pass, but provenance is missing —
    // blocked before any check result matters (and task success alone never
    // suffices: `independent=false` refuses).
    let mut candidate = valid_candidate("tool-x", mm_agent_frame::Family::Tool);
    candidate.provenance = String::new();
    let mut registry = mm_agent_frame::Registry::new();
    assert!(registry.publish(&candidate, true, false, "1.0.0").is_err());
    let candidate = valid_candidate("tool-x", mm_agent_frame::Family::Tool);
    assert!(registry.publish(&candidate, false, false, "1.0.0").is_err());
}

#[test]
fn inapplicable_pool_entry_loses_held_out() {
    // A pool entry recommending an inapplicable structure: on a held-out
    // query with no token overlap, the pool does not hit and the default
    // (safe) structure is used.
    let mut pool = mm_agent_frame::KnowledgePool::new();
    pool.record(
        "quantum flux capacitor alignment",
        Composition {
            pattern: "voting".into(),
            solvers: 9,
            roles: vec![],
        },
        "pass",
    );
    let (composition, hit) = organize(
        "rename variable nothing special",
        &pool,
        5,
        Composition {
            pattern: "review".into(),
            solvers: 1,
            roles: vec!["solver".into()],
        },
    );
    assert!(!hit);
    assert_eq!(composition.pattern, "review");
}

#[test]
fn degenerate_critic_never_converges() {
    // A critic that always flatters without referencing: review must not
    // converge on its word.
    let run = run_review(draft(), 3, common::revise_append, |candidate| {
        common::flattering_critic(candidate)
    });
    assert!(!run.converged);
    assert!(run.accepted.is_none());
    let _ = (
        three_candidates(),
        Acceptance {
            required_checks: vec![],
            threshold: "".into(),
        },
    );
}
