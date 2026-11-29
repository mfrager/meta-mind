//! The environment contract suite: every backend must pass these shapes.
//!
//! Today the suite runs against [`MockEnvironment`]. Phase 3 plugs the
//! Bashkit backend into the same suite.

use mm_runtime_environment::{
    validate_handle, EnvironmentConfig, EnvironmentError, EnvironmentManager, EnvironmentPath,
    ExecutionRequest, FileContent, LifecycleState, MockEnvironment, MockManager, ResourceLimits,
    RuntimeEnvironment,
};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

fn config(tenant: &str, project: &str) -> EnvironmentConfig {
    EnvironmentConfig::hardened("mock", tenant, project)
}

fn request(command: &str, key: &str) -> ExecutionRequest {
    ExecutionRequest::new(command, key)
}

#[tokio::test]
async fn state_persists_across_calls_in_one_environment() {
    let env = MockEnvironment::new();
    let handle = env.start(config("t", "p")).await.unwrap();
    env.execute(
        &handle,
        request("export FOO=bar", "r:c1"),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    let second = env
        .execute(
            &handle,
            request("echo hello", "r:c2"),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    // Same interpreter: the session counter accumulates across calls.
    assert_eq!(second.resource_usage.commands_used, 2);
    assert!(second.stdout.contains("mock-exec(2)"));
}

#[tokio::test]
async fn two_environments_are_isolated() {
    let env = MockEnvironment::new();
    let a = env.start(config("t", "p")).await.unwrap();
    let b = env.start(config("t", "p")).await.unwrap();
    env.write_file(
        &a,
        &EnvironmentPath::new("notes.txt").unwrap(),
        FileContent::from_text("A"),
    )
    .await
    .unwrap();
    let error = env
        .read_file(&b, &EnvironmentPath::new("notes.txt").unwrap())
        .await
        .unwrap_err();
    assert!(matches!(error, EnvironmentError::NotFound(_)));
    assert_eq!(
        env.read_file(&a, &EnvironmentPath::new("notes.txt").unwrap())
            .await
            .unwrap()
            .text_lossy(),
        "A"
    );
}

#[tokio::test]
async fn session_budget_survives_fan_out_into_small_calls() {
    let env = MockEnvironment::new();
    let mut limited = config("t", "p");
    limited.limits = ResourceLimits {
        max_session_commands: 3,
        ..ResourceLimits::default()
    };
    let handle = env.start(limited).await.unwrap();
    for index in 0..3 {
        env.execute(
            &handle,
            request("echo small", &format!("r:c{index}")),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    }
    // Many small calls still exhaust the session budget.
    let error = env
        .execute(
            &handle,
            request("echo one-more", "r:c3"),
            CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(matches!(error, EnvironmentError::LimitExceeded(_)));
}

#[tokio::test]
async fn output_is_truncated_with_metadata() {
    let env = MockEnvironment::new();
    env.script_output("big", "x".repeat(4096));
    let handle = env.start(config("t", "p")).await.unwrap();
    let mut req = request("big", "r:c1");
    req.output_limit_bytes = Some(16);
    let result = env
        .execute(&handle, req, CancellationToken::new())
        .await
        .unwrap();
    assert!(result.truncated.truncated);
    assert_eq!(result.stdout.len(), 16);
    assert_eq!(result.truncated.bytes_total, 4096);
}

#[tokio::test]
async fn network_egress_is_denied_by_default() {
    let env = MockEnvironment::new();
    let handle = env.start(config("t", "p")).await.unwrap();
    let error = env
        .execute(
            &handle,
            request("curl https://example.com", "r:c1"),
            CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(matches!(error, EnvironmentError::Denied(_)));
}

#[tokio::test]
async fn cancellation_reports_honestly() {
    let env = MockEnvironment::new();
    let handle = env.start(config("t", "p")).await.unwrap();
    // Pre-cancelled: fail closed before touching the backend.
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    let error = env
        .execute(&handle, request("echo hi", "r:c1"), cancelled)
        .await
        .unwrap_err();
    assert!(matches!(error, EnvironmentError::Cancelled));

    // Mid-execution cancel: the result must say it stopped.
    let mid = CancellationToken::new();
    let mid_clone = mid.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        mid_clone.cancel();
    });
    let result = env
        .execute(&handle, request("sleep 5", "r:c2"), mid)
        .await
        .unwrap();
    assert!(result.cancelled);
    assert!(result.stopped);
}

#[tokio::test]
async fn stopped_handles_cannot_be_reused() {
    let env = MockEnvironment::new();
    let handle = env.start(config("t", "p")).await.unwrap();
    env.stop(handle.clone()).await.unwrap();
    let error = env
        .execute(
            &handle,
            request("echo hi", "r:c1"),
            CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(matches!(
        error,
        EnvironmentError::NotFound(_) | EnvironmentError::Conflict(_)
    ));
}

#[tokio::test]
async fn snapshots_capture_and_restore_backend_state() {
    let env = MockEnvironment::new();
    let handle = env.start(config("t", "p")).await.unwrap();
    env.write_file(
        &handle,
        &EnvironmentPath::new("w.txt").unwrap(),
        FileContent::from_text("v1"),
    )
    .await
    .unwrap();
    let snapshot = env
        .snapshot(&handle)
        .await
        .unwrap()
        .expect("snapshots supported");
    assert_eq!(snapshot.meta.backend, "mock");
    assert_eq!(snapshot.meta.env_id, handle.instance);
    env.write_file(
        &handle,
        &EnvironmentPath::new("w.txt").unwrap(),
        FileContent::from_text("v2"),
    )
    .await
    .unwrap();
    env.restore(&handle, &snapshot.id).unwrap();
    assert_eq!(
        env.read_file(&handle, &EnvironmentPath::new("w.txt").unwrap())
            .await
            .unwrap()
            .text_lossy(),
        "v1"
    );
    // A snapshot from another scope must not restore here.
    let other = env.start(config("t", "p")).await.unwrap();
    let error = env.restore(&other, &snapshot.id).unwrap_err();
    assert!(matches!(error, EnvironmentError::SnapshotIncompatible(_)));
}

#[tokio::test]
async fn backends_without_snapshots_return_none() {
    let env = MockEnvironment::without_snapshots();
    let handle = env.start(config("t", "p")).await.unwrap();
    assert!(env.snapshot(&handle).await.unwrap().is_none());
}

#[tokio::test]
async fn manager_denies_cross_project_handles() {
    let env = Arc::new(MockEnvironment::new());
    let blue = MockManager::scoped(Arc::clone(&env), "tenant", "blue");
    let red = MockManager::scoped(Arc::clone(&env), "tenant", "red");
    let handle = blue.start(config("tenant", "blue")).await.unwrap();
    assert!(validate_handle(&handle, "tenant", "blue").is_ok());
    let error = red
        .execute(
            &handle,
            request("echo hi", "r:c1"),
            CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(matches!(error, EnvironmentError::Denied(_)));
    // Stopped handles conflict instead of executing.
    let mut stopped = handle.clone();
    stopped.state = LifecycleState::Stopped;
    assert!(validate_handle(&stopped, "tenant", "blue").is_err());
}
