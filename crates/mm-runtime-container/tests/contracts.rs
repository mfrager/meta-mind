//! The environment contract suite against [`ContainerEnvironment`].
//!
//! Same shapes as the mock contract suite, plus the container rules: OS
//! isolation kind, mounted-workspace requirement, loud egress refusal, and
//! no snapshots. The fake runtime emulates the container lifecycle so every
//! test runs without a daemon; command semantics come from an embedded
//! virtual shell.

use std::sync::Arc;

use mm_runtime_container::{ContainerEnvironment, ContainerRuntime, FakeContainerRuntime};
use mm_runtime_environment::{
    EnvironmentConfig, EnvironmentError, EnvironmentManager, EnvironmentPath, ExecutionRequest,
    FileContent, FilesystemKind, IsolationKind, ResourceLimits, RuntimeEnvironment,
};
use tokio_util::sync::CancellationToken;

fn backend() -> (Arc<ContainerEnvironment>, Arc<FakeContainerRuntime>) {
    let runtime = Arc::new(FakeContainerRuntime::new());
    let backend = Arc::new(ContainerEnvironment::new(
        runtime.clone(),
        "debian:stable-slim",
        std::env::temp_dir().join("mm-container-workspaces"),
    ));
    (backend, runtime)
}

fn config(tenant: &str, project: &str) -> EnvironmentConfig {
    let mut config = EnvironmentConfig::hardened("container", tenant, project);
    config.filesystem.kind = FilesystemKind::Mounted;
    config
}

fn request(command: &str, key: &str) -> ExecutionRequest {
    ExecutionRequest::new(command, key)
}

#[tokio::test]
async fn state_persists_across_calls_in_one_environment() {
    let (env, _) = backend();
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
            request("echo $FOO", "r:c2"),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(second.resource_usage.commands_used, 2);
    assert!(second.stdout.contains("bar"), "{}", second.stdout);
}

#[tokio::test]
async fn two_environments_are_isolated() {
    let (env, _) = backend();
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
async fn isolation_kind_is_container_with_honest_audit() {
    let (env, runtime) = backend();
    assert!(!runtime.enforces_os_isolation());
    let descriptor = env.isolation();
    assert_eq!(descriptor.kind, IsolationKind::Container);
    let os = descriptor
        .enforcement
        .iter()
        .find(|entry| entry.mechanism == "os_process_isolation")
        .unwrap();
    assert!(!os.enforced, "fake client must not claim OS isolation");
    assert!(descriptor.audit_note.contains("test-only"));
    assert!(descriptor
        .enforcement
        .iter()
        .any(|entry| entry.mechanism == "network_deny_by_default" && entry.enforced));
}

#[tokio::test]
async fn memory_backing_is_refused_not_downgraded() {
    let (env, _) = backend();
    let mut bad = config("t", "p");
    bad.filesystem.kind = FilesystemKind::Memory;
    let error = env.start(bad).await.unwrap_err();
    assert!(
        matches!(error, EnvironmentError::Denied(_)),
        "unexpected: {error:?}"
    );
    assert!(error.to_string().contains("mounted"));
}

#[tokio::test]
async fn egress_allowlist_is_unsupported_not_silent() {
    let (env, _) = backend();
    let mut bad = config("t", "p");
    bad.network.egress = true;
    bad.network.allowlist = vec!["example.com".into()];
    let error = env.start(bad).await.unwrap_err();
    assert!(
        matches!(error, EnvironmentError::Unsupported(_)),
        "unexpected: {error:?}"
    );
}

#[tokio::test]
async fn host_filesystem_is_denied() {
    let (env, _) = backend();
    let mut bad = config("t", "p");
    bad.filesystem.kind = FilesystemKind::Host;
    let error = env.start(bad).await.unwrap_err();
    assert!(matches!(error, EnvironmentError::Denied(_)));
}

#[tokio::test]
async fn wrong_backend_and_profile_fail_explicitly() {
    let (env, _) = backend();
    let mut bad = config("t", "p");
    bad.backend = "bashkit".into();
    assert!(env.start(bad).await.is_err());
    let mut bad = config("t", "p");
    bad.profile = "debug".into();
    assert!(env.start(bad).await.is_err());
}

#[tokio::test]
async fn snapshots_are_none_and_stop_kills_handles() {
    let (env, _) = backend();
    let handle = env.start(config("t", "p")).await.unwrap();
    assert!(env.snapshot(&handle).await.unwrap().is_none());
    env.stop(handle.clone()).await.unwrap();
    // The handle is a value snapshot: liveness lives in the backend table,
    // so a stopped environment is gone, not conflicting.
    let error = env
        .execute(
            &handle,
            request("echo late", "r:c9"),
            CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(matches!(error, EnvironmentError::NotFound(_)));
}

#[tokio::test]
async fn session_budgets_fail_fast() {
    let (env, _) = backend();
    let mut limited = config("t", "p");
    limited.limits = ResourceLimits {
        max_session_commands: 1,
        ..ResourceLimits::default()
    };
    let handle = env.start(limited).await.unwrap();
    env.execute(
        &handle,
        request("echo one", "r:c1"),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    let error = env
        .execute(
            &handle,
            request("echo two", "r:c2"),
            CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(matches!(error, EnvironmentError::LimitExceeded(_)));
}

#[tokio::test]
async fn pre_cancelled_executions_never_reach_the_runtime() {
    let (env, runtime) = backend();
    let handle = env.start(config("t", "p")).await.unwrap();
    let cancel = CancellationToken::new();
    cancel.cancel();
    let result = env
        .execute(&handle, request("echo never", "r:c1"), cancel)
        .await
        .unwrap();
    assert!(result.cancelled);
    assert!(result.stopped);
    assert_eq!(runtime.exec_count(), 0);
}

#[tokio::test]
async fn cross_backend_handles_are_not_found() {
    let (env, _) = backend();
    let handle = env.start(config("t", "p")).await.unwrap();
    let mut foreign = handle.clone();
    foreign.backend = "bashkit".into();
    let error = env
        .execute(
            &foreign,
            request("echo x", "r:c1"),
            CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(matches!(error, EnvironmentError::NotFound(_)));
}

#[tokio::test]
async fn manager_scopes_handles_and_named_workspaces() {
    use mm_runtime_container::ContainerManager;
    let (backend, _) = backend();
    let manager = ContainerManager::new(backend, "t", "p");
    let mut named = config("t", "p");
    named.retention = mm_runtime_environment::RetentionPolicy::NamedWorkspace {
        name: "ws-1".into(),
    };
    let first = manager.start(named.clone()).await.unwrap();
    // Attaches to the live environment under the same name.
    let second = manager.start(named).await.unwrap();
    assert_eq!(first.instance, second.instance);
    // Cross-scope handles are denied.
    let mut foreign = second.clone();
    foreign.tenant = "other".into();
    let error = manager
        .execute(
            &foreign,
            request("echo x", "r:c1"),
            CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(matches!(error, EnvironmentError::Denied(_)));
    manager.stop(second).await.unwrap();
}
