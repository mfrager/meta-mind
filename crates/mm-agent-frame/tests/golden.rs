//! Contract: golden pattern transcripts, revision ledger, validation
//! report, evaluation report schema.

mod common;

use std::collections::BTreeMap;

use common::{draft, revise_append, three_candidates};
use mm_agent_frame::{run_review, run_voting, Acceptance, RevisionManager};

fn golden_path(name: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("goldens")
        .join(name)
}

fn check_golden(name: &str, value: &serde_json::Value) {
    let path = golden_path(name);
    if std::env::var("UPDATE_GOLDENS").is_ok() {
        std::fs::write(&path, serde_json::to_string_pretty(value).unwrap()).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path)
        .unwrap_or_else(|_| panic!("missing golden {name}; run UPDATE_GOLDENS=1"));
    let expected: serde_json::Value = serde_json::from_str(&expected).unwrap();
    assert_eq!(&expected, value, "golden {name} diverged");
}

#[test]
fn golden_review_transcript() {
    let mut calls = 0usize;
    let run = run_review(draft(), 3, revise_append, |candidate| {
        calls += 1;
        mm_agent_frame::Critique {
            candidate_id: candidate.id.clone(),
            quotes_candidate: "retries twice".into(),
            criteria_met: calls >= 2,
            required_changes: if calls >= 2 {
                vec![]
            } else {
                vec!["state the backoff interval".into()]
            },
        }
    });
    check_golden(
        "review_transcript.json",
        &serde_json::to_value(&run).unwrap(),
    );
}

#[test]
fn golden_voting_transcript() {
    let run = run_voting(three_candidates(), 3, common::evidence_selector);
    check_golden(
        "voting_transcript.json",
        &serde_json::to_value(&run).unwrap(),
    );
}

#[test]
fn golden_revision_ledger() {
    let mut artifacts = BTreeMap::new();
    artifacts.insert("solver".into(), "draft".into());
    artifacts.insert("tests".into(), "green".into());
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
                node: "solver".into(),
                artifact_hash: "h".into(),
            }],
            &["tests".into()],
            [("solver".into(), "revised draft".into())]
                .into_iter()
                .collect(),
            "phi-1",
            None,
        )
        .expect("round applies");
    check_golden(
        "revision_ledger.json",
        &serde_json::to_value(manager.ledger()).unwrap(),
    );
}

#[test]
fn golden_validation_report() {
    let candidate = common::valid_candidate("harness-guard", mm_agent_frame::Family::Harness);
    let mut registry = mm_agent_frame::Registry::new();
    let (report, published) = registry
        .publish(&candidate, true, false, "1.0.0")
        .expect("publishes");
    check_golden(
        "validation_report.json",
        &serde_json::json!({"report": report, "published": published}),
    );
}

#[test]
fn golden_eval_report_schema() {
    let metrics = mm_agent_frame::run_arm(&[0, 1, 2], mm_agent_frame::Arm::ModelGraph, None);
    check_golden(
        "eval_report_schema.json",
        &serde_json::json!({
            "experiment": "V12e",
            "metrics": metrics,
            "required_keys": ["acceptance", "cost_per_success", "activations", "false_pass"],
        }),
    );
}
