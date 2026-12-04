//! P9 9.5: stall detection, the reframe → reroute → fallback order, the
//! routings budget, and an ablation showing recovery is what recovers.

mod common;

use std::sync::Arc;

use mm_navigation_frame::{
    partition, Attempt, HeuristicDecider, InitialNeed, LexicalResolutionJudge, LocalFallback,
    NavConfig, NeedDrivenSearchCoordinator, NeedGraph, RecoveryAction, RecoveryPolicy, Resolution,
    RouteChoice, RouteDecider, SearchRequest, StallDetector, WorkerCard, WorkerSet,
};

fn empty_attempt(routing: u32, progress: f64, empty: bool) -> Attempt {
    Attempt {
        routing,
        territory: "t".into(),
        evidence: 0,
        progress,
        actions: 0,
        empty,
        resolution: Resolution::Unresolved,
        rationale: "test".into(),
        recovery: None,
    }
}

#[test]
fn the_stall_detector_needs_a_window_of_non_advancing_attempts() {
    let detector = StallDetector { stall_attempts: 2 };
    let mut graph = NeedGraph::seed("task-rec-1", &[InitialNeed::new("need")]);
    assert!(!detector.stalled(&graph.needs[0]), "no attempts yet");
    graph
        .record_attempt("need:1", empty_attempt(1, 0.0, true))
        .expect("attempt");
    assert!(
        !detector.stalled(&graph.needs[0]),
        "one attempt is not a stall"
    );
    graph
        .record_attempt("need:1", empty_attempt(2, 0.0, true))
        .expect("attempt");
    assert!(detector.stalled(&graph.needs[0]), "two flat attempts stall");

    let mut advancing = NeedGraph::seed("task-rec-2", &[InitialNeed::new("need")]);
    advancing
        .record_attempt("need:1", empty_attempt(1, 0.0, false))
        .expect("attempt");
    advancing
        .record_attempt("need:1", empty_attempt(2, 0.4, false))
        .expect("attempt");
    assert!(!detector.stalled(&advancing.needs[0]));
}

#[test]
fn recovery_order_is_reframe_then_reroute_then_fallback() {
    let space = common::spec_space();
    let map = partition(&space, 12_000, 4);
    let cards = WorkerCard::cards(&map);
    let graph = NeedGraph::seed(
        "task-rec-3",
        &[InitialNeed::new("How long is ledger retention")],
    );
    let mut need = graph.needs[0].clone();
    need.attempts.push(empty_attempt(1, 0.0, true));
    need.attempts.push(empty_attempt(2, 0.0, true));

    let policy = RecoveryPolicy {
        rho: 3,
        fallback_enabled: true,
    };
    let first = policy
        .plan(&need, &cards, &[], "stalled")
        .expect("reframe plan");
    assert_eq!(first.action, RecoveryAction::Reframe);
    assert!(first.description.as_deref().unwrap_or_default().len() > need.description.len());

    need.narrowed = true;
    let second = policy
        .plan(&need, &cards, &[], "stalled")
        .expect("reroute plan");
    assert_eq!(second.action, RecoveryAction::Reroute);

    need.attempts.last_mut().expect("attempt").recovery = Some(RecoveryAction::Reroute);
    let third = policy
        .plan(&need, &cards, &["territory:a".into()], "stalled")
        .expect("fallback plan");
    assert_eq!(third.action, RecoveryAction::Fallback);

    need.attempts.push(empty_attempt(3, 0.0, true));
    need.attempts.last_mut().expect("attempt").recovery = Some(RecoveryAction::Fallback);
    assert!(policy
        .plan(&need, &cards, &["territory:a".into()], "stalled")
        .is_none());
}

#[test]
fn rho_bounds_every_need_including_recovery() {
    let policy = RecoveryPolicy {
        rho: 2,
        fallback_enabled: true,
    };
    let mut graph = NeedGraph::seed("task-rec-4", &[InitialNeed::new("need")]);
    graph
        .record_attempt("need:1", empty_attempt(1, 0.0, true))
        .expect("attempt");
    graph
        .record_attempt("need:1", empty_attempt(2, 0.0, true))
        .expect("attempt");
    assert!(policy.plan(&graph.needs[0], &[], &[], "spent").is_none());
}

/// Stage-2 stand-in that only routes a vague need to a decoy and a narrowed
/// need to the answer territory (what an LLM decider may do with `G_t`).
struct NarrowDecider {
    decoys: Vec<String>,
    answer: String,
    turn: std::sync::Mutex<usize>,
}

impl NarrowDecider {
    fn new(decoys: Vec<String>, answer: String) -> Self {
        Self {
            decoys,
            answer,
            turn: std::sync::Mutex::new(0),
        }
    }
}

