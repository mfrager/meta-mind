//! Phase 3 integration tests: persistence, isolation, budgets, network,
//! filesystem scoping, tool shape, snapshot, cancellation, retention.
//!
//! Every test builds a real `BashkitEnvironment` (no mocks below the
//! backend) with tight budgets so the suite runs in seconds.

use std::sync::Arc;
use std::time::Duration;

use mm_runtime_bashkit::{BashkitEnvironment, BashkitManager};
use mm_runtime_environment::{
    EnvironmentConfig, EnvironmentError, EnvironmentHandle, EnvironmentManager, EnvironmentPath,
    ExecutionRequest, FileContent, LifecycleState, RetentionPolicy, RuntimeEnvironment,
};
use tokio_util::sync::CancellationToken;

fn hardened(tenant: &str, project: &str) -> EnvironmentConfig {
    EnvironmentConfig::hardened("bashkit", tenant, project)
}

async fn live(config: EnvironmentConfig) -> (BashkitEnvironment, EnvironmentHandle) {
    let backend = BashkitEnvironment::new();
    let handle = backend.start(config).await.expect("start");
    (backend, handle)
}

fn exec(command: &str) -> ExecutionRequest {
    ExecutionRequest::new(command, format!("test:{command}"))
}

#[tokio::test]
async fn env_vars_files_and_cwd_persist_across_calls() {
    let (backend, handle) = live(hardened("t", "p")).await;

    let first = backend
        .execute(
            &handle,
            exec("export FOO=bar && mkdir -p sub && echo $FOO > sub/f.txt && pwd"),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(first.exit_status, 0);

    // Second call sees the variable, the file, and the directory.
    let second = backend
        .execute(
            &handle,
            exec("echo $FOO && cat sub/f.txt"),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(second.exit_status, 0);
    assert!(
        second.stdout.contains("bar"),
        "stdout was: {}",
        second.stdout
    );

    // `cd` persists too — and the backend re-pins it every call.
    backend
        .execute(&handle, exec("cd sub && pwd"), CancellationToken::new())
        .await
        .unwrap();
    let third = backend
        .execute(&handle, exec("pwd"), CancellationToken::new())
        .await
        .unwrap();
    // The cd prefix re-pins to the working dir each call, so scripts always
    // start scoped even after a persistent cd away.
    assert!(
        third.stdout.contains("/workspace"),
        "stdout was: {}",
        third.stdout
    );

    backend.stop(handle).await.unwrap();
}

#[tokio::test]
async fn two_handles_are_isolated() {
    let backend = BashkitEnvironment::new();
    let a = backend.start(hardened("t", "p")).await.unwrap();
    let b = backend.start(hardened("t", "p")).await.unwrap();

    backend
        .execute(
            &a,
            exec("export SECRET=a-secret && echo done"),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    let probe = backend
        .execute(
            &b,
            exec("echo \"got:${SECRET:-empty}\" && ls"),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert!(
        probe.stdout.contains("got:empty"),
        "stdout was: {}",
        probe.stdout
    );

    backend.stop(a).await.unwrap();
    backend.stop(b).await.unwrap();
}

#[tokio::test]
async fn stopped_handles_are_dead() {
    let (backend, handle) = live(hardened("t", "p")).await;
    backend.stop(handle.clone()).await.unwrap();
    let err = backend
        .execute(&handle, exec("echo hi"), CancellationToken::new())
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            EnvironmentError::NotFound(_) | EnvironmentError::Conflict(_)
        ),
        "{err}"
    );
}

#[tokio::test]
async fn manager_denies_cross_project_handles() {
    let backend = Arc::new(BashkitEnvironment::new());
    let manager_a = BashkitManager::new(Arc::clone(&backend), "t", "proj-a");
    let manager_b = BashkitManager::new(Arc::clone(&backend), "t", "proj-b");

    let handle = manager_a.start(hardened("t", "proj-a")).await.unwrap();
    let err = manager_b
        .execute(&handle, exec("echo hi"), CancellationToken::new())
        .await
        .unwrap_err();
    assert!(matches!(err, EnvironmentError::Denied(_)), "{err}");

    // The owning scope is unaffected.
    let ok = manager_a
        .execute(&handle, exec("echo hi"), CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(ok.exit_status, 0);
    manager_a.stop(handle).await.unwrap();
}

#[tokio::test]
async fn per_execution_output_cap_truncates_with_exact_totals() {
    let mut config = hardened("t", "p");
    config.limits.max_stdout_bytes = 64;
    let (backend, handle) = live(config).await;

    let result = backend
        .execute(&handle, exec("seq 1 1000"), CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(result.exit_status, 0);
    assert!(result.truncated.truncated);
    assert!(
        result.truncated.bytes_kept <= 128,
        "kept both streams under cap"
    );
    // Exact totals, not estimates: seq 1 1000 prints 3893 bytes.
    assert_eq!(result.truncated.bytes_total, 3893);
    assert!(result.stdout.len() <= 64);

    backend.stop(handle).await.unwrap();
}

#[tokio::test]
async fn fan_out_into_small_calls_hits_the_session_command_cap() {
    let mut config = hardened("t", "p");
    config.limits.max_session_commands = 10;
    let (backend, handle) = live(config).await;

    let mut limited = 0;
    for i in 0..30 {
        let outcome = backend
            .execute(
                &handle,
                ExecutionRequest::new("echo hi", format!("test:fanout:{i}")),
                CancellationToken::new(),
            )
            .await;
        match outcome {
            Ok(_) => {}
            Err(EnvironmentError::LimitExceeded(_)) => {
                limited += 1;
                break;
            }
            Err(other) => panic!("unexpected error: {other}"),
        }
    }
    assert_eq!(
        limited, 1,
        "session command cap must fire despite small calls"
    );
    backend.stop(handle).await.unwrap();
}

#[tokio::test]
async fn per_execution_command_cap_fires_on_long_scripts() {
    let mut config = hardened("t", "p");
    config.limits.max_commands_per_execution = 5;
    let (backend, handle) = live(config).await;

    let err = backend
        .execute(
            &handle,
            exec("echo 1 && echo 2 && echo 3 && echo 4 && echo 5 && echo 6 && echo 7 && echo 8"),
            CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, EnvironmentError::LimitExceeded(_)), "{err}");
    backend.stop(handle).await.unwrap();
}

#[tokio::test]
async fn cpu_time_cap_yields_limit_exceeded() {
    let mut config = hardened("t", "p");
    config.limits.exec_timeout_ms = 500;
    let (backend, handle) = live(config).await;

    let err = backend
        .execute(
            &handle,
            exec("while true; do :; done"),
            CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, EnvironmentError::LimitExceeded(_)), "{err}");
    backend.stop(handle).await.unwrap();
}

#[tokio::test]
async fn request_timeout_cannot_raise_the_configured_timeout() {
    let mut config = hardened("t", "p");
    config.limits.exec_timeout_ms = 400;
    let (backend, handle) = live(config).await;

    // The model asks for 30 s; the environment still enforces 400 ms.
    let mut request = exec("while true; do :; done");
    request.timeout_ms = Some(30_000);
    let err = backend
        .execute(&handle, request, CancellationToken::new())
        .await
        .unwrap_err();
    assert!(matches!(err, EnvironmentError::LimitExceeded(_)), "{err}");
    backend.stop(handle).await.unwrap();
}

#[tokio::test]
async fn default_deny_blocks_egress() {
    let (backend, handle) = live(hardened("t", "p")).await;
    let described = backend.describe(&handle).await.unwrap();
    assert_eq!(described["network"]["egress"], false);

    let result = backend
        .execute(
            &handle,
            exec("curl -sS -m 3 http://example.com || echo CURL_FAILED"),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert!(
        result.stdout.contains("CURL_FAILED"),
        "egress must fail closed, stdout was: {}",
        result.stdout
    );
    backend.stop(handle).await.unwrap();
}

#[tokio::test]
async fn allowlist_is_recorded_but_never_model_granted() {
    let mut config = hardened("t", "p");
    config.network.egress = true;
    config.network.allowlist = vec!["example.com".into()];
    let (backend, handle) = live(config).await;

    // The effective policy is auditable on the handle.
    let described = backend.describe(&handle).await.unwrap();
    assert_eq!(described["network"]["egress"], true);
    assert_eq!(
        described["network"]["allowlist"],
        serde_json::json!(["example.com"])
    );

    // A script cannot widen its own policy: an unlisted host stays blocked
    // even when egress is on for the listed one.
    let result = backend
        .execute(
            &handle,
            exec("curl -sS -m 3 http://notexample.com || echo BLOCKED"),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert!(
        result.stdout.contains("BLOCKED"),
        "unlisted host must stay blocked, stdout was: {}",
        result.stdout
    );
    backend.stop(handle).await.unwrap();
}

#[tokio::test]
async fn write_then_read_round_trip_inside_scope() {
    let (backend, handle) = live(hardened("t", "p")).await;

    backend
        .write_file(
            &handle,
            &EnvironmentPath::new("notes/hello.txt").unwrap(),
            FileContent::from_text("hello virtual fs"),
        )
        .await
        .unwrap();
    let content = backend
        .read_file(&handle, &EnvironmentPath::new("notes/hello.txt").unwrap())
        .await
        .unwrap();
    assert_eq!(content.text_lossy(), "hello virtual fs");

    // The script side sees the same file.
    let probe = backend
        .execute(
            &handle,
            exec("cat notes/hello.txt"),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert!(probe.stdout.contains("hello virtual fs"));

    backend.stop(handle).await.unwrap();
}

#[tokio::test]
async fn absolute_escapes_are_rejected() {
    let (backend, handle) = live(hardened("t", "p")).await;

    let err = backend
        .read_file(&handle, &EnvironmentPath::new("/etc/passwd").unwrap())
        .await
        .unwrap_err();
    assert!(matches!(err, EnvironmentError::InvalidPath(_)), "{err}");

    let err = backend
        .write_file(
            &handle,
            &EnvironmentPath::new("/tmp/evil.txt").unwrap(),
            FileContent::from_text("x"),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, EnvironmentError::InvalidPath(_)), "{err}");

    backend.stop(handle).await.unwrap();
}

#[tokio::test]
async fn missing_files_are_not_found() {
    let (backend, handle) = live(hardened("t", "p")).await;
    let err = backend
        .read_file(&handle, &EnvironmentPath::new("nope.txt").unwrap())
        .await
        .unwrap_err();
    assert!(matches!(err, EnvironmentError::NotFound(_)), "{err}");
    backend.stop(handle).await.unwrap();
}

#[tokio::test]
async fn readonly_environments_deny_writes() {
    let mut config = hardened("t", "p");
    config.filesystem.writable = false;
    let (backend, handle) = live(config).await;
    let err = backend
        .write_file(
            &handle,
            &EnvironmentPath::new("a.txt").unwrap(),
            FileContent::from_text("x"),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, EnvironmentError::Denied(_)), "{err}");
    backend.stop(handle).await.unwrap();
}

#[tokio::test]
async fn snapshot_checkpoints_with_backend_meta() {
    let (backend, handle) = live(hardened("t", "p")).await;
    backend
        .execute(&handle, exec("export MARK=1"), CancellationToken::new())
        .await
        .unwrap();

    let snapshot = backend.snapshot(&handle).await.unwrap().expect("snapshot");
    assert_eq!(snapshot.meta.backend, "bashkit");
    assert_eq!(snapshot.meta.env_id, handle.instance);
    assert_eq!(snapshot.meta.project, "p");
    assert!(snapshot.meta.counters.commands_used >= 1);

    backend.stop(handle).await.unwrap();
}

#[tokio::test]
async fn capabilities_and_isolation_are_honest() {
    let (backend, handle) = live(hardened("t", "p")).await;
    let caps = backend.capabilities();
    assert_eq!(caps.shell, mm_runtime_environment::TriState::Available);
    assert_eq!(caps.snapshots, mm_runtime_environment::TriState::Available);
    assert_eq!(
        caps.process_exec,
        mm_runtime_environment::TriState::Unsupported
    );
    let isolation = backend.isolation();
    assert_eq!(
        isolation.kind,
        mm_runtime_environment::IsolationKind::InProcessVirtual
    );
    assert!(isolation.audit_note.contains("not an OS sandbox"));
    backend.stop(handle).await.unwrap();
}

#[tokio::test]
async fn unsupported_profile_and_backend_fail_at_start() {
    let backend = BashkitEnvironment::new();
    let mut bad_profile = hardened("t", "p");
    bad_profile.profile = "standard".into();
    assert!(matches!(
        backend.start(bad_profile).await.unwrap_err(),
        EnvironmentError::Backend(_)
    ));

    let mut bad_backend = hardened("t", "p");
    bad_backend.backend = "container".into();
    assert!(matches!(
        backend.start(bad_backend).await.unwrap_err(),
        EnvironmentError::Backend(_)
    ));

    let mut host_fs = hardened("t", "p");
    host_fs.filesystem.kind = mm_runtime_environment::FilesystemKind::Host;
    assert!(matches!(
        backend.start(host_fs).await.unwrap_err(),
        EnvironmentError::Denied(_)
    ));
}

#[tokio::test]
async fn pre_cancelled_run_fails_promptly() {
    let (backend, handle) = live(hardened("t", "p")).await;
    let cancel = CancellationToken::new();
    cancel.cancel();

    let result = backend
        .execute(&handle, exec("echo should-not-print"), cancel)
        .await
        .unwrap();
    assert!(result.cancelled, "pre-cancelled run must report cancelled");
    assert!(
        result.stopped,
        "aborted-before-boundary must report stopped"
    );
    assert!(!result.stdout.contains("should-not-print"));
    backend.stop(handle).await.unwrap();
}

#[tokio::test]
async fn mid_run_cancel_reports_cancelled_and_stopped() {
    let (backend, handle) = live(hardened("t", "p")).await;
    let cancel = CancellationToken::new();
    let canceller = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(200)).await;
        canceller.cancel();
    });

    // Sleep in small steps so command boundaries arrive faster than any
    // budget: the cancel at ~200 ms must win the race.
    let result = backend
        .execute(&handle, exec("while true; do sleep 0.05; done"), cancel)
        .await
        .unwrap();
    assert!(result.cancelled, "cancelled flag must be set");
    assert!(result.stopped, "boundary abort must report stopped");
    backend.stop(handle).await.unwrap();
}

