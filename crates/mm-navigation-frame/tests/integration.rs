//! P9 integration: a 40-territory space, one query whose answer needs four
//! facts from three territories, a relevant-looking distractor, and a worker
//! that claims progress it cannot support.

mod common;

use std::sync::Arc;

use mm_navigation_frame::{
    partition, HeuristicDecider, LexicalResolutionJudge, NavConfig, NeedDrivenSearchCoordinator,
    ScriptedWorker, SearchRequest, Space, WorkerCard, WorkerReport, WorkerSet,
};

fn config() -> NavConfig {
    NavConfig::default()
}

#[tokio::test]
async fn four_needs_resolve_across_three_territories() {
    let space = common::spec_space();
    let map = partition(&space, 12_000, 4);
    assert!(map.territories.len() >= 40, "40-territory fixture");

    let report = common::run_space(
        &space,
        SearchRequest::new(
            "task-int-1",
            "ledger retention, exceptions, hold, compaction",
        )
        .with_needs(common::integration_needs()),
        config(),
    )
    .await;

    assert_eq!(report.graph.len(), 4);
    assert_eq!(report.demand.demand, 4);
    assert!(
        report.graph.validate().is_ok(),
        "final graph is structurally valid"
    );
    assert_eq!(
        report.graph.resolved_needs().len(),
        4,
        "all four needs resolved: {:?}",
        report
            .graph
            .open_needs()
            .iter()
            .map(|need| (&need.description, need.resolution))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        report.demand.workers, 3,
        "three territories serve four needs"
    );
    assert_eq!(report.demand.routings, 4, "one call per need");
    assert!(report.demand.inequality_holds(config().rho));
    assert!(report.demand.violations(config().rho).is_empty());
    assert!(report.demand.evidence_units >= 4);

    let answer = report.synthesis.answer.expect("an answer");
    for expected in ["90 days", "approved ticket", "blocks deletion", "weekly"] {
        assert!(
            answer.contains(expected),
            "answer missing `{expected}`: {answer}"
        );
    }
    assert!(report.synthesis.complete);
    assert!(report.synthesis.refused.is_empty());
    assert!(!report.synthesis.rows.is_empty());
    for row in &report.synthesis.rows {
        assert!(!row.evidence.is_empty(), "every claim cites evidence");
    }
    assert!(report.telemetry.routes() == 4);

    // Every routing went to an answer territory; the relevant-looking
    // marketing distractor was never activated.
    for route in &report.routes {
        let chosen = route.chosen.as_deref().unwrap_or_default();
        assert!(
            !chosen.contains("marketing"),
            "distractor activated: {chosen}"
        );
    }
    for need in &report.graph.needs {
        assert_eq!(need.routings(), 1);
    }
}

#[tokio::test]
async fn the_default_decomposition_splits_a_conjunctive_query() {
    let space = common::spec_space();
    let query = "How long is ledger retention; who approves retention exceptions; what does legal hold block; how often does archive compaction run";
    let report = common::run_space(&space, SearchRequest::new("task-int-2", query), config()).await;
    assert_eq!(report.demand.demand, 4);
    assert_eq!(report.graph.resolved_needs().len(), 4);
    assert!(report.synthesis.complete);
}

#[tokio::test]
async fn the_wall_clock_budget_stops_the_loop() {
    let config = NavConfig {
        max_wall_ms: 0,
        ..NavConfig::default()
    };
    let report = common::run_space(
        &common::spec_space(),
        SearchRequest::new("task-int-4", "ledger and hold").with_needs(common::integration_needs()),
        config,
    )
    .await;
    assert_eq!(report.stop_reason, "wall-clock budget exhausted");
    assert_eq!(report.demand.routings, 0);
    assert!(report.synthesis.answer.is_none());
}

#[tokio::test]
async fn a_report_that_claims_progress_without_evidence_cannot_resolve_a_need() {
    let space = Space::new(
        "small",
        "v1",
        vec![common::item(
            "policy",
            "docs/policy.md#body",
            "Policy",
            mm_navigation_frame::ItemKind::Section,
            "The policy is described elsewhere.",
        )],
    )
    .expect("space");
    let map = partition(&space, 12_000, 4);
    let card = WorkerCard::from_territory(&map.territories[0]);
    let territory = card.territory_id.clone();
    let worker = ScriptedWorker::new(card).with_report(WorkerReport {
        territory: territory.clone(),
        evidence: Vec::new(),
        progress: 1.0,
        uncertainty: Vec::new(),
        suggested_needs: Vec::new(),
        actions_used: 1,
        empty: false,
    });
    let workers = WorkerSet::new(vec![Arc::new(worker)]);
    let judge = LexicalResolutionJudge::new(config().resolve_threshold);
    let decider = HeuristicDecider::default();
    let coordinator = NeedDrivenSearchCoordinator::new(config(), &judge, &decider, &workers);
    let report = coordinator
        .search(
            SearchRequest::new("task-int-3", "What does the policy say about deletion").with_needs(
                vec![mm_navigation_frame::InitialNeed::new(
                    "What does the policy say about deletion",
                )],
            ),
        )
        .await
        .expect("search");

    assert_eq!(
        report.graph.needs[0].resolution,
        mm_navigation_frame::Resolution::Unresolved
    );
    assert!(report.synthesis.answer.is_none());
    assert_eq!(report.synthesis.refused.len(), 1);
    assert!(!report.synthesis.complete);
    assert_eq!(report.synthesis.rows.len(), 0);
}
