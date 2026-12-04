//! CLI: `verify run` executes through the collector and exits 5 on
//! failure; `verify explain` renders the stored report.

use std::sync::Arc;

use mm_primitive_verify::{cli::run_cli, EvidenceStore};

#[tokio::test]
async fn run_passes_and_explains() {
    let store = Arc::new(EvidenceStore::new());
    let out = run_cli(
        Arc::clone(&store),
        &["run", "--profile", "software", "--", "sh", "-c", "exit 0"],
    )
    .await;
    // `software` requires build/tests/lint/repro/diff_scope evidence; one
    // bare command cannot satisfy them → Inconclusive ⇒ exit 5, never 0.
    assert_eq!(
        out.exit_code, 5,
        "partial evidence cannot pass: {}",
        out.text
    );
    assert!(out.payload.get("report_id").is_some());
    let id = out.payload["report_id"]
        .as_str()
        .expect("report id")
        .to_string();
    let explained = run_cli(store, &["explain", &id]).await;
    assert_eq!(explained.exit_code, 0);
    assert!(explained.text.contains("verdict:"));
}

#[tokio::test]
async fn run_failing_command_verdict_fail() {
    let store = Arc::new(EvidenceStore::new());
    let out = run_cli(
        Arc::clone(&store),
        &[
            "run",
            "--profile",
            "software",
            "--subject",
            "build",
            "--",
            "sh",
            "-c",
            "exit 1",
        ],
    )
    .await;
    assert_eq!(out.exit_code, 5);
    assert!(out.text.contains("fail"));
}

#[tokio::test]
async fn usage_errors_exit_2() {
    let store = Arc::new(EvidenceStore::new());
    assert_eq!(run_cli(Arc::clone(&store), &["run"]).await.exit_code, 2);
    assert_eq!(
        run_cli(
            Arc::clone(&store),
            &["run", "--profile", "nope", "--", "true"]
        )
        .await
        .exit_code,
        2
    );
    assert_eq!(run_cli(store, &["explain", "missing"]).await.exit_code, 2);
}
