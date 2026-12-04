//! P9 9.4: stage-1 ranking finds the right territory inside the candidate
//! bound, stage 2 can only choose a candidate, and routing is deterministic.

mod common;

use std::collections::BTreeMap;

use mm_navigation_frame::{
    partition, route, InitialNeed, NeedGraph, RouteChoice, RouteDecider, ScriptedDecider,
    Stage1Router, WorkerCard,
};

fn cards() -> Vec<WorkerCard> {
    let space = common::spec_space();
    let map = partition(&space, 12_000, 4);
    WorkerCard::cards(&map)
}

fn graph_with(description: &str) -> NeedGraph {
    NeedGraph::seed("task-r1", &[InitialNeed::new(description)])
}

#[test]
fn each_integration_need_finds_its_answer_territory_in_the_candidate_bound() {
    let cards = cards();
    let router = Stage1Router { bound: 8 };
    let cases = [
        ("How long is ledger retention", "billing-retention-md"),
        ("Who approves retention exceptions", "billing-retention-md"),
        ("What does legal hold block", "legal-hold-md"),
        ("How often does archive compaction run", "archive-md"),
    ];
    for (description, expected) in cases {
        let graph = graph_with(description);
        let need = &graph.needs[0];
        let decision = route(
            need,
            &graph,
            &cards,
            &[],
            router,
            &mm_navigation_frame::HeuristicDecider::default(),
        );
        assert!(decision.candidates.len() <= 8);
        let chosen = decision.chosen.expect("a route");
        assert!(
            chosen.contains(expected),
            "need `{description}` routed to {chosen}, expected {expected}"
        );
        assert!(!decision.candidates.is_empty());
        for candidate in &decision.candidates {
            assert!(candidate.fused > 0.0);
        }
    }
}

#[test]
fn the_candidate_bound_is_respected_and_tried_territories_are_excluded() {
    let cards = cards();
    let router = Stage1Router { bound: 3 };
    let graph = graph_with("How long is ledger retention");
    let need = &graph.needs[0];
    let limited = route(
        need,
        &graph,
        &cards,
        &[],
        router,
        &mm_navigation_frame::HeuristicDecider::default(),
    );
    assert_eq!(limited.candidates.len(), 3);

    let chosen = limited.chosen.clone().expect("route");
    let excluded = route(
        need,
        &graph,
        &cards,
        std::slice::from_ref(&chosen),
        router,
        &mm_navigation_frame::HeuristicDecider::default(),
    );
    assert!(!excluded
        .candidates
        .iter()
        .any(|candidate| candidate.territory == chosen));
    assert!(excluded.excluded.contains(&chosen));
}

#[test]
fn a_scripted_stage_two_cannot_choose_outside_the_candidate_list() {
    let cards = cards();
    let graph = graph_with("How long is ledger retention");
    let need = &graph.needs[0];
    let mut picks = BTreeMap::new();
    picks.insert("need:1".to_string(), "territory:absent".to_string());
    let decider = ScriptedDecider::new(picks);
    let decision = route(
        need,
        &graph,
        &cards,
        &[],
        Stage1Router { bound: 4 },
        &decider,
    );
    assert!(decision.chosen.is_none());
    assert!(decision.reason.contains("outside the candidate bound"));
}

#[test]
fn stage_one_is_deterministic() {
    let cards = cards();
    let graph = graph_with("What does legal hold block");
    let need = &graph.needs[0];
    let router = Stage1Router { bound: 8 };
    let first = router.rank(need, &cards, &[]);
    let second = router.rank(need, &cards, &[]);
    assert_eq!(first, second);
}

#[test]
fn lexical_hits_outrank_trigram_only_matches() {
    let space = mm_navigation_frame::Space::new(
        "small",
        "v1",
        vec![
            common::item(
                "hit",
                "a/hit.md#body",
                "Retention Policy",
                mm_navigation_frame::ItemKind::Section,
                "The retention policy is documented here.",
            ),
            common::item(
                "noise",
                "b/noise.md#body",
                "Zone Handbook",
                mm_navigation_frame::ItemKind::Section,
                "zone handbook material for another team",
            ),
        ],
    )
    .expect("space");
    let map = partition(&space, 12_000, 4);
    let cards = WorkerCard::cards(&map);
    let graph = graph_with("retention policy");
    let ranked = Stage1Router { bound: 2 }.rank(&graph.needs[0], &cards, &[]);
    assert_eq!(ranked.len(), 2);
    assert!(ranked[0].territory.contains("hit"));
    assert!(ranked[1].sparse <= ranked[0].sparse);
}

#[test]
fn a_decider_sees_only_the_need_graph_and_candidates() {
    // The contract is structural: `RouteDecider::decide` takes a need, the
    // graph, and candidate cards. There is no parameter through which worker
    // content could arrive.
    struct Recorder;
    impl RouteDecider for Recorder {
        fn decide(
            &self,
            need: &mm_navigation_frame::InformationNeed,
            _graph: &NeedGraph,
            candidates: &[mm_navigation_frame::Candidate],
        ) -> RouteChoice {
            RouteChoice {
                chosen: candidates
                    .first()
                    .map(|candidate| candidate.territory.clone()),
                reason: format!("{} candidates for {}", candidates.len(), need.id),
            }
        }
    }
    let cards = cards();
    let graph = graph_with("What does legal hold block");
    let decision = route(
        &graph.needs[0],
        &graph,
        &cards,
        &[],
        Stage1Router { bound: 2 },
        &Recorder,
    );
    assert!(decision.chosen.is_some());
    assert_eq!(decision.candidates.len(), 2);
}
