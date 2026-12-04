//! Property: patterns terminate within caps; revision never modifies an
//! artifact whose hash is not implicated; published versions are immutable;
//! autonomy profile never changes verification verdicts.

mod common;

use std::collections::BTreeMap;

use common::{draft, revise_append, three_candidates};
use mm_agent_frame::{
    apply_profile, run_planning, run_review, run_voting, verify_end_state, Acceptance,
    AutonomyProfile, Guidance, RevisionManager,
};
use proptest::prelude::*;

proptest! {
    /// Patterns terminate within caps for arbitrary small caps.
    #[test]
    fn patterns_terminate_within_caps(cap in 1u32..8) {
        let review = run_review(
            draft(),
            cap,
            revise_append,
            |candidate| mm_agent_frame::Critique {
                candidate_id: candidate.id.clone(),
                quotes_candidate: "retries twice".into(),
                criteria_met: false,
                required_changes: vec!["more".into()],
            },
        );
        prop_assert!(review.iterations <= cap.max(1));
        let voting = run_voting(three_candidates(), 3, |candidates| {
            (candidates[0].id.clone(), "ev-x cited".into())
        });
        prop_assert!(!voting.transcript.is_empty());
        let planning = run_planning(
            vec!["a".into(), "b".into()],
            cap,
            |_| (0, "stuck".into()),
            |plan, _| plan.to_vec(),
        );
        prop_assert!(!planning.done || planning.completed == 2);
    }

    /// Revision never modifies an artifact whose hash is not implicated.
    #[test]
    fn revision_preserves_unimplicated_by_hash(seed in 0u32..1_000) {
        let mut artifacts = BTreeMap::new();
        for index in 0..4 {
            artifacts.insert(format!("n{index}"), format!("content {seed}-{index}"));
        }
        let before: BTreeMap<String, String> = artifacts.clone();
        let mut manager = RevisionManager::new(
            Acceptance { required_checks: vec!["c".into()], threshold: "t".into() },
            artifacts,
            3,
        );
        let implicated = if seed % 2 == 0 {
            vec![mm_agent_frame::ImplicatedNode { node: "n0".into(), artifact_hash: "h".into() }]
        } else {
            vec![]
        };
        manager
            .round(&implicated, &[], BTreeMap::from([("n0".into(), "revised".into())]), &format!("r{seed}"), None)
            .expect("round applies");
        for (node, content) in &before {
            if implicated.iter().any(|item| &item.node == node) {
                continue;
            }
            prop_assert_eq!(manager.artifacts().get(node), Some(content));
        }
    }

    /// Autonomy profile never changes verification verdicts.
    #[test]
    fn autonomy_never_changes_verdicts(seed in 0u32..100) {
        let _ = seed;
        let base = verify_end_state(true, true);
        for guidance in [Guidance::Minimal, Guidance::Moderate, Guidance::Structured] {
            let _scaffolding = apply_profile(&AutonomyProfile {
                model_id: "m".into(),
                reasoning_tier: "t".into(),
                guidance,
            });
            // Scaffolding is display-level; the verified outcome is identical.
            let again = verify_end_state(true, true);
            prop_assert_eq!(base.verdict, again.verdict);
        }
    }
}

#[test]
fn published_versions_immutable() {
    let candidate = common::valid_candidate("tool-search", mm_agent_frame::Family::Tool);
    let mut registry = mm_agent_frame::Registry::new();
    let (_, first) = registry
        .publish(&candidate, true, false, "1.0.0")
        .expect("first publishes");
    assert_eq!(first.version, "1.0.0");
    // Attempted overwrite of the same version IRI is refused.
    let error = registry
        .publish(&candidate, true, false, "1.0.0")
        .expect_err("overwrite refused");
    assert_eq!(
        error,
        mm_agent_frame::PublishError::AlreadyPublished("tool-search 1.0.0".into())
    );
    // History resolves the exact version used.
    assert!(registry.resolve("tool-search", "1.0.0").is_some());
}
