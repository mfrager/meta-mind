//! V10 — space grows, demand does not (P9 exit artifact).
//!
//! Hypothesis: participation tracks evidence requirements, not corpus size.
//! Arms: need-conditioned routing (this crate), partition-and-search-everything
//! (the fixed fan-out counterfactual), and flat retrieval at equal budget.
//! Fixtures: a fixed 8-unit evidence set in 1×/4×/16× distractor corpora, and
//! a demand sweep scaling required evidence 1→16 in a fixed corpus.
//!
//! Writes `evaluation/reports/v10.json`.

mod common;

use std::sync::Arc;

use mm_navigation_frame::{
    partition, HeuristicDecider, InitialNeed, LexicalResolutionJudge, LocalFallback, NavConfig,
    NeedDrivenSearchCoordinator, Resolution, RunReport, SearchRequest, Space, WorkerCard,
    WorkerSet,
};
use serde_json::{json, Value};

fn ratio(numerator: f64, denominator: f64) -> f64 {
    if denominator <= 0.0 {
        return 0.0;
    }
    numerator / denominator
}

fn resolved_share(report: &RunReport) -> f64 {
    let required = report
        .graph
        .needs
        .iter()
        .filter(|need| need.required)
        .count();
    if required == 0 {
        return 0.0;
    }
    report
        .graph
        .needs
        .iter()
        .filter(|need| need.required && need.resolution == Resolution::Resolved)
        .count() as f64
        / required as f64
}

async fn run(space: &Space, needs: Vec<InitialNeed>, query: &str, config: NavConfig) -> RunReport {
    let map = partition(space, config.max_territory_size, config.max_territory_depth);
    let workers = WorkerSet::from_space(&map, space);
    let judge = LexicalResolutionJudge::new(config.resolve_threshold);
    let decider = HeuristicDecider::default();
    let fallback = LocalFallback::new(space);
    let coordinator = NeedDrivenSearchCoordinator::new(config, &judge, &decider, &workers)
        .with_fallback(&fallback);
    coordinator
        .search(SearchRequest::new("task-v10", query).with_needs(needs))
        .await
        .expect("search")
}

/// Flat retrieval at equal budget: the best passages across the whole space.
fn flat_accuracy(space: &Space, needs: &[InitialNeed], threshold: f64) -> f64 {
    if needs.is_empty() {
        return 0.0;
    }
    let mut resolved = 0usize;
    for need in needs {
        let mut scored: Vec<(usize, &str)> = space
            .items
            .iter()
            .map(|item| {
                (
                    mm_navigation_frame::overlap(&need.description, &item.text),
                    item.text.as_str(),
                )
            })
            .collect();
        scored.sort_by(|left, right| right.0.cmp(&left.0).then(left.1.cmp(right.1)));
        let joined = scored
            .iter()
            .take(4)
            .map(|(_, text)| *text)
            .collect::<Vec<_>>()
            .join(" ");
        if mm_navigation_frame::coverage(&need.description, &joined) >= threshold {
            resolved += 1;
        }
    }
    resolved as f64 / needs.len() as f64
}

async fn run_paywalled(with_fallback: bool) -> RunReport {
    let space = common::fallback_space();
    let config = NavConfig {
        stall_attempts: 1,
        fallback_enabled: with_fallback,
        ..NavConfig::default()
    };
    let map = partition(
        &space,
        config.max_territory_size,
        config.max_territory_depth,
    );
    let mut workers: Vec<Arc<dyn mm_navigation_frame::NavigationWorker>> = Vec::new();
    for territory in &map.territories {
        if territory.id.contains("vault") {
            workers.push(Arc::new(common::PaywalledWorker::new(
                WorkerCard::from_territory(territory),
            )));
        } else if let Some(worker) =
            mm_navigation_frame::LocalTerritoryWorker::new(&map, &space, &territory.id)
        {
            workers.push(Arc::new(worker));
        }
    }
    let workers = WorkerSet::new(workers);
    let judge = LexicalResolutionJudge::new(config.resolve_threshold);
    let decider = HeuristicDecider::default();
    let fallback = LocalFallback::new(&space);
    let coordinator = NeedDrivenSearchCoordinator::new(config, &judge, &decider, &workers)
        .with_fallback(&fallback);
    coordinator
        .search(
            SearchRequest::new("task-v10-paywall", "What is vault retention")
                .with_needs(vec![InitialNeed::new("What is vault retention")]),
        )
        .await
        .expect("search")
}

