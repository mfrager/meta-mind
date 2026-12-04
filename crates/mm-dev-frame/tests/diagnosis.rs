//! Diagnosis tests: golden φ, direct vs suspected, guidance mapping,
//! no-override of failing checks.

mod common;

use std::collections::HashMap;

use mm_primitive_core::PrimitiveId;

use common::{copy_tree, index_repo, write_fixture_repo, API_FIXED};

fn producers_for(index: &mm_dev_frame::RepositoryIndex) -> HashMap<String, PrimitiveId> {
    index
        .components
        .keys()
        .map(|path| (path.clone(), PrimitiveId::new()))
        .collect()
}

fn failing_build(output: &str) -> mm_dev_frame::CommandEvidence {
    mm_dev_frame::CommandEvidence {
        command: "cargo build --offline".into(),
        exit_code: Some(101),
        passed: false,
        stdout: String::new(),
        stderr: output.into(),
        infrastructure: false,
    }
}

#[test]
fn golden_direct_diagnosis() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = write_fixture_repo(dir.path());
    let index = index_repo(&root);
    let diagnoser = mm_dev_frame::Diagnoser::new(producers_for(&index));
    let diagnosis = diagnoser
        .diagnose(
            &index,
            &[failing_build(
                "error[E0308]: mismatched types\n --> src/auth.rs:6:11\n",
            )],
            "change UserId from i64 to u64",
        )
        .expect("diagnosis");
    assert_eq!(diagnosis.failures.len(), 1);
    // Producer ids are random: pin the deterministic shape.
    let mut value = serde_json::to_value(&diagnosis).expect("json");
    if let Some(target) = value
        .get_mut("failures")
        .and_then(|failures| failures.get_mut(0))
        .and_then(|failure| failure.get_mut("guidance_targets"))
        .and_then(|targets| targets.get_mut(0))
    {
        *target = serde_json::json!("GUIDANCE_TARGET");
    }
    insta::assert_json_snapshot!(value, @r###"
    {
      "cleared": [],
      "failures": [
        {
          "artifact": "src/auth.rs",
          "candidates": [],
          "certainty": "direct",
          "criterion": "build",
          "guidance_action": "Reactivate",
          "guidance_targets": [
            "GUIDANCE_TARGET"
          ],
          "rationale": "change UserId from i64 to u64: error names `src/auth.rs`, produced by exactly one primitive"
        }
      ]
    }
    "###);
}

#[test]
fn suspected_when_error_names_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = write_fixture_repo(dir.path());
    let index = index_repo(&root);
    let diagnoser = mm_dev_frame::Diagnoser::new(producers_for(&index));
    let diagnosis = diagnoser
        .diagnose(
            &index,
            &[failing_build("linker exploded mysteriously")],
            "change UserId",
        )
        .expect("diagnosis");
    assert_eq!(diagnosis.failures.len(), 1);
    assert_eq!(diagnosis.failures[0].certainty, "suspected");
}

#[test]
fn passing_evidence_clears_subject() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = write_fixture_repo(dir.path());
    let index = index_repo(&root);
    let diagnoser = mm_dev_frame::Diagnoser::new(producers_for(&index));
    let diagnosis = diagnoser
        .diagnose(
            &index,
            &[mm_dev_frame::CommandEvidence {
                command: "cargo build --offline".into(),
                exit_code: Some(0),
                passed: true,
                stdout: String::new(),
                stderr: String::new(),
                infrastructure: false,
            }],
            "change UserId",
        )
        .expect("diagnosis");
    assert!(diagnosis.failures.is_empty());
    assert_eq!(diagnosis.cleared, vec!["cargo".to_string()]);
}

#[test]
fn diagnosis_never_flips_a_failing_check() {
    // The diagnoser has no verdict field and no pass path: a failing
    // check stays failing; only attribution and guidance are produced.
    let dir = tempfile::tempdir().expect("tempdir");
    let root = write_fixture_repo(dir.path());
    let index = index_repo(&root);
    let diagnoser = mm_dev_frame::Diagnoser::new(producers_for(&index));
    let diagnosis = diagnoser
        .diagnose(
            &index,
            &[failing_build(
                "error: aborting due to previous error in src/api.rs",
            )],
            "change UserId",
        )
        .expect("diagnosis");
    assert_eq!(diagnosis.failures.len(), 1);
    assert_eq!(diagnosis.failures[0].criterion, "build");
    // No verdict, no pass: the shape forbids override by construction.
    let value = serde_json::to_value(&diagnosis).expect("json");
    assert!(value.get("verdict").is_none());
    assert!(value.get("passed").is_none());
}

#[test]
fn guidance_targets_resolve_to_producers() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = write_fixture_repo(dir.path());
    let work = dir.path().join("work");
    copy_tree(&root, &work);
    std::fs::write(work.join("src/api.rs"), API_FIXED).expect("api");
    let index = index_repo(&work);
    let producers = producers_for(&index);
    let diagnoser = mm_dev_frame::Diagnoser::new(producers.clone());
    let diagnosis = diagnoser
        .diagnose(
            &index,
            &[failing_build("error[E0308]\n --> src/auth.rs:6:11\n")],
            "change UserId",
        )
        .expect("diagnosis");
    let targets = &diagnosis.failures[0].guidance_targets;
    assert_eq!(targets.len(), 1);
    assert!(
        producers.values().any(|id| id.as_string() == targets[0]),
        "guidance target is a known producer: {targets:?}"
    );
}
