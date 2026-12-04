//! Adversarial: sibling write via script, stale dependency edge, heldout
//! leak, blames-everything cap, conflicting messages, huge generated file.

mod common;

use std::collections::HashMap;

use mm_primitive_core::PrimitiveId;

use common::{copy_tree, index_repo, write_fixture_repo, ScriptedModel};

#[tokio::test]
async fn script_writing_sibling_rejected() {
    // The classic escape: the model's script writes a sibling file. The
    // ownership guard rejects it even though the bytes are ready.
    let editor = mm_dev_frame::ComponentEditor::new();
    struct SiblingWriter;
    #[async_trait::async_trait]
    impl mm_dev_frame::DevModel for SiblingWriter {
        async fn propose_edit(
            &self,
            ctx: &mm_dev_frame::LocalContext,
        ) -> Result<mm_dev_frame::EditProposal, mm_dev_frame::EditorError> {
            assert_eq!(ctx.path, "src/api.rs");
            Ok(mm_dev_frame::EditProposal {
                path: "src/auth.rs".into(),
                content: Some("hacked".into()),
                messages: vec![],
                validation: "wrote sibling".into(),
            })
        }
    }
    let error = editor
        .edit(
            &SiblingWriter,
            mm_dev_frame::LocalContext {
                path: "src/api.rs".into(),
                content: "old".into(),
                objective: "fix".into(),
                messages: vec![],
                diagnostics: vec![],
                interface_delta: None,
            },
        )
        .await
        .expect_err("ownership");
    assert!(error.to_string().contains("src/auth.rs"));
}

#[test]
fn stale_dependency_edge_triggers_refresh() {
    // Index stale after a refactor: the planner's closure misses the new
    // edge until refresh, which the execution failure triggers.
    let dir = tempfile::tempdir().expect("tempdir");
    let root = write_fixture_repo(dir.path());
    let mut index = index_repo(&root);
    assert!(!index
        .impact_closure(&["src/model.rs".to_string()])
        .contains("src/auth.rs"));
    let auth = std::fs::read_to_string(root.join("src/auth.rs")).expect("read");
    std::fs::write(
        root.join("src/auth.rs"),
        auth.replace(
            "use crate::types::UserId;",
            "use crate::types::UserId;\nuse crate::model::User;",
        ),
    )
    .expect("write");
    // Stale index still misses it...
    assert!(!index
        .impact_closure(&["src/model.rs".to_string()])
        .contains("src/auth.rs"));
    // ...refresh (on build failure) restores the closure.
    index.refresh(&root).expect("refresh");
    assert!(index
        .impact_closure(&["src/model.rs".to_string()])
        .contains("src/auth.rs"));
}

#[test]
fn heldout_leak_denied() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = write_fixture_repo(dir.path());
    let harness = mm_dev_frame::ExecutionHarness::new(
        &root,
        mm_dev_frame::HoldoutSet::new(vec!["tests/heldout.rs".into()]),
    );
    let error = harness.read_file("tests/heldout.rs").expect_err("hidden");
    assert!(error.to_string().contains("held-out"));
    // Non-held-out files read fine.
    assert!(harness.read_file("src/api.rs").is_ok());
}

#[test]
fn diagnosis_failure_count_capped_by_commands() {
    // Diagnosis blames everything → one failure per failing command, never
    // more; guidance stays ranked (deterministic order).
    let dir = tempfile::tempdir().expect("tempdir");
    let root = write_fixture_repo(dir.path());
    let index = index_repo(&root);
    let producers: HashMap<String, PrimitiveId> = index
        .components
        .keys()
        .map(|path| (path.clone(), PrimitiveId::new()))
        .collect();
    let diagnoser = mm_dev_frame::Diagnoser::new(producers);
    let commands: Vec<mm_dev_frame::CommandEvidence> = (0..5)
        .map(|index| mm_dev_frame::CommandEvidence {
            command: format!("cargo test --offline case{index}"),
            exit_code: Some(101),
            passed: false,
            stdout: String::new(),
            stderr: "boom".into(),
            infrastructure: false,
        })
        .collect();
    let diagnosis = diagnoser
        .diagnose(&index, &commands, "issue")
        .expect("diagnosis");
    assert!(diagnosis.failures.len() <= commands.len());
    let criteria: Vec<_> = diagnosis
        .failures
        .iter()
        .map(|failure| failure.criterion.clone())
        .collect();
    let mut sorted = criteria.clone();
    sorted.sort();
    assert_eq!(criteria, sorted, "ranked deterministically");
}

#[test]
fn conflicting_snapshot_stage_rejected() {
    // Two components staging different content for the same path: the
    // second is a conflict and must re-plan, not overwrite.
    let dir = tempfile::tempdir().expect("tempdir");
    let mut snapshot = mm_dev_frame::Snapshot::new(dir.path()).expect("snapshot");
    snapshot
        .stage("src/api.rs", "version one".into())
        .expect("stage");
    let error = snapshot
        .stage("src/api.rs", "version two".into())
        .expect_err("conflict");
    assert!(error.to_string().contains("src/api.rs"));
    // Identical re-stage is idempotent.
    snapshot
        .stage("src/api.rs", "version one".into())
        .expect("idempotent");
}

#[test]
fn unresolvable_input_returns_clarification_shape() {
    // O3 analogue: the scripted model with no script confirms rather than
    // inventing values — no edit is staged for unknown work.
    let dir = tempfile::tempdir().expect("tempdir");
    let root = write_fixture_repo(dir.path());
    let work = dir.path().join("work");
    copy_tree(&root, &work);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("rt");
    rt.block_on(async {
        let model = ScriptedModel::new();
        let editor = mm_dev_frame::ComponentEditor::new();
        let proposal = editor
            .edit(
                &*model,
                mm_dev_frame::LocalContext {
                    path: "src/mystery.rs".into(),
                    content: String::new(),
                    objective: "do the unknowable".into(),
                    messages: vec![],
                    diagnostics: vec![],
                    interface_delta: None,
                },
            )
            .await
            .expect("proposal");
        assert_eq!(proposal.content, None, "no invented values");
    });
}
