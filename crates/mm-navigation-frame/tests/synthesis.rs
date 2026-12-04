//! P9 9.8: the support matrix (claim → evidence → need), the refusal path,
//! conflict retention, and unsatisfied dependencies.

use mm_navigation_frame::{evidence, InitialNeed, NeedGraph, NeedUpdate, Resolution, Synthesizer};

fn unit(territory: &str, text: &str) -> mm_navigation_frame::EvidenceUnit {
    evidence(territory, format!("item-{}", text.len()), text)
}

#[test]
fn every_claim_cites_evidence_and_its_need() {
    let mut graph = NeedGraph::seed(
        "task-s1",
        &[
            InitialNeed::new("How long is ledger retention"),
            InitialNeed::new("What does legal hold block"),
        ],
    );
    let retention = unit("billing", "Ledger retention is 90 days by default.");
    let hold = unit(
        "legal",
        "Legal hold blocks deletion until counsel clears it.",
    );
    graph
        .apply(
            NeedUpdate::Resolve {
                id: "need:1".into(),
                evidence: vec![retention.id.clone()],
            },
            3,
        )
        .expect("resolve");
    graph
        .apply(
            NeedUpdate::Resolve {
                id: "need:2".into(),
                evidence: vec![hold.id.clone()],
            },
            3,
        )
        .expect("resolve");

    let report = Synthesizer::default().synthesize(&graph, &[retention, hold]);
    assert!(report.complete);
    assert_eq!(report.rows.len(), 2);
    assert_eq!(report.rows[0].need, "need:1");
    assert_eq!(report.rows[1].need, "need:2");
    assert_eq!(report.rows[0].evidence.len(), 1);
    assert!(report.rows[0].claim.contains("90 days"));
    assert!(report.rows[1].claim.contains("blocks deletion"));
    assert!(report.answer.is_some());
    assert!(report.open_needs.is_empty());
    assert!(report.refused.is_empty());
    assert!((report.confidence - 1.0).abs() < 1e-9);
    assert!(report.conflicts.is_empty());
}

#[test]
fn a_required_need_without_evidence_is_refused_not_answered() {
    let graph = NeedGraph::seed(
        "task-s2",
        &[InitialNeed::new("How long is ledger retention")],
    );
    let report = Synthesizer::default().synthesize(&graph, &[]);
    assert!(report.answer.is_none());
    assert_eq!(report.rows.len(), 0);
    assert_eq!(report.refused.len(), 1);
    assert!(report.refused[0].reason.contains("no supporting evidence"));
    assert!(!report.complete);
    assert_eq!(report.confidence, 0.0);
    assert!(report.note.contains("unable to answer"));
    assert_eq!(report.open_needs.len(), 1);
    assert_eq!(report.open_needs[0].resolution, Resolution::Unresolved);
}

#[test]
fn conflicting_evidence_keeps_both_sides_and_blocks_completion() {
    let mut graph = NeedGraph::seed(
        "task-s3",
        &[InitialNeed::new("How long is ledger retention")],
    );
    let positive = unit("billing", "Ledger retention is 90 days by default.");
    let negative = unit("policy", "Ledger retention is not 90 days by default.");
    graph
        .apply(
            NeedUpdate::Resolve {
                id: "need:1".into(),
                evidence: vec![positive.id.clone(), negative.id.clone()],
            },
            3,
        )
        .expect("resolve with conflict");

    let report = Synthesizer::default().synthesize(&graph, &[positive, negative]);
    assert_eq!(report.conflicts.len(), 1);
    assert_eq!(report.rows.len(), 2, "both sides are kept");
    assert!(report.rows.iter().all(|row| row.conflict));
    assert!(!report.complete);
    assert!(report.answer.is_some());
    assert!(report.note.contains("conflict"));
}

#[test]
fn an_unsatisfied_dependency_is_reported() {
    let mut graph = NeedGraph::seed(
        "task-s4",
        &[
            InitialNeed::new("How long is ledger retention"),
            InitialNeed::new("What does legal hold block").depends_on(&[0]),
        ],
    );
    let hold = unit(
        "legal",
        "Legal hold blocks deletion until counsel clears it.",
    );
    graph
        .apply(
            NeedUpdate::Partial {
                id: "need:2".into(),
                evidence: vec![hold.id.clone()],
                progress: 0.5,
                narrowed: None,
            },
            3,
        )
        .expect("partial");
    let report = Synthesizer::default().synthesize(&graph, &[hold]);
    assert_eq!(
        report.unsatisfied_dependencies,
        vec![("need:2".to_string(), "need:1".to_string())]
    );
    assert!(!report.complete);
    assert_eq!(report.open_needs.len(), 2);
}

#[test]
fn without_require_support_a_partial_row_still_answers_but_reports_open_needs() {
    let mut graph = NeedGraph::seed(
        "task-s5",
        &[InitialNeed::new("How long is ledger retention")],
    );
    let retention = unit("billing", "Ledger retention is 90 days by default.");
    graph
        .apply(
            NeedUpdate::Partial {
                id: "need:1".into(),
                evidence: vec![retention.id.clone()],
                progress: 0.5,
                narrowed: None,
            },
            3,
        )
        .expect("partial");
    let tolerant = Synthesizer {
        require_support: false,
        ..Synthesizer::default()
    };
    let report = tolerant.synthesize(&graph, &[retention]);
    assert!(report.answer.is_some());
    assert!(!report.complete);
    assert_eq!(report.open_needs.len(), 1);
}

#[test]
fn duplicate_passages_are_claimed_once() {
    let mut graph = NeedGraph::seed(
        "task-s6",
        &[
            InitialNeed::new("How long is ledger retention"),
            InitialNeed::new("Who approves retention exceptions"),
        ],
    );
    let shared = unit("billing", "Ledger retention is 90 days by default.");
    for need in ["need:1", "need:2"] {
        graph
            .apply(
                NeedUpdate::Resolve {
                    id: need.into(),
                    evidence: vec![shared.id.clone()],
                },
                3,
            )
            .expect("resolve");
    }
    let report = Synthesizer::default().synthesize(&graph, &[shared]);
    assert_eq!(report.rows.len(), 1);
    assert_eq!(report.rows[0].need, "need:1");
}