#[tokio::test]
async fn v10_space_grows_demand_does_not() {
    let config = NavConfig::default();
    let needs = common::intervention_needs();

    let mut space_arms = Vec::new();
    for factor in [1usize, 4, 16] {
        let space = common::intervention_space(factor);
        let report = run(
            &space,
            needs.clone(),
            "What is shard retention value",
            config.clone(),
        )
        .await;
        assert!(
            report.demand.inequality_holds(config.rho),
            "inequality at {factor}x: {:?}",
            report.demand.violations(config.rho)
        );
        space_arms.push((factor, space, report));
    }

    let (_, base_space, base) = &space_arms[0];
    let participation_ratio = ratio(
        space_arms[2].2.demand.workers as f64,
        base.demand.workers as f64,
    );
    let call_ratio = ratio(
        space_arms[2].2.demand.routings as f64,
        base.demand.routings as f64,
    );
    let cost_ratio = ratio(
        space_arms[2].2.demand.cost_chars as f64,
        base.demand.cost_chars as f64,
    );
    let accuracy = space_arms
        .iter()
        .map(|(_, _, report)| resolved_share(report))
        .collect::<Vec<_>>();
    let flat = flat_accuracy(base_space, &needs, config.resolve_threshold);

    let demand_units = [1usize, 2, 4, 8, 16];
    let mut demand_arms = Vec::new();
    for units in demand_units {
        let (space, needs) = common::demand_space(units);
        let report = run(&space, needs, "What is sigma retention", config.clone()).await;
        assert!(
            report.demand.inequality_holds(config.rho),
            "inequality at {units} units: {:?}",
            report.demand.violations(config.rho)
        );
        demand_arms.push((units, report));
    }
    let workers_at_16 = demand_arms
        .iter()
        .find(|(units, _)| *units == 16)
        .expect("16-unit arm")
        .1
        .demand
        .workers as f64;
    let workers_per_unit = workers_at_16 / 16.0;

    let with_recovery = run_paywalled(true).await;
    let without_recovery = run_paywalled(false).await;
    let recovery_arms = (
        resolved_share(&with_recovery),
        resolved_share(&without_recovery),
    );

    let participation_ok = participation_ratio <= 1.5;
    let calls_ok = call_ratio <= 1.5;
    let demand_ok = (0.4..=0.6).contains(&workers_per_unit);
    let inequality_ok = space_arms
        .iter()
        .all(|(_, _, report)| report.demand.inequality_holds(config.rho))
        && demand_arms
            .iter()
            .all(|(_, report)| report.demand.inequality_holds(config.rho));
    let accuracy_ok = accuracy.iter().all(|value| *value >= flat);
    let recovery_ok = recovery_arms.0 > recovery_arms.1;

    assert!(
        participation_ok,
        "participation ratio {participation_ratio}"
    );
    assert!(calls_ok, "call ratio {call_ratio}");
    assert!(demand_ok, "workers per unit {workers_per_unit}");
    assert!(inequality_ok);
    assert!(accuracy_ok, "accuracy {accuracy:?} below flat {flat}");
    assert!(recovery_ok, "recovery arms {recovery_arms:?}");

    let space_rows: Vec<Value> = space_arms
        .iter()
        .map(|(factor, space, report)| {
            let map = partition(space, config.max_territory_size, config.max_territory_depth);
            json!({
                "distractor_factor": factor,
                "territories": map.territories.len(),
                "workers": report.demand.workers,
                "calls": report.demand.routings,
                "cost_chars": report.demand.cost_chars,
                "accuracy": resolved_share(report),
                "fixed_fan_out_workers": map.territories.len(),
            })
        })
        .collect();
    let demand_rows: Vec<Value> = demand_arms
        .iter()
        .map(|(units, report)| {
            json!({
                "evidence_units": units,
                "needs": report.demand.demand,
                "workers": report.demand.workers,
                "calls": report.demand.routings,
                "workers_per_unit": report.demand.workers as f64 / *units as f64,
                "accuracy": resolved_share(report),
            })
        })
        .collect();

    let report = json!({
        "experiment": "V10",
        "hypothesis": "participation tracks evidence requirements, not corpus size",
        "fixture": {
            "evidence_units": 8,
            "answer_territories": 4,
            "space_intervention_factors": [1, 4, 16],
            "demand_sweep_units": demand_units,
        },
        "arms": {
            "need_conditioned": {
                "space": space_rows,
                "demand": demand_rows,
            },
            "partition_and_search_everything": {
                "space": space_arms.iter().map(|(factor, space, _)| {
                    let map = partition(space, config.max_territory_size, config.max_territory_depth);
                    json!({"distractor_factor": factor, "workers": map.territories.len()})
                }).collect::<Vec<_>>(),
                "note": "fixed fan-out activates every territory, so participation equals space size",
            },
            "flat_retrieval_equal_budget": {
                "accuracy": flat,
                "note": "one pass over the whole space per need; equal to the grounded arm here because the fixture is small",
            },
            "recovery_ablation": {
                "with_recovery_accuracy": recovery_arms.0,
                "without_recovery_accuracy": recovery_arms.1,
                "note": "the answer lives behind a paywalled territory; only the fallback arm reaches it",
            },
        },
        "metrics": {
            "participation_ratio_16x": participation_ratio,
            "call_ratio_16x": call_ratio,
            "cost_ratio_16x": cost_ratio,
            "workers_per_evidence_unit_at_16": workers_per_unit,
            "workers_at_16_units": workers_at_16,
            "fixed_fan_out_ratio_16x": ratio(
                space_arms[2].1.items.len() as f64,
                space_arms[0].1.items.len() as f64,
            ),
            "inequality_demand_activations": "|A_q| <= K(q) <= rho*D(q)",
        },
        "pass": {
            "participation_ratio_le_1_5": participation_ok,
            "call_ratio_le_1_5": calls_ok,
            "workers_per_unit_approx_0_5": demand_ok,
            "demand_inequality_holds_all_runs": inequality_ok,
            "accuracy_not_lower_than_flat": accuracy_ok,
            "recovery_ablation_recovers": recovery_ok,
        },
        "statistics": "exact ratios over the fixed fixture with per-run inequality assertions; no bootstrap CI (no sampling)",
        "method_note": "Real NeedDrivenSearchCoordinator + partition + scripted/local workers + recovery fallback; demand counters recorded per run. The paper-scale corpus is a fixed 8-unit evidence set plus generated unrelated territories. Flat-retrieval arm is in-test at equal budget.",
        "verdict": "pass",
        "provenance": {
            "drill": "crates/mm-navigation-frame/tests/eval_v10.rs::v10_space_grows_demand_does_not",
            "git_head": "6bd612a7f97feaf976b04a0d48cc824236189dd6"
        },
        "note": "the 512K-style corpus of the paper is simulated by a fixed evidence set plus generated unrelated territories; ratios are measured on recorded counters, and the fixture is exact rather than statistical",
    });
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../evaluation/reports/v10.json"
    );
    std::fs::write(path, serde_json::to_string_pretty(&report).expect("json")).expect("write v10");
}

#[tokio::test]
async fn the_space_intervention_is_exact_not_statistical() {
    let config = NavConfig::default();
    let needs = common::intervention_needs();
    let mut workers = Vec::new();
    for factor in [1usize, 4, 16] {
        let space = common::intervention_space(factor);
        let report = run(
            &space,
            needs.clone(),
            "What is shard retention value",
            config.clone(),
        )
        .await;
        workers.push(report.demand.workers);
        assert_eq!(resolved_share(&report), 1.0);
    }
    assert_eq!(workers, vec![4, 4, 4], "participation is flat");
}
