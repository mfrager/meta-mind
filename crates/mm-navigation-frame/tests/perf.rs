//! Perf: a routing decision p95 under 1 s at 200 territories, and 64 worker
//! calls inside ten minutes.

mod common;

use std::time::{Duration, Instant};

use mm_navigation_frame::{
    partition, HeuristicDecider, InitialNeed, ItemKind, NavConfig, NeedGraph, Space, SpaceItem,
    Stage1Router, WorkerCard, WorkerRequest,
};

fn wide_space(territories: usize) -> Space {
    let items: Vec<SpaceItem> = (0..territories)
        .map(|index| {
            common::item(
                &format!("item-{index:03}"),
                &format!("wide/t-{index:03}.md#body"),
                &format!("Territory {index:03} Ledger"),
                ItemKind::Section,
                &format!(
                    "Territory {index:03} records retention value {index:03} for ledger shard {index:03}."
                ),
            )
        })
        .collect();
    Space::new("wide", "v1", items).expect("space")
}

#[test]
fn routing_p95_under_one_second_at_two_hundred_territories() {
    let space = wide_space(200);
    let map = partition(&space, 12_000, 4);
    assert_eq!(map.territories.len(), 200);
    let cards = WorkerCard::cards(&map);
    let router = Stage1Router { bound: 8 };
    let decider = HeuristicDecider::default();
    let mut durations = Vec::new();
    for round in 0..40 {
        let description = format!(
            "Where is ledger retention value {:03} recorded",
            (round * 7) % 200
        );
        let graph = NeedGraph::seed("task-perf-1", &[InitialNeed::new(description)]);
        let started = Instant::now();
        let decision =
            mm_navigation_frame::route(&graph.needs[0], &graph, &cards, &[], router, &decider);
        durations.push(started.elapsed());
        assert!(decision.chosen.is_some());
        assert!(decision.candidates.len() <= 8);
    }
    durations.sort();
    let p95 = durations[durations.len() * 95 / 100];
    assert!(
        p95 < Duration::from_secs(1),
        "routing p95 was {p95:?} over {} rounds",
        durations.len()
    );
}

#[tokio::test]
async fn sixty_four_worker_calls_finish_inside_ten_minutes() {
    let space = common::spec_space();
    let config = NavConfig::default();
    let map = partition(
        &space,
        config.max_territory_size,
        config.max_territory_depth,
    );
    let workers = mm_navigation_frame::WorkerSet::from_space(&map, &space);
    let started = Instant::now();
    let mut calls = 0usize;
    for index in 0..64 {
        let territory = &map.territories[index % map.territories.len()];
        let worker = workers.get(&territory.id).expect("worker");
        let request = WorkerRequest {
            need_id: format!("need:{}", index % 4),
            description: "How long is ledger retention".into(),
            keywords: vec!["ledger".into(), "retention".into()],
            action_budget: config.worker_action_budget,
            max_evidence: config.max_evidence_per_report,
            exclude_territories: Vec::new(),
        };
        let report = worker.search(&request).await.expect("search");
        assert!(report.actions_used <= config.worker_action_budget);
        calls += 1;
    }
    assert_eq!(calls, 64);
    assert!(
        started.elapsed() < Duration::from_secs(600),
        "64 worker calls took {:?}",
        started.elapsed()
    );
}

#[test]
fn partition_of_ten_thousand_items_stays_linear() {
    let space = wide_space(10_000);
    let started = Instant::now();
    let map = partition(&space, 12_000, 4);
    let elapsed = started.elapsed();
    assert_eq!(map.territories.len(), 10_000);
    assert!(
        elapsed < Duration::from_secs(30),
        "10k-item partition took {elapsed:?}"
    );
}
