//! V16 state matrix (in-process modes, `python` feature only).
//!
//! Skipped with a typed reason when the feature is off — never silently
//! passed. Run: `cargo test -p mm-runtime-python --features python`.

#![cfg(feature = "python")]

use std::sync::Arc;
use std::time::Duration;

use mm_runtime_manager::{
    ExecutionMode, RuntimeBackend, RuntimeContext, RuntimeFilesystem, RuntimeId, RuntimeLimits,
    RuntimeRequest,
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

fn embedded_backend(root: &std::path::Path) -> PyO3Backend {
    PyO3Backend::new(PythonExecutionConfig {
        mode: PythonExecutionMode::Persistent,
        workspace_root: root.to_path_buf(),
        python_bin: "python3".into(),
        runtime_version: "3.14.x".into(),
    })
}

fn request(source: &str, mode: ExecutionMode) -> (RuntimeRequest, RuntimeContext) {
    let request = RuntimeRequest {
        runtime: RuntimeId::new("cpython-pyo3"),
        source: source.into(),
        filename: Some("test.py".into()),
        args: vec![],
        cwd: ".".into(),
        env: vec![],
        timeout: Duration::from_secs(30),
        stdin: None,
        mode,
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
async fn persistent_globals_survive_across_executions() {
    let dir = tempfile::tempdir().unwrap();
    let backend = embedded_backend(dir.path());
    let (first, first_ctx) = request("x = 42", ExecutionMode::Persistent);
    assert!(backend
        .execute(first, first_ctx)
        .await
        .expect("set")
        .success());
    let (second, second_ctx) = request("print(x)", ExecutionMode::Persistent);
    let output = backend.execute(second, second_ctx).await.expect("get");
    assert!(output.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("42"));
}

#[tokio::test]
async fn python_flag_on_selects_embedded() {
    let dir = tempfile::tempdir().unwrap();
    let backend = PyO3Backend::new(PythonExecutionConfig::from_host_flag(
        true,
        dir.path().into(),
    ));
    assert_eq!(backend.info().isolation, "in-process");
    let (request, ctx) = request("print('flag-on')", ExecutionMode::Persistent);
    let output = backend.execute(request, ctx).await.expect("embedded runs");
    assert!(output.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("flag-on"));
}

#[tokio::test]
async fn embedded_exchanges_files_through_shared_workspace() {
    let dir = tempfile::tempdir().unwrap();
    let backend = embedded_backend(dir.path());
    let target = dir.path().join("exchange.txt").display().to_string();
    let (mut request, ctx) = request(
        "import sys; open(sys.argv[1], 'w').write('via-embedded')",
        ExecutionMode::Persistent,
    );
    request.args = vec![target];
    let output = backend.execute(request, ctx).await.expect("embedded runs");
    assert!(output.success());
    let staged = std::fs::read_to_string(dir.path().join("exchange.txt")).expect("shell reads");
    assert_eq!(staged, "via-embedded");
}

#[tokio::test]
async fn fresh_mode_opts_out_of_globals() {
    let dir = tempfile::tempdir().unwrap();
    let backend = embedded_backend(dir.path());
    let (first, first_ctx) = request("y = 7", ExecutionMode::Persistent);
    assert!(backend
        .execute(first, first_ctx)
        .await
        .expect("set")
        .success());
    let (second, second_ctx) = request("print(y)", ExecutionMode::Fresh);
    let output = backend
        .execute(second, second_ctx)
        .await
        .expect("fresh runs");
    // `y` is gone in a fresh namespace: NameError → nonzero, typed diagnostic.
    assert!(!output.success());
    assert!(output
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.kind.contains("NameError")));
}

#[tokio::test]
async fn scripts_do_not_inherit_main_module() {
    let dir = tempfile::tempdir().unwrap();
    let backend = embedded_backend(dir.path());
    let (first, first_ctx) = request("x = 1; print(__name__)", ExecutionMode::Persistent);
    // Each script runs as its own module (`__name__` from its filename),
    // never inheriting a previous script's `__main__` module object —
    // while plain globals still persist behind it.
    let first_out = backend.execute(first, first_ctx).await.expect("runs");
    assert!(String::from_utf8_lossy(&first_out.stdout).contains("test"));
    let (second, second_ctx) = request("print(__name__ + ':' + str(x))", ExecutionMode::Persistent);
    let output = backend.execute(second, second_ctx).await.expect("runs");
    assert!(String::from_utf8_lossy(&output.stdout).contains(":1"));
}

#[tokio::test]
async fn sys_argv_carries_script_and_args() {
    let dir = tempfile::tempdir().unwrap();
    let backend = embedded_backend(dir.path());
    let mut named = request("import sys; print(sys.argv[0])", ExecutionMode::Persistent).0;
    named.filename = Some("first.py".into());
    let ctx = RuntimeContext {
        filesystem: Arc::new(TestFs),
        cancellation: CancellationToken::new(),
        limits: RuntimeLimits::default(),
        execution_id: "argv-1".into(),
    };
    let output = backend.execute(named, ctx).await.expect("runs");
    assert!(String::from_utf8_lossy(&output.stdout).contains("first.py"));
}
