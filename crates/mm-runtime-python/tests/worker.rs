//! S4–S5: scripts return proper shell results through the worker.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use mm_runtime_manager::{
    ExecutionMode, RuntimeBackend, RuntimeContext, RuntimeError, RuntimeFilesystem, RuntimeId,
    RuntimeLimits, RuntimeManager, RuntimeRequest,
};
use mm_runtime_python::{environment::PythonExecutionMode, PyO3Backend, PythonExecutionConfig};
use tokio_util::sync::CancellationToken;

#[derive(Debug)]
struct TestFs;
#[async_trait::async_trait]
impl RuntimeFilesystem for TestFs {
    async fn read(&self, _path: &str) -> Result<Vec<u8>, mm_runtime_manager::FilesystemError> {
        Err(mm_runtime_manager::FilesystemError::NotFound("test".into()))
    }
    async fn write(
        &self,
        _path: &str,
        _data: &[u8],
    ) -> Result<(), mm_runtime_manager::FilesystemError> {
        Ok(())
    }
    async fn exists(&self, _path: &str) -> Result<bool, mm_runtime_manager::FilesystemError> {
        Ok(false)
    }
    async fn list(
        &self,
        _path: &str,
    ) -> Result<Vec<mm_runtime_manager::FilesystemEntry>, mm_runtime_manager::FilesystemError> {
        Ok(vec![])
    }
    async fn metadata(
        &self,
        _path: &str,
    ) -> Result<mm_runtime_manager::FilesystemMetadata, mm_runtime_manager::FilesystemError> {
        Err(mm_runtime_manager::FilesystemError::NotFound("test".into()))
    }
    async fn remove(&self, _path: &str) -> Result<(), mm_runtime_manager::FilesystemError> {
        Ok(())
    }
    async fn rename(
        &self,
        _from: &str,
        _to: &str,
    ) -> Result<(), mm_runtime_manager::FilesystemError> {
        Ok(())
    }
}

fn worker_backend(root: &std::path::Path) -> PyO3Backend {
    PyO3Backend::new(PythonExecutionConfig {
        mode: PythonExecutionMode::Worker,
        workspace_root: root.to_path_buf(),
        python_bin: "python3".into(),
        runtime_version: "3.14.x".into(),
    })
}

fn request(source: &str, timeout: Duration) -> (RuntimeRequest, RuntimeContext) {
    let request = RuntimeRequest {
        runtime: RuntimeId::new("cpython-pyo3"),
        source: source.into(),
        filename: Some("test.py".into()),
        args: vec![],
        cwd: ".".into(),
        env: vec![],
        timeout,
        stdin: None,
        mode: ExecutionMode::Worker,
    };
    let ctx = RuntimeContext {
        filesystem: Arc::new(TestFs),
        cancellation: CancellationToken::new(),
        limits: RuntimeLimits::default(),
        execution_id: format!(
            "exec-{}",
            ulid::Ulid::from_datetime(std::time::SystemTime::now())
        ),
    };
    (request, ctx)
}

#[tokio::test]
async fn worker_runs_script_and_returns_shell_result() {
    let dir = tempfile::tempdir().unwrap();
    let backend = worker_backend(dir.path());
    let (request, ctx) = request("print('mean=3.5')", Duration::from_secs(30));
    let output = backend.execute(request, ctx).await.expect("worker runs");
    assert!(output.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("mean=3.5"));
    assert_eq!(output.runtime.0, "cpython-pyo3");
    assert_eq!(output.environment, None);
}

#[tokio::test]
async fn file_exchange_through_shared_workspace() {
    let dir = tempfile::tempdir().unwrap();
    let backend = worker_backend(dir.path());
    let (request, ctx) = request(
        "import json; json.dump({'n': 1}, open('intermediate.json', 'w'))",
        Duration::from_secs(30),
    );
    let output = backend.execute(request, ctx).await.expect("worker runs");
    assert!(output.success());
    // The shell sees the same file the script committed.
    let staged =
        std::fs::read_to_string(dir.path().join("intermediate.json")).expect("shell reads");
    assert!(staged.contains("\"n\": 1"));
}

