//! Unit: pattern termination, critic-reference check, selector contract,
//! revision merge, publish checks per family, autonomy profile application.

mod common;

use std::collections::BTreeMap;

use common::{
    default_composition, draft, evidence_selector, honest_critic_round, revise_append, seeded_pool,
    three_candidates, valid_candidate,
};
use mm_agent_frame::{
    apply_profile, justification_cites_evidence, normalize_signature, organize, required_checks,
    run_planning, run_review, run_voting, verify_end_state, verify_selection, Acceptance,
    AutonomyProfile, Family, Guidance, RevisionManager,
};

#[test]
fn review_terminates_within_cap() {
    let critic_state = std::cell::RefCell::new(honest_critic_round());
    let run = run_review(draft(), 3, revise_append, |candidate| {
        critic_state.borrow_mut()(candidate, 0)
    });
    assert!(run.iterations <= 3);
    assert!(run.converged);
    assert!(run.accepted.is_some());
    assert!(!run.transcript.is_empty());
}

#[test]
fn review_cap_stops_without_criteria() {
    let run = run_review(draft(), 2, revise_append, |candidate| {
        mm_agent_frame::Critique {
            candidate_id: candidate.id.clone(),
            quotes_candidate: "retries twice".into(),
            criteria_met: false,
            required_changes: vec!["more".into()],
        }
    });
    assert!(!run.converged);
    assert_eq!(run.iterations, 2);
    assert!(run.accepted.is_none());
}

#[test]
fn critic_must_reference_candidate() {
    let candidate = draft();
    let good = mm_agent_frame::Critique {
        candidate_id: candidate.id.clone(),
        quotes_candidate: "retries twice".into(),
        criteria_met: true,
        required_changes: vec![],
    };
    assert!(good.references_candidate(&candidate));
    let bad = common::flattering_critic(&candidate);
    assert!(!bad.references_candidate(&candidate));
    // A flattering critic fails verification even when claiming met.
    let verification = verify_selection(false, true, true);
    assert_eq!(verification.verdict, mm_primitive_core::Verdict::Fail);
}

#[test]
fn selector_contract_requires_evidence_citation() {
    let candidates = three_candidates();
    let run = run_voting(candidates.clone(), 3, evidence_selector);
    assert_eq!(run.selected, "b");
    assert!(justification_cites_evidence(&run, &candidates));
    let run = run_voting(candidates.clone(), 3, common::style_selector);
    assert!(!justification_cites_evidence(&run, &candidates));
    let verification = verify_selection(true, false, true);
    assert_eq!(verification.verdict, mm_primitive_core::Verdict::Fail);
}

#[test]
fn voting_transcript_is_only_evidence() {
    let candidates = three_candidates();
    let run = run_voting(candidates, 3, evidence_selector);
    // Every transcript payload is text: kinds are candidate/choice only.
    for message in &run.transcript {
        assert!(["candidate", "choice"].contains(&message.kind.as_str()));
        assert!(!message.text.is_empty());
    }
}

#[test]
fn revision_merge_preserves_and_records() {
    let mut artifacts = BTreeMap::new();
    artifacts.insert("a".into(), "keep me".into());
    artifacts.insert("b".into(), "fix me".into());
    let mut manager = RevisionManager::new(
        Acceptance {
            required_checks: vec!["build".into()],
            threshold: "all".into(),
        },
        artifacts,
        3,
    );
    manager
        .round(
            &[mm_agent_frame::ImplicatedNode {
                node: "b".into(),
                artifact_hash: "old".into(),
            }],
            &[],
            [("b".into(), "fixed".into())].into_iter().collect(),
            "report-1",
            None,
        )
        .expect("round applies");
    assert_eq!(manager.artifacts()["a"], "keep me");
    assert_eq!(manager.artifacts()["b"], "fixed");
    let rows = &manager.ledger().rows;
    assert!(rows
        .iter()
        .any(|row| row.node == "a" && row.disposition == mm_agent_frame::Disposition::Preserved));
    assert!(rows
        .iter()
        .any(|row| row.node == "b" && row.disposition == mm_agent_frame::Disposition::Revised));
}

#[test]
fn publish_checks_per_family() {
    for family in [
        Family::Tool,
        Family::Code,
        Family::Math,
        Family::Knowledge,
        Family::Harness,
        Family::Dev,
    ] {
        let checks = required_checks(family);
        assert!(!checks.is_empty(), "{family:?} must have domain checks");
        let candidate = valid_candidate("x", family);
        let mut registry = mm_agent_frame::Registry::new();
        let result = registry.publish(&candidate, true, false, "1.0.0");
        assert!(result.is_ok(), "{family:?} valid candidate must publish");
    }
}

#[test]
fn autonomy_profile_application() {
    for (guidance, hints, deps, skeleton) in [
        (Guidance::Minimal, 1, false, false),
        (Guidance::Moderate, 4, true, false),
        (Guidance::Structured, 8, true, true),
    ] {
        let scaffolding = apply_profile(&AutonomyProfile {
            model_id: "m".into(),
            reasoning_tier: "t".into(),
            guidance,
        });
        assert_eq!(scaffolding.hint_density, hints);
        assert_eq!(scaffolding.suggest_dependencies, deps);
        assert_eq!(scaffolding.propose_skeleton, skeleton);
    }
}

#[test]
fn planning_completes_multistep_fixture() {
    let run = run_planning(
        vec!["parse".into(), "edit".into(), "test".into()],
        3,
        |plan| (plan.len(), "all green".into()),
        |plan, _| plan.to_vec(),
    );
    assert!(run.done && run.completed == 3);
    let verification = verify_end_state(true, true);
    assert_eq!(verification.verdict, mm_primitive_core::Verdict::Pass);
    let _ = (
        seeded_pool(),
        default_composition(),
        normalize_signature("x"),
        organize,
    );
}
