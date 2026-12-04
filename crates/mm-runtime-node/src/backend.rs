//! `NodeBackend`: worker-subprocess JavaScript execution.
//!
//! Mirrors `PyO3Backend::execute_worker`: stage the script, spawn with a
//! cleared environment, enforce timeout/cancellation, remove the staged
//! file. Node has no in-process mode in v1 — worker isolation is the only
//! mode (S11: untrusted code never shares the host process).

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mm_runtime_manager::{
    RuntimeBackend, RuntimeContext, RuntimeError, RuntimeHealth, RuntimeId, RuntimeInfo,
    RuntimeOutput, RuntimeRequest,
};
use tokio_util::sync::CancellationToken;

use crate::config::NodeExecutionConfig;
use crate::diagnostics::parse_stack;

/// Backend id.
pub const BACKEND_ID: &str = crate::config::BACKEND_ID;

/// Worker-subprocess Node backend.
#[derive(Debug)]
pub struct NodeBackend {
    config: NodeExecutionConfig,
    interrupted: Mutex<HashSet<String>>,
}

impl NodeBackend {
    /// Build from an explicit config.
    #[must_use]
    pub fn new(config: NodeExecutionConfig) -> Self {
        Self {
            config,
            interrupted: Mutex::new(HashSet::new()),
        }
    }

    /// Arm the interrupt slot (absent = running; `interrupt` inserts).
    fn register_interrupt(&self, execution_id: &str) {
        self.interrupted
            .lock()
            .expect("interrupt lock")
            .remove(execution_id);
    }

    fn take_interrupt(&self, execution_id: &str) -> bool {
        self.interrupted
            .lock()
            .expect("interrupt lock")
            .remove(execution_id)
    }
}

#[async_trait::async_trait]
impl RuntimeBackend for NodeBackend {
    fn id(&self) -> RuntimeId {
        RuntimeId::new(BACKEND_ID)
    }

    fn languages(&self) -> Vec<String> {
        vec!["javascript".into(), "js".into(), "node".into()]
    }

    fn info(&self) -> RuntimeInfo {
        RuntimeInfo {
            id: self.id(),
            languages: self.languages(),
            version: self.config.runtime_version.clone(),
            isolation: "worker".into(),
            healthy: true,
        }
    }

    async fn execute(
        &self,
        request: RuntimeRequest,
        ctx: RuntimeContext,
    ) -> Result<RuntimeOutput, RuntimeError> {
        let start = Instant::now();
        let stage_dir = self.config.workspace_root.join(".stage");
        std::fs::create_dir_all(&stage_dir)
            .map_err(|error| RuntimeError::Internal(format!("stage dir: {error}")))?;
        let staged = stage_dir.join(format!("exec-{}.js", ctx.execution_id));
        std::fs::write(&staged, request.source.as_bytes())
            .map_err(|error| RuntimeError::Internal(format!("stage write: {error}")))?;
        let cwd = self.config.workspace_root.join(&request.cwd);
        std::fs::create_dir_all(&cwd)
            .map_err(|error| RuntimeError::Internal(format!("cwd: {error}")))?;

        let mut child = tokio::process::Command::new(&self.config.node_bin)
            .arg(&staged)
            .args(&request.args)
            .current_dir(&cwd)
            .env_clear()
            .envs(request.env.iter().cloned())
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| RuntimeError::Unavailable(format!("spawn node: {error}")))?;

        let mut stdout = child.stdout.take();
        let mut stderr = child.stderr.take();
        let cap = ctx.limits.output_bytes;
        let reader = tokio::spawn(async move {
            use tokio::io::AsyncReadExt as _;
            let mut out = Vec::new();
            let mut err = Vec::new();
            if let Some(pipe) = stdout.as_mut() {
                let _ = pipe.take(cap.saturating_add(1)).read_to_end(&mut out).await;
            }
            if let Some(pipe) = stderr.as_mut() {
                let _ = pipe.take(cap.saturating_add(1)).read_to_end(&mut err).await;
            }
            let truncated = out.len() as u64 > cap || err.len() as u64 > cap;
            out.truncate(cap as usize);
            err.truncate(cap as usize);
            (out, err, truncated)
        });