#[tokio::test]
async fn exception_is_a_nonzero_result_with_diagnostic() {
    let dir = tempfile::tempdir().unwrap();
    let backend = worker_backend(dir.path());
    let (request, ctx) = request("raise ValueError('boom')", Duration::from_secs(30));
    let output = backend
        .execute(request, ctx)
        .await
        .expect("exception is Ok");
    assert!(!output.success());
    assert_eq!(output.exit_code, 1);
    assert!(!output.diagnostics.is_empty(), "NC16: traceback attached");
    assert!(output
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.kind.contains("ValueError")));
}

#[tokio::test]
async fn host_timeout_is_typed_not_a_script_result() {
    let dir = tempfile::tempdir().unwrap();
    // Backend must be alive across the await: keep tempdir, move path in.
    let backend = Arc::new(worker_backend(dir.path()));
    let (request, ctx) = request("import time; time.sleep(30)", Duration::from_millis(400));
    let error = backend
        .execute(request, ctx)
        .await
        .expect_err("must time out");
    assert!(
        matches!(error, RuntimeError::Timeout { .. }),
        "got {error:?}"
    );
}

#[tokio::test]
async fn cancellation_is_distinct_from_timeout() {
    let dir = tempfile::tempdir().unwrap();
    let backend = Arc::new(worker_backend(dir.path()));
    let (request, ctx) = request("import time; time.sleep(30)", Duration::from_secs(30));
    let token = ctx.cancellation.clone();
    let handle = tokio::spawn(async move { backend.execute(request, ctx).await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    token.cancel();
    let error = handle.await.expect("join").expect_err("must cancel");
    assert!(matches!(error, RuntimeError::Cancelled), "got {error:?}");
}

#[tokio::test]
async fn backend_registers_and_resolves_like_any_runtime() {
    let manager = RuntimeManager::new();
    let dir = tempfile::tempdir().unwrap();
    let backend = Arc::new(worker_backend(dir.path()));
    manager.register(backend.clone()).unwrap();
    manager.set_default("python", backend.id()).unwrap();
    let resolved = manager.resolve("python", None).unwrap();
    assert_eq!(resolved.id().0, "cpython-pyo3");
    let list = manager.list();
    assert!(list.iter().any(|info| info.id.0 == "cpython-pyo3"));
    let health = backend.health_check().await.unwrap();
    assert!(health.healthy);
    // argv parsing rejects interactive mode (no REPL surface, §14.22).
    assert!(mm_runtime_python::parse_python_args(&["-i"]).is_err());
}

#[tokio::test]
async fn python_flag_off_selects_worker() {
    let dir = tempfile::tempdir().unwrap();
    let backend = PyO3Backend::new(PythonExecutionConfig::from_host_flag(
        false,
        dir.path().into(),
    ));
    assert_eq!(backend.info().isolation, "worker");
    let (request, ctx) = request("print('flag-off')", Duration::from_secs(30));
    let output = backend.execute(request, ctx).await.expect("worker runs");
    assert!(output.success());
}

/// Without the `python` Cargo feature, `runtime.python.enabled=true` is a
/// typed `Unavailable` — never a silent fallback (RR8).
#[cfg(not(feature = "python"))]
#[tokio::test]
async fn python_flag_on_without_feature_is_typed_unavailable() {
    let dir = tempfile::tempdir().unwrap();
    let backend = PyO3Backend::new(PythonExecutionConfig::from_host_flag(
        true,
        dir.path().into(),
    ));
    assert_eq!(backend.info().isolation, "in-process");
    let (request, ctx) = request("print('nope')", Duration::from_secs(30));
    let error = backend
        .execute(request, ctx)
        .await
        .expect_err("needs the feature");
    assert!(
        matches!(error, RuntimeError::Unavailable(_)),
        "got {error:?}"
    );
}

#[test]
fn environment_pin_refuses_unpinned_recorded_runs() {
    let unpinned = mm_runtime_python::PythonEnvironment {
        id: "analysis".into(),
        python_version: "3.14.x".into(),
        site_packages: vec![],
        package_lock: None,
        environment_root: "/tmp/env".into(),
    };
    assert!(!unpinned.is_pinned());
    let _ = HashMap::<String, String>::new();
}
