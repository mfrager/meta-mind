//! P9 runtime increment: the index job runs as a Python script through the
//! runtime plane and produces an artifact reference (path + hash), never the
//! map bytes in a command result. The script must reproduce the Rust
//! partitioner and WorkerCard generator exactly.

mod common;

use std::path::Path;

use mm_navigation_frame::{
    load_dump, partition, run_index, stage_space, write_script, IndexError, NavConfig, WorkerCard,
    WorkspaceFs, ARTIFACT_PATH, SCRIPT_PATH, SPACE_DIR,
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
async fn python_index_matches_the_rust_partition() {
    if !python3_available() {
        eprintln!("skipped: python3 is not available on this host (typed skip, not a pass)");
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let workspace = dir.path();
    let space = common::spec_space();
    let config = NavConfig::default();
    let rust = partition(
        &space,
        config.max_territory_size,
        config.max_territory_depth,
    );
    let backend = worker_backend(workspace);
    let run = run_index(&backend, workspace, &space, &config)
        .await
        .expect("index runs");

    assert!(run.runtime.starts_with("cpython"));
    assert!(run.stdout_preview.contains("territories="));
    assert!(
        !run.stdout_preview.contains("Ledger retention is 90 days"),
        "stdout carries counts, not space content"
    );
    assert_eq!(run.artifact.path, ARTIFACT_PATH);
    assert!(run.artifact.sha256.starts_with("sha256:"));
    assert_eq!(run.artifact.territories, rust.territories.len());
    assert_eq!(run.artifact.cards, rust.territories.len());

    let dump = load_dump(workspace).expect("artifact parses");
    assert_eq!(dump.space_id, space.space_id);
    assert_eq!(dump.version, space.version);
    assert_eq!(dump.territories.len(), rust.territories.len());
    for (python, rust) in dump.territories.iter().zip(rust.territories.iter()) {
        assert_eq!(python, rust, "territory parity");
    }
    let cards = WorkerCard::cards(&rust);
    assert_eq!(dump.cards, cards, "card parity");
}

#[tokio::test]
async fn a_run_without_an_artifact_is_an_error_not_an_empty_map() {
    let dir = tempfile::tempdir().expect("tempdir");
    let workspace = dir.path();
    let backend = MockRuntime::echo();
    let error = run_index(
        &backend,
        workspace,
        &common::spec_space(),
        &NavConfig::default(),
    )
    .await
    .expect_err("echo backend writes no artifact");
    assert!(matches!(error, IndexError::MissingArtifact(_)));
    assert!(workspace.join(SPACE_DIR).join("manifest.json").is_file());
    assert!(workspace.join(SCRIPT_PATH).is_file());
    assert_eq!(backend.recorded().len(), 1);
    assert_eq!(
        backend.recorded()[0].args,
        vec![
            SPACE_DIR.to_string(),
            ARTIFACT_PATH.to_string(),
            NavConfig::default().max_territory_size.to_string(),
            NavConfig::default().max_territory_depth.to_string(),
        ]
    );
}

#[test]
fn staging_preserves_the_manifest_and_writes_the_script() {
    let dir = tempfile::tempdir().expect("tempdir");
    let workspace = dir.path();
    let space = common::spec_space();
    stage_space(workspace, &space).expect("stage");
    let manifest =
        std::fs::read_to_string(workspace.join(SPACE_DIR).join("manifest.json")).expect("manifest");
    let parsed: mm_navigation_frame::Space = serde_json::from_str(&manifest).expect("json");
    assert_eq!(parsed, space);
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
