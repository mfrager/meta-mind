//! P9 exit gate: three-valued resolution is wired to Phase 4 verification
//! under the `Navigation` profile. A resolved run passes; an open need is
//! inconclusive and never a pass; contradictory evidence fails.

mod common;

use mm_navigation_frame::{
    evidence, InitialNeed, NavConfig, NeedGraph, NeedUpdate, Resolution, SearchRequest, Synthesizer,
};
use mm_primitive_core::{EvidenceResult, Verdict};

#[tokio::test]
async fn a_resolved_run_passes_navigation_verification() {
    let report = common::run_space(
        &common::spec_space(),
        SearchRequest::new("task-ver-1", "ledger hold compaction")
            .with_needs(common::integration_needs()),
        NavConfig::default(),
    )
    .await;
    let verification = report.verify();
    assert_eq!(verification.verdict, Verdict::Pass);
    assert_eq!(verification.outcomes.len(), 3);
    for outcome in &verification.outcomes {
        assert_eq!(outcome.result, EvidenceResult::Pass);
        assert!(outcome.required);
    }
}

#[test]
fn an_open_required_need_can_never_pass() {
    let graph = NeedGraph::seed(
        "task-ver-2",
        &[InitialNeed::new("How long is ledger retention")],
    );
    let report = Synthesizer::default().synthesize(&graph, &[]);
    let verification = mm_navigation_frame::verify_navigation(&graph, &report);
    assert_eq!(verification.verdict, Verdict::Inconclusive);
    let status = verification
        .outcomes
        .iter()
        .find(|outcome| outcome.check.0 == "need_status")
        .expect("need_status");
    assert_eq!(status.result, EvidenceResult::Inconclusive);
    assert!(!status.conflict);
}

#[test]
fn contradictory_evidence_fails_with_both_sides_kept() {
    let mut graph = NeedGraph::seed(
        "task-ver-3",
        &[InitialNeed::new("How long is ledger retention")],
    );
    let positive = evidence("billing", "p", "Ledger retention is 90 days by default.");
    let negative = evidence("policy", "n", "Ledger retention is not 90 days by default.");
    graph
        .apply(
            NeedUpdate::Resolve {
                id: "need:1".into(),
                evidence: vec![positive.id.clone(), negative.id.clone()],
            },
            3,
        )
        .expect("resolve");
    assert_eq!(graph.needs[0].resolution, Resolution::Resolved);

    let report = Synthesizer::default().synthesize(&graph, &[positive, negative]);
    let verification = mm_navigation_frame::verify_navigation(&graph, &report);
    assert_eq!(verification.verdict, Verdict::Fail);
    let status = verification
        .outcomes
        .iter()
        .find(|outcome| outcome.check.0 == "need_status")
        .expect("need_status");
    assert_eq!(status.result, EvidenceResult::Fail);
    assert!(status.conflict);
    assert_eq!(report.rows.len(), 2);
}

#[test]
fn the_support_matrix_requires_evidence_for_every_claim() {
    let mut graph = NeedGraph::seed(
        "task-ver-4",
        &[InitialNeed::new("How long is ledger retention")],
    );
    let retention = evidence("billing", "r", "Ledger retention is 90 days.");
    graph
        .apply(
            NeedUpdate::Resolve {
                id: "need:1".into(),
                evidence: vec![retention.id.clone()],
            },
            3,
        )
        .expect("resolve");
    let report = Synthesizer::default().synthesize(&graph, &[retention]);
    let verification = mm_navigation_frame::verify_navigation(&graph, &report);
    assert_eq!(verification.verdict, Verdict::Pass);
    assert!(report
        .rows
        .iter()
        .all(|row| !row.evidence.is_empty() && row.need == "need:1"));
}