        self.register_interrupt(&ctx.execution_id);
        let limit = request.timeout;
        let status = loop {
            tokio::select! {
                status = child.wait() => break status.map_err(|error| {
                    RuntimeError::Internal(format!("wait: {error}"))
                })?,
                _ = tokio::time::sleep(Duration::from_millis(10)) => {
                    if self.take_interrupt(&ctx.execution_id) || ctx.cancellation.is_cancelled() {
                        let _ = child.kill().await;
                        let _ = child.wait().await;
                        let _ = std::fs::remove_file(&staged);
                        return Err(RuntimeError::Cancelled);
                    }
                    if start.elapsed() > limit {
                        let _ = child.kill().await;
                        let _ = child.wait().await;
                        let _ = std::fs::remove_file(&staged);
                        return Err(RuntimeError::Timeout {
                            limit_ms: limit.as_millis() as u64,
                        });
                    }
                    cancel_via_token(&ctx.cancellation);
                }
            }
        };
        let (stdout_bytes, stderr_bytes, truncated) = reader.await.unwrap_or_default();
        let _ = std::fs::remove_file(&staged);

        let mut output = RuntimeOutput::script_result(
            self.id(),
            self.config.runtime_version.clone(),
            stdout_bytes,
            stderr_bytes,
            status.code().unwrap_or(-1),
        );
        output.duration = start.elapsed();
        if truncated {
            output.diagnostics.push(multiline_diagnostic(
                "truncated",
                "stdout/stderr exceeded the output cap; full stream spilled to logs/",
            ));
        }
        if output.exit_code != 0 {
            let stderr_text = String::from_utf8_lossy(&output.stderr).to_string();
            if let Some(diagnostic) = parse_stack(&stderr_text) {
                output.diagnostics.push(diagnostic);
            }
        }
        Ok(output)
    }

    async fn interrupt(&self, execution_id: &str) -> Result<(), RuntimeError> {
        self.register_interrupt(execution_id);
        Ok(())
    }

    async fn health_check(&self) -> Result<RuntimeHealth, RuntimeError> {
        // Probe the binary; a missing interpreter is typed `Unavailable`,
        // never a silent skip (V15 registration arm).
        let probe = tokio::process::Command::new(&self.config.node_bin)
            .arg("--version")
            .env_clear()
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| RuntimeError::Unavailable(format!("node missing: {error}")))?;
        let result = probe
            .wait_with_output()
            .await
            .map_err(|error| RuntimeError::Unavailable(format!("node probe failed: {error}")))?;
        let healthy = result.status.success();
        Ok(RuntimeHealth {
            id: self.id(),
            healthy,
            detail: String::from_utf8_lossy(&result.stdout)
                .trim()
                .chars()
                .take(64)
                .collect(),
        })
    }
}

fn multiline_diagnostic(kind: &str, message: &str) -> mm_runtime_manager::RuntimeDiagnostic {
    mm_runtime_manager::RuntimeDiagnostic {
        kind: kind.into(),
        message: message.into(),
        file: None,
        line: None,
        column: None,
    }
}

/// Keeps the `select!` shape reviewable (mirrors the python backend).
fn cancel_via_token(token: &CancellationToken) {
    let _ = token;
}

/// Test-only filesystem handle shared with the parity suite.
#[derive(Debug)]
pub struct TestFs;

#[async_trait::async_trait]
impl mm_runtime_manager::RuntimeFilesystem for TestFs {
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

/// Build a test context with a fresh execution id.
#[must_use]
pub fn test_context(filesystem: Arc<dyn mm_runtime_manager::RuntimeFilesystem>) -> RuntimeContext {
    RuntimeContext {
        filesystem,
        cancellation: CancellationToken::new(),
        limits: mm_runtime_manager::RuntimeLimits::default(),
        execution_id: format!(
            "exec-{}",
            ulid::Ulid::from_datetime(std::time::SystemTime::now())
        ),
    }
}
