//! P8 runtime increment: extraction runs as a Python script through the
//! runtime plane, and the result is referenced as an artifact (path + hash),
//! never inlined into a command result.

mod common;

use std::path::Path;

use mm_knowledge_frame::ingest::{
    load_dump, run_extraction, stage_corpus, write_script, IngestError, WorkspaceFs, ARTIFACT_PATH,
    SCRIPT_PATH, SOURCE_DIR,
};
use mm_runtime_manager::mock::MockRuntime;
use mm_runtime_manager::RuntimeFilesystem;
use mm_runtime_python::{environment::PythonExecutionMode, PyO3Backend, PythonExecutionConfig};

fn python3_available() -> bool {
    std::process::Command::new("python3")
        .arg("--version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

fn worker_backend(root: &Path) -> PyO3Backend {
    PyO3Backend::new(PythonExecutionConfig {
        mode: PythonExecutionMode::Worker,
        workspace_root: root.to_path_buf(),
        python_bin: "python3".into(),
        runtime_version: "3.x".into(),
    })
}

#[tokio::test]
async fn python_extraction_matches_the_rust_partition() {
    if !python3_available() {
        eprintln!("skipped: python3 is not available on this host (typed skip, not a pass)");
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let workspace = dir.path();
    let corpus = common::spec_corpus();
    let index = mm_knowledge_frame::SourceIndex::build(&corpus).expect("index");
    let backend = worker_backend(workspace);
    let run = run_extraction(
        &backend,
        workspace,
        &corpus,
        &mm_knowledge_frame::KnowledgeConfig::default(),
    )
    .await
    .expect("extraction runs");

    assert!(run.runtime.starts_with("cpython"));
    assert!(run.stdout_preview.contains("regions="));
    assert!(
        !run.stdout_preview.contains("Ledger retention is 90 days"),
        "stdout carries counts, not model material"
    );
    assert_eq!(run.artifact.path, ARTIFACT_PATH);
    assert!(run.artifact.sha256.starts_with("sha256:"));
    assert!(workspace.join(ARTIFACT_PATH).is_file());
    assert_eq!(run.artifact.regions, index.regions.len());
    assert_eq!(run.artifact.spans, index.spans.len());

    // The artifact on disk is the only payload; the command result is a
    // reference to it.
    let dump = load_dump(workspace).expect("artifact parses");
    assert_eq!(dump.doc_count, corpus.docs.len());
    assert_eq!(dump.regions.len(), index.regions.len());
    for (extracted, rust) in dump.regions.iter().zip(index.regions.iter()) {
        assert_eq!(extracted.id, rust.id);
        assert_eq!(extracted.title, rust.title);
        assert_eq!(extracted.ordinal, rust.ordinal);
        assert_eq!(extracted.span_ids, rust.span_ids);
    }
    assert_eq!(dump.spans.len(), index.spans.len());
    for extracted in &dump.spans {
        let rust = index.span(&extracted.id).expect("same span id");
        assert_eq!(extracted.text, rust.text);
        assert_eq!(extracted.region_id, rust.region_id);
        assert_eq!(extracted.ordinal, rust.ordinal);
    }
}

#[tokio::test]
async fn a_run_without_an_artifact_is_an_error_not_a_silent_empty_corpus() {
    let dir = tempfile::tempdir().expect("tempdir");
    let workspace = dir.path();
    let backend = MockRuntime::echo();
    let error = run_extraction(
        &backend,
        workspace,
        &common::spec_corpus(),
        &mm_knowledge_frame::KnowledgeConfig::default(),
    )
    .await
    .expect_err("echo backend writes no artifact");
    assert!(matches!(error, IngestError::MissingArtifact(_)));
    assert!(workspace.join(SOURCE_DIR).is_dir());
    assert!(workspace.join(SCRIPT_PATH).is_file());
    assert_eq!(backend.recorded().len(), 1);
    assert_eq!(
        backend.recorded()[0].args,
        vec![SOURCE_DIR.to_string(), ARTIFACT_PATH.to_string()]
    );
}

#[test]
fn staging_preserves_order_and_the_script_is_written() {
    let dir = tempfile::tempdir().expect("tempdir");
    let workspace = dir.path();
    stage_corpus(workspace, &common::spec_corpus()).expect("stage");
    let manifest = std::fs::read_to_string(workspace.join(SOURCE_DIR).join("manifest.json"))
        .expect("manifest");
    let value: serde_json::Value = serde_json::from_str(&manifest).expect("json");
    let docs: Vec<&str> = value["docs"]
        .as_array()
        .expect("array")
        .iter()
        .map(|entry| entry.as_str().expect("string"))
        .collect();
    assert_eq!(
        docs,
        vec![
            "spec.md",
            "appendix.md",
            "ops.md",
            "policy.md",
            "distractors.md"
        ]
    );
    assert_eq!(write_script(workspace).expect("script"), SCRIPT_PATH);
    assert!(workspace.join(SCRIPT_PATH).is_file());
}

#[tokio::test]
async fn workspace_filesystem_rejects_escapes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let fs = WorkspaceFs::new(dir.path());
    assert!(fs.read("../outside.txt").await.is_err());
    assert!(fs.write("artifacts/ok.json", b"{}").await.is_ok());
    assert_eq!(fs.read("artifacts/ok.json").await.expect("read"), b"{}");
    assert_eq!(fs.list("artifacts").await.expect("list").len(), 1);
    assert!(fs.metadata("artifacts/ok.json").await.expect("stat").size > 0);
}
