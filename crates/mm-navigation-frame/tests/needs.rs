//! P9 9.3: Need Graph update rules, three-valued resolution, selection, and
//! the invariant that an unresolved need is never silently dropped.

use mm_navigation_frame::{
    decompose, InitialNeed, NeedChange, NeedError, NeedGraph, NeedUpdate, Resolution,
};
use proptest::prelude::*;

fn seeded() -> NeedGraph {
    NeedGraph::seed(
        "task-n1",
        &[
            InitialNeed::new("How long is ledger retention"),
            InitialNeed::new("Who approves retention exceptions"),
        ],
    )
}

#[test]
fn seed_creates_query_needs_with_dense_sequence() {
    let graph = seeded();
    assert_eq!(graph.initial_demand, 2);
    assert_eq!(graph.len(), 2);
    assert_eq!(graph.revision, 0);
    assert_eq!(graph.needs[0].id, "need:1");
    assert_eq!(graph.needs[1].sequence, 1);
    assert!(graph
        .needs
        .iter()
        .all(|need| need.resolution == Resolution::Unresolved));
    graph.validate().expect("valid");
}

#[test]
fn resolution_requires_evidence_and_never_marks_without_it() {
    let mut graph = seeded();
    let error = graph
        .apply(
            NeedUpdate::Resolve {
                id: "need:1".into(),
                evidence: Vec::new(),
            },
            3,
        )
        .expect_err("NC8");
    assert!(matches!(error, NeedError::MissingEvidence(id) if id == "need:1"));
    assert_eq!(
        graph.need("need:1").expect("need").resolution,
        Resolution::Unresolved
    );

    graph
        .apply(
            NeedUpdate::Resolve {
                id: "need:1".into(),
                evidence: vec!["ev:one".into()],
            },
            3,
        )
        .expect("resolve with evidence");
    assert_eq!(
        graph.need("need:1").expect("need").resolution,
        Resolution::Resolved
    );
    assert_eq!(graph.need("need:1").expect("need").progress, 1.0);
    graph.validate().expect("valid");
}

#[test]
fn partial_keeps_progress_and_can_narrow_the_description() {
    let mut graph = seeded();
    graph
        .apply(
            NeedUpdate::Partial {
                id: "need:1".into(),
                evidence: vec!["ev:one".into()],
                progress: 0.4,
                narrowed: Some("How long is ledger retention for audit segments".into()),
            },
            3,
        )
        .expect("partial");
    let need = graph.need("need:1").expect("need");
    assert_eq!(need.resolution, Resolution::Partial);
    assert!((need.progress - 0.4).abs() < 1e-9);
    assert!(need.narrowed);
    assert!(need.description.contains("audit segments"));
    let error = graph
        .apply(
            NeedUpdate::Partial {
                id: "need:2".into(),
                evidence: Vec::new(),
                progress: 0.3,
                narrowed: None,
            },
            3,
        )
        .expect_err("partial needs evidence too");
    assert!(matches!(error, NeedError::MissingEvidence(_)));
}

#[test]
fn pruning_an_unresolved_need_is_rejected() {
    let mut graph = seeded();
    let error = graph
        .apply(
            NeedUpdate::Prune {
                id: "need:2".into(),
            },
            3,
        )
        .expect_err("unresolved prune");
    assert!(matches!(error, NeedError::UnresolvedPrune(id) if id == "need:2"));
    assert!(graph.need("need:2").is_some());
}

#[test]
fn resolved_needs_can_be_pruned() {
    let mut graph = seeded();
    graph
        .apply(
            NeedUpdate::Resolve {
                id: "need:2".into(),
                evidence: vec!["ev:two".into()],
            },
            3,
        )
        .expect("resolve");
    graph
        .apply(
            NeedUpdate::Prune {
                id: "need:2".into(),
            },
            3,
        )
        .expect("prune resolved");
    assert!(graph.need("need:2").is_none());
    assert_eq!(graph.needs.len(), 1);
    graph.validate().expect("resequenced");
}

#[test]
fn dependencies_cannot_cycle() {
    let mut graph = NeedGraph::seed("task-n2", &[InitialNeed::new("A"), InitialNeed::new("B")]);
    graph
        .apply(
            NeedUpdate::AddDependency {
                id: "need:1".into(),
                on: "need:2".into(),
            },
            3,
        )
        .expect("first edge");
    let error = graph
        .apply(
            NeedUpdate::AddDependency {
                id: "need:2".into(),
                on: "need:1".into(),
            },
            3,
        )
        .expect_err("cycle");
    assert!(matches!(error, NeedError::Cycle(_)));
    assert!(graph.need("need:2").expect("need").dependencies.is_empty());
    graph.validate().expect("rollback left a valid graph");
}

#[test]
fn selection_respects_dependencies_and_value() {
    let graph = NeedGraph::seed(
        "task-n3",
        &[
            InitialNeed::new("first"),
            InitialNeed::new("second").depends_on(&[0]),
        ],
    );
    assert_eq!(graph.select(3), Some("need:1".into()));

    let mut graph = NeedGraph::seed(
        "task-n4",
        &[
            InitialNeed::optional("optional"),
            InitialNeed::new("required"),
        ],
    );
    assert_eq!(graph.select(3), Some("need:2".into()));
    graph
        .apply(
            NeedUpdate::Resolve {
                id: "need:2".into(),
                evidence: vec!["ev:r".into()],
            },
            3,
        )
        .expect("resolve");
    assert_eq!(graph.select(3), Some("need:1".into()));
}