#[tokio::test]
async fn late_cancel_reports_cancelled_but_not_stopped() {
    let (backend, handle) = live(hardened("t", "p")).await;
    let cancel = CancellationToken::new();

    let result = backend
        .execute(&handle, exec("echo quick"), cancel.clone())
        .await
        .unwrap();
    assert_eq!(result.exit_status, 0);
    assert!(!result.cancelled);

    // Cancelling after completion marks the token, but the run already
    // finished: a later execution must not inherit the cancellation.
    cancel.cancel();
    let again = backend
        .execute(&handle, exec("echo again"), CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(again.exit_status, 0);
    assert!(!again.cancelled, "fresh token means no cancellation");
    backend.stop(handle).await.unwrap();
}

#[tokio::test]
async fn env_delta_applies_per_execution_only() {
    let (backend, handle) = live(hardened("t", "p")).await;

    let mut request = exec("echo delta-is:$DELTA_KEY");
    request.env_delta.insert("DELTA_KEY".into(), "yes".into());
    let with = backend
        .execute(&handle, request, CancellationToken::new())
        .await
        .unwrap();
    assert!(
        with.stdout.contains("delta-is:yes"),
        "stdout was: {}",
        with.stdout
    );

    // The delta is restored afterwards: later calls do not see it.
    let without = backend
        .execute(
            &handle,
            exec("echo delta-is:${DELTA_KEY:-gone}"),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert!(
        without.stdout.contains("delta-is:gone"),
        "stdout was: {}",
        without.stdout
    );
    backend.stop(handle).await.unwrap();
}

#[tokio::test]
async fn named_workspaces_reattach_while_live() {
    let backend = Arc::new(BashkitEnvironment::new());
    let manager = BashkitManager::new(Arc::clone(&backend), "t", "p");

    let mut config = hardened("t", "p");
    config.retention = RetentionPolicy::NamedWorkspace {
        name: "ws-1".into(),
    };
    let first = manager.start(config.clone()).await.unwrap();
    manager
        .execute(
            &first,
            exec("export WS_MARK=kept"),
            CancellationToken::new(),
        )
        .await
        .unwrap();

    let second = manager.start(config).await.unwrap();
    assert_eq!(
        first.instance, second.instance,
        "named workspace must reattach"
    );
    let probe = manager
        .execute(
            &second,
            exec("echo mark-is:$WS_MARK"),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert!(probe.stdout.contains("mark-is:kept"));

    manager.stop(second).await.unwrap();
    // After stop the name is free: a fresh environment is created.
    let mut config2 = hardened("t", "p");
    config2.retention = RetentionPolicy::NamedWorkspace {
        name: "ws-1".into(),
    };
    let third = manager.start(config2).await.unwrap();
    assert_ne!(first.instance, third.instance);
    manager.stop(third).await.unwrap();
}

#[tokio::test]
async fn manager_rejects_foreign_scope_configs() {
    let backend = Arc::new(BashkitEnvironment::new());
    let manager = BashkitManager::new(backend, "t", "p");
    let err = manager.start(hardened("t", "other")).await.unwrap_err();
    assert!(matches!(err, EnvironmentError::Denied(_)), "{err}");
}

#[tokio::test]
async fn dead_handle_state_conflicts() {
    let (backend, mut handle) = live(hardened("t", "p")).await;
    handle.state = LifecycleState::Stopped;
    let err = backend
        .execute(&handle, exec("echo hi"), CancellationToken::new())
        .await
        .unwrap_err();
    assert!(matches!(err, EnvironmentError::Conflict(_)), "{err}");
    handle.state = LifecycleState::Ready;
    backend.stop(handle).await.unwrap();
}