impl RouteDecider for NarrowDecider {
    fn decide(
        &self,
        need: &mm_navigation_frame::InformationNeed,
        _graph: &NeedGraph,
        candidates: &[mm_navigation_frame::Candidate],
    ) -> RouteChoice {
        let wanted = if need.narrowed {
            self.answer.clone()
        } else {
            let mut turn = self.turn.lock().expect("lock");
            let wanted = self.decoys[*turn % self.decoys.len()].clone();
            *turn += 1;
            wanted
        };
        if candidates
            .iter()
            .any(|candidate| candidate.territory == wanted)
        {
            RouteChoice {
                chosen: Some(wanted),
                reason: if need.narrowed {
                    "narrowed need".into()
                } else {
                    "vague need".into()
                },
            }
        } else {
            RouteChoice {
                chosen: None,
                reason: "wanted territory not in candidates".into(),
            }
        }
    }
}

fn reframe_space() -> mm_navigation_frame::Space {
    mm_navigation_frame::Space::new(
        "reframe",
        "v1",
        vec![
            common::item(
                "decoy",
                "decoy/notes.md#body",
                "Notes",
                mm_navigation_frame::ItemKind::Section,
                "Notes are internal.",
            ),
            common::item(
                "decoy-policy",
                "notes/policy.md#body",
                "Policy Notes",
                mm_navigation_frame::ItemKind::Section,
                "Policy notes are internal.",
            ),
            common::item(
                "answer",
                "legal/hold.md#body",
                "Legal Hold",
                mm_navigation_frame::ItemKind::Section,
                "Legal hold blocks deletion.",
            ),
        ],
    )
    .expect("space")
}

async fn run_reframe(config: NavConfig) -> mm_navigation_frame::RunReport {
    let space = reframe_space();
    let map = partition(
        &space,
        config.max_territory_size,
        config.max_territory_depth,
    );
    let workers = WorkerSet::from_space(&map, &space);
    let decoys = map
        .territories
        .iter()
        .filter(|territory| !territory.id.contains("legal"))
        .map(|territory| territory.id.clone())
        .collect();
    let answer = map
        .territories
        .iter()
        .find(|territory| territory.id.contains("legal"))
        .expect("answer")
        .id
        .clone();
    let decider = NarrowDecider::new(decoys, answer);
    let judge = LexicalResolutionJudge::new(config.resolve_threshold);
    let coordinator = NeedDrivenSearchCoordinator::new(config, &judge, &decider, &workers);
    coordinator
        .search(
            SearchRequest::new("task-rec-5", "What does legal policy block?")
                .with_needs(vec![InitialNeed::new("What does legal policy block")]),
        )
        .await
        .expect("search")
}

#[tokio::test]
async fn reframing_recovers_a_stalled_need() {
    let config = NavConfig {
        stall_attempts: 1,
        fallback_enabled: false,
        ..NavConfig::default()
    };
    let report = run_reframe(config).await;
    assert_eq!(report.graph.needs[0].resolution, Resolution::Resolved);
    assert_eq!(report.demand.routings, 2, "decoy, then narrowed route");
    assert_eq!(report.telemetry.recoveries("reframe"), 1);
    assert_eq!(
        report.graph.needs[0].attempts[0].recovery,
        Some(RecoveryAction::Reframe)
    );
    assert!(report.graph.needs[0].narrowed);
    assert!(report.synthesis.answer.is_some());
}

#[tokio::test]
async fn without_recovery_the_same_fixture_stays_open() {
    let config = NavConfig {
        stall_attempts: 10,
        fallback_enabled: false,
        ..NavConfig::default()
    };
    let report = run_reframe(config).await;
    assert_ne!(
        report.graph.needs[0].resolution,
        Resolution::Resolved,
        "without recovery the need cannot resolve"
    );
    assert!(report.synthesis.answer.is_none());
    assert!(!report.synthesis.complete);
    assert_eq!(
        report.graph.needs[0].routings(),
        3,
        "rho attempts, no resolution"
    );
    assert_eq!(report.telemetry.recoveries("reframe"), 0);
}

#[tokio::test]
async fn fallback_recovers_a_paywalled_answer_with_explicit_provenance() {
    let space = common::fallback_space();
    let map = partition(&space, 12_000, 4);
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
    let fallback = LocalFallback::new(&space);
    let judge = LexicalResolutionJudge::new(0.6);
    let decider = HeuristicDecider::default();
    let config = NavConfig {
        stall_attempts: 1,
        ..NavConfig::default()
    };
    let rho = config.rho;
    let coordinator = NeedDrivenSearchCoordinator::new(config, &judge, &decider, &workers)
        .with_fallback(&fallback);
    let report = coordinator
        .search(
            SearchRequest::new("task-rec-6", "What is vault retention")
                .with_needs(vec![InitialNeed::new("What is vault retention")]),
        )
        .await
        .expect("search");

    assert_eq!(report.graph.needs[0].resolution, Resolution::Resolved);
    assert_eq!(report.telemetry.recoveries("fallback"), 1);
    assert!(report.evidence.iter().any(|unit| unit.provenance
        == mm_navigation_frame::Provenance::Fallback
        && unit.text.contains("365 days")));
    assert!(report
        .synthesis
        .answer
        .as_deref()
        .unwrap_or_default()
        .contains("365 days"));
    assert!(report.demand.inequality_holds(rho));
}