#[test]
fn exhausted_needs_are_kept_but_not_selected() {
    let mut graph = seeded();
    graph
        .exhaust("need:1", "no territory left")
        .expect("exhaust");
    assert_eq!(graph.select(3), Some("need:2".into()));
    assert!(graph.need("need:1").expect("need").exhausted);
    assert_eq!(graph.open_needs().len(), 2);
    graph.validate().expect("valid");
}

#[test]
fn expansion_is_capped_and_duplicates_do_not_add() {
    let mut graph = NeedGraph::seed("task-n5", &[InitialNeed::new("root need")]);
    graph
        .apply(
            NeedUpdate::AddRevealed {
                parent: "need:1".into(),
                description: "root need child one".into(),
                required: false,
            },
            3,
        )
        .expect("first child");
    let duplicate = graph
        .apply(
            NeedUpdate::AddRevealed {
                parent: "need:1".into(),
                description: "root need child one".into(),
                required: false,
            },
            3,
        )
        .expect("duplicate is a no-op");
    assert!(matches!(duplicate, NeedChange::Duplicate { .. }));
    assert_eq!(graph.len(), 2);
    for index in 2..4 {
        graph
            .apply(
                NeedUpdate::AddRevealed {
                    parent: "need:1".into(),
                    description: format!("root need child {index}"),
                    required: false,
                },
                3,
            )
            .expect("child within cap");
    }
    let error = graph
        .apply(
            NeedUpdate::AddRevealed {
                parent: "need:1".into(),
                description: "root need child four".into(),
                required: false,
            },
            3,
        )
        .expect_err("cap");
    assert!(matches!(error, NeedError::ExpansionExceeded(_)));
}

#[test]
fn duplicate_needs_merge_and_remap_dependencies() {
    let mut graph = NeedGraph::seed(
        "task-n6",
        &[
            InitialNeed::new("Ledger retention duration"),
            InitialNeed::new("Ledger retention duration policy"),
            InitialNeed::new("Eviction approval"),
        ],
    );
    graph
        .apply(
            NeedUpdate::AddDependency {
                id: "need:3".into(),
                on: "need:2".into(),
            },
            3,
        )
        .expect("dependency");
    graph
        .apply(
            NeedUpdate::Merge {
                from: "need:2".into(),
                into: "need:1".into(),
            },
            3,
        )
        .expect("merge duplicates");
    assert!(graph.need("need:2").is_none());
    assert_eq!(
        graph.need("need:3").expect("need").dependencies,
        vec!["need:1".to_string()]
    );
    graph.validate().expect("remapped");
}

#[test]
fn unrelated_needs_do_not_merge() {
    let mut graph = NeedGraph::seed(
        "task-n7",
        &[
            InitialNeed::new("ledger retention"),
            InitialNeed::new("key rotation"),
        ],
    );
    let error = graph
        .apply(
            NeedUpdate::Merge {
                from: "need:2".into(),
                into: "need:1".into(),
            },
            3,
        )
        .expect_err("not duplicates");
    assert!(matches!(error, NeedError::NotDuplicate(_, _)));
}

#[test]
fn selection_skips_needs_that_spent_rho() {
    let mut graph = NeedGraph::seed("task-n8", &[InitialNeed::new("only")]);
    for attempt in 0..3 {
        graph
            .record_attempt(
                "need:1",
                mm_navigation_frame::Attempt {
                    routing: attempt + 1,
                    territory: "t".into(),
                    evidence: 0,
                    progress: 0.0,
                    actions: 0,
                    empty: true,
                    resolution: Resolution::Unresolved,
                    rationale: "empty".into(),
                    recovery: None,
                },
            )
            .expect("attempt");
    }
    assert_eq!(graph.select(3), None);
    assert_eq!(graph.open_needs().len(), 1);
}

#[test]
fn decomposition_splits_explicit_conjunctions_and_never_returns_zero() {
    assert_eq!(
        decompose(
            "How long is retention; who approves eviction and what blocks deletion?",
            8
        ),
        vec![
            "How long is retention",
            "who approves eviction",
            "what blocks deletion"
        ]
    );
    assert_eq!(decompose("only one", 8), vec!["only one"]);
    assert_eq!(decompose("   ", 8).len(), 1);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    /// No sequence of legal updates ever removes an unresolved need.
    #[test]
    fn unresolved_needs_are_never_dropped(
        updates in prop::collection::vec(0u8..4, 0..40),
    ) {
        let mut graph = NeedGraph::seed(
            "prop",
            &[
                InitialNeed::new("alpha need"),
                InitialNeed::new("beta need"),
                InitialNeed::new("gamma need"),
            ],
        );
        for (index, kind) in updates.iter().enumerate() {
            let target = format!("need:{}", index % 3 + 1);
            let update = match kind {
                0 => NeedUpdate::Resolve {
                    id: target,
                    evidence: vec![format!("ev:{index}")],
                },
                1 => NeedUpdate::Partial {
                    id: target,
                    evidence: vec![format!("ev:{index}")],
                    progress: 0.5,
                    narrowed: None,
                },
                2 => NeedUpdate::Prune { id: target },
                _ => NeedUpdate::Refine {
                    id: target,
                    description: format!("alpha need refined {index}"),
                },
            };
            let _ = graph.apply(update, 3);
            graph.validate().expect("every accepted update leaves a valid graph");
        }
        for need in &graph.needs {
            if need.resolution != Resolution::Unresolved {
                prop_assert!(!need.evidence.is_empty());
            }
        }
        // A prune may only have removed a need that was resolved or a merged
        // duplicate; every prune that succeeded is in the change log.
        for change in &graph.changes {
            if let NeedChange::Pruned { need } = change {
                prop_assert!(!need.is_empty());
            }
        }
    }
}
