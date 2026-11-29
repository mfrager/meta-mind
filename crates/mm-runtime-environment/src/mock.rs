//! Scripted mocks for the environment contract suite.
//!
//! [`MockEnvironment`] is an in-memory [`RuntimeEnvironment`] with per-handle
//! state (files, variables, command counters), enforceable limits, deny-by-
//! default networking, and snapshot/restore. [`MockManager`] scopes it to one
//! tenant/project and validates every handle. Phase 4 reuses both to prove
//! the coordinator is independent of any concrete backend.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

use crate::capabilities::{EnvironmentCapabilities, TriState};
use crate::config::EnvironmentConfig;
use crate::errors::EnvironmentError;
use crate::execution::{ExecutionRequest, ExecutionResult, ResourceUsage, TruncationInfo};
use crate::files::{EnvironmentPath, FileContent};
use crate::ids::{EnvironmentHandle, EnvironmentId, LifecycleState, SnapshotId};
use crate::isolation::IsolationDescriptor;
use crate::lifecycle::{EnvironmentSnapshot, RuntimeEnvironment, SnapshotMeta};
use crate::manager::{validate_handle, EnvironmentManager};

/// Per-handle backend state.
#[derive(Debug, Clone)]
struct Instance {
    config: EnvironmentConfig,
    files: HashMap<String, Vec<u8>>,
    env_vars: HashMap<String, String>,
    command_log: Vec<String>,
    commands_used: u64,
    output_bytes: u64,
    stopped: bool,
}

/// Stored snapshot payload: metadata plus the captured files and variables.
type SnapshotEntry = (
    SnapshotMeta,
    HashMap<String, Vec<u8>>,
    HashMap<String, String>,
);

/// A scripted execution result, returned verbatim for a matching command.
#[derive(Debug, Clone)]
struct ScriptedOutput {
    stdout: String,
    stderr: String,
    exit_status: i32,
}

/// An in-memory [`RuntimeEnvironment`].
#[derive(Debug)]
pub struct MockEnvironment {
    backend: EnvironmentId,
    caps: EnvironmentCapabilities,
    isolation: IsolationDescriptor,
    instances: Mutex<HashMap<String, Instance>>,
    scripts: Mutex<HashMap<String, ScriptedOutput>>,
    snapshots: Mutex<HashMap<String, SnapshotEntry>>,
}

impl MockEnvironment {
    /// A shell-like mock backend named `"mock"`.
    pub fn new() -> Self {
        Self {
            backend: EnvironmentId::new("mock"),
            caps: EnvironmentCapabilities::shell_only(),
            isolation: IsolationDescriptor::in_process_virtual(
                "mock backend: in-memory virtual shell for contract tests",
            ),
            instances: Mutex::new(HashMap::new()),
            scripts: Mutex::new(HashMap::new()),
            snapshots: Mutex::new(HashMap::new()),
        }
    }

    /// A backend with no snapshot capability (for `Unsupported` paths).
    pub fn without_snapshots() -> Self {
        let mut env = Self::new();
        env.caps.snapshots = TriState::Unsupported;
        env
    }

    /// Script `command` to return this output verbatim.
    pub fn script_output(&self, command: impl Into<String>, stdout: impl Into<String>) {
        self.scripts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(
                command.into(),
                ScriptedOutput {
                    stdout: stdout.into(),
                    stderr: String::new(),
                    exit_status: 0,
                },
            );
    }

    /// Restore `snapshot_id` into `handle` (test-only; backends expose this
    /// through their own snapshot APIs in later phases).
    pub fn restore(
        &self,
        handle: &EnvironmentHandle,
        snapshot_id: &SnapshotId,
    ) -> Result<(), EnvironmentError> {
        let (meta, files, vars) = self
            .snapshots
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(snapshot_id.as_str())
            .cloned()
            .ok_or_else(|| EnvironmentError::NotFound("snapshot not found".into()))?;
        if meta.backend != self.backend.as_str() || meta.env_id != handle.instance {
            return Err(EnvironmentError::SnapshotIncompatible(
                "snapshot belongs to another backend or environment".into(),
            ));
        }
        let mut instances = self.instances.lock().unwrap_or_else(|e| e.into_inner());
        let instance = instances
            .get_mut(handle.instance.as_str())
            .ok_or_else(|| EnvironmentError::NotFound("environment not found".into()))?;
        instance.files = files;
        instance.env_vars = vars;
        Ok(())
    }

    fn live_instance(
        &self,
        handle: &EnvironmentHandle,
    ) -> Result<std::sync::MutexGuard<'_, HashMap<String, Instance>>, EnvironmentError> {
        if handle.backend != self.backend.as_str() {
            return Err(EnvironmentError::NotFound(format!(
                "backend `{}` does not serve this handle",
                handle.backend
            )));
        }
        if handle.state != LifecycleState::Ready {
            return Err(EnvironmentError::Conflict(format!(
                "environment {} is not live",
                handle.instance
            )));
        }
        Ok(self.instances.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// Whether the command looks like network egress (for deny-by-default).
    fn is_egress_attempt(command: &str) -> bool {
        let lower = command.to_ascii_lowercase();
        lower.contains("curl")
            || lower.contains("wget")
            || lower.contains("http://")
            || lower.contains("https://")
    }

    /// Apply `export KEY=VALUE ...` segments so later calls observe them.
    fn apply_exports(instance: &mut Instance, command: &str) {
        for segment in command.split("&&").flat_map(|part| part.split(';')) {
            let segment = segment
                .trim()
                .strip_prefix("export ")
                .unwrap_or(segment.trim());
            if segment.trim_start_matches("export ").contains('=') || segment.contains('=') {
                let assignment = segment
                    .trim()
                    .strip_prefix("export ")
                    .unwrap_or(segment.trim());
                if let Some((key, value)) = assignment.split_once('=') {
                    let key = key.trim();
                    if !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                    {
                        instance
                            .env_vars
                            .insert(key.to_owned(), value.trim().to_owned());
                    }
                }
            }
        }
    }
}

impl Default for MockEnvironment {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait::async_trait]
impl RuntimeEnvironment for MockEnvironment {
    fn id(&self) -> EnvironmentId {
        EnvironmentId::new(self.backend.as_str())
    }

    fn capabilities(&self) -> EnvironmentCapabilities {
        self.caps.clone()
    }

    fn isolation(&self) -> IsolationDescriptor {
        self.isolation.clone()
    }

    async fn start(
        &self,
        config: EnvironmentConfig,
    ) -> Result<EnvironmentHandle, EnvironmentError> {
        config.validate()?;
        let id = EnvironmentId::generate();
        let handle = EnvironmentHandle {
            backend: self.backend.as_str().to_owned(),
            instance: EnvironmentId::new(id.as_str()),
            tenant: config.tenant.clone(),
            project: config.project.clone(),
            session_id: None,
            run_id: None,
            state: LifecycleState::Ready,
        };
        self.instances
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(
                id.as_str().to_owned(),
                Instance {
                    config,
                    files: HashMap::new(),
                    env_vars: HashMap::new(),
                    command_log: Vec::new(),
                    commands_used: 0,
                    output_bytes: 0,
                    stopped: false,
                },
            );
        Ok(handle)
    }

    async fn execute(
        &self,
        handle: &EnvironmentHandle,
        request: ExecutionRequest,
        cancel: CancellationToken,
    ) -> Result<ExecutionResult, EnvironmentError> {
        if cancel.is_cancelled() {
            return Err(EnvironmentError::Cancelled);
        }
        // `sleep N` simulates a long command for cancellation tests.
        if request.command.trim_start().starts_with("sleep") {
            let started = Instant::now();
            loop {
                if cancel.is_cancelled() {
                    return Ok(ExecutionResult {
                        stdout: String::new(),
                        stderr: "cancelled".into(),
                        exit_status: 130,
                        truncated: TruncationInfo {
                            truncated: false,
                            bytes_kept: 0,
                            bytes_total: 9,
                        },
                        resource_usage: ResourceUsage {
                            duration_ms: started.elapsed().as_millis() as u64,
                            ..Default::default()
                        },
                        cancelled: true,
                        stopped: true,
                    });
                }
                if started.elapsed() >= Duration::from_secs(5) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }

        let mut instances = self.live_instance(handle)?;
        let instance = instances.get_mut(handle.instance.as_str()).ok_or_else(|| {
            EnvironmentError::NotFound(format!("environment {} not found", handle.instance))
        })?;
        if instance.stopped {
            return Err(EnvironmentError::Conflict(format!(
                "environment {} is stopped",
                handle.instance
            )));
        }
        if !instance.config.network.egress && Self::is_egress_attempt(&request.command) {
            return Err(EnvironmentError::Denied(
                "network egress is denied by policy".into(),
            ));
        }
        if instance.commands_used >= instance.config.limits.max_session_commands {
            return Err(EnvironmentError::LimitExceeded(format!(
                "session command budget ({}) exhausted",
                instance.config.limits.max_session_commands
            )));
        }

        let started = Instant::now();
        Self::apply_exports(instance, &request.command);
        instance.commands_used += 1;
        instance.command_log.push(request.command.clone());

        let scripted = self
            .scripts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&request.command)
            .cloned();
        let (mut stdout, stderr, exit_status) = match scripted {
            Some(output) => (output.stdout, output.stderr, output.exit_status),
            None => (
                format!("mock-exec({}): {}", instance.commands_used, request.command),
                String::new(),
                0,
            ),
        };

        let cap = request
            .output_limit_bytes
            .unwrap_or(instance.config.limits.max_stdout_bytes);
        let bytes_total = stdout.len() + stderr.len();
        let truncated = stdout.len() > cap;
        if truncated {
            stdout.truncate(cap);
        }
        instance.output_bytes += bytes_total as u64;
        let usage = ResourceUsage {
            commands_used: instance.commands_used,
            output_bytes: instance.output_bytes,
            duration_ms: started.elapsed().as_millis() as u64,
        };
        Ok(ExecutionResult {
            stdout,
            stderr,
            exit_status,
            truncated: TruncationInfo {
                truncated,
                bytes_kept: cap.min(bytes_total),
                bytes_total,
            },
            resource_usage: usage,
            cancelled: false,
            stopped: false,
        })
    }

    async fn read_file(
        &self,
        handle: &EnvironmentHandle,
        path: &EnvironmentPath,
    ) -> Result<FileContent, EnvironmentError> {
        let instances = self.live_instance(handle)?;
        let instance = instances.get(handle.instance.as_str()).ok_or_else(|| {
            EnvironmentError::NotFound(format!("environment {} not found", handle.instance))
        })?;
        if instance.stopped {
            return Err(EnvironmentError::Conflict("environment is stopped".into()));
        }
        instance
            .files
            .get(path.relative())
            .map(|bytes| FileContent {
                bytes: bytes.clone(),
                media_type: "text/plain".into(),
            })
            .ok_or_else(|| {
                EnvironmentError::NotFound(format!("file `{}` not found", path.as_str()))
            })
    }

    async fn write_file(
        &self,
        handle: &EnvironmentHandle,
        path: &EnvironmentPath,
        content: FileContent,
    ) -> Result<(), EnvironmentError> {
        let mut instances = self.live_instance(handle)?;
        let instance = instances.get_mut(handle.instance.as_str()).ok_or_else(|| {
            EnvironmentError::NotFound(format!("environment {} not found", handle.instance))
        })?;
        if instance.stopped {
            return Err(EnvironmentError::Conflict("environment is stopped".into()));
        }
        instance
            .files
            .insert(path.relative().to_owned(), content.bytes);
        Ok(())
    }

    async fn snapshot(
        &self,
        handle: &EnvironmentHandle,
    ) -> Result<Option<EnvironmentSnapshot>, EnvironmentError> {
        if self.caps.snapshots == TriState::Unsupported {
            return Ok(None);
        }
        let instances = self.live_instance(handle)?;
        let instance = instances.get(handle.instance.as_str()).ok_or_else(|| {
            EnvironmentError::NotFound(format!("environment {} not found", handle.instance))
        })?;
        let id = SnapshotId::generate();
        let meta = SnapshotMeta {
            backend: self.backend.as_str().to_owned(),
            format_version: 1,
            env_id: handle.instance.clone(),
            counters: ResourceUsage {
                commands_used: instance.commands_used,
                output_bytes: instance.output_bytes,
                duration_ms: 0,
            },
            project: handle.project.clone(),
            session: handle.session_id.clone(),
        };
        self.snapshots
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(
                id.as_str().to_owned(),
                (
                    meta.clone(),
                    instance.files.clone(),
                    instance.env_vars.clone(),
                ),
            );
        Ok(Some(EnvironmentSnapshot { id, meta }))
    }

    async fn stop(&self, handle: EnvironmentHandle) -> Result<(), EnvironmentError> {
        let mut instances = self.instances.lock().unwrap_or_else(|e| e.into_inner());
        match instances.get_mut(handle.instance.as_str()) {
            Some(instance) => {
                instance.stopped = true;
                Ok(())
            }
            None => Err(EnvironmentError::NotFound(format!(
                "environment {} not found",
                handle.instance
            ))),
        }
    }
}

/// A [`MockEnvironment`] scoped to one tenant/project with per-op validation.
#[derive(Debug)]
pub struct MockManager {
    env: std::sync::Arc<MockEnvironment>,
    tenant: String,
    project: String,
}

impl MockManager {
    /// Scope `env` to (`tenant`, `project`). Handles from any other scope
    /// are denied on every operation.
    pub fn scoped(
        env: std::sync::Arc<MockEnvironment>,
        tenant: impl Into<String>,
        project: impl Into<String>,
    ) -> Self {
        Self {
            env,
            tenant: tenant.into(),
            project: project.into(),
        }
    }

    fn check(&self, handle: &EnvironmentHandle) -> Result<(), EnvironmentError> {
        validate_handle(handle, &self.tenant, &self.project)
    }
}

#[async_trait::async_trait]
impl EnvironmentManager for MockManager {
    async fn start(
        &self,
        mut config: EnvironmentConfig,
    ) -> Result<EnvironmentHandle, EnvironmentError> {
        // The manager owns scope: the config must agree with it.
        config.tenant = self.tenant.clone();
        config.project = self.project.clone();
        self.env.start(config).await
    }

    async fn execute(
        &self,
        handle: &EnvironmentHandle,
        request: ExecutionRequest,
        cancel: CancellationToken,
    ) -> Result<ExecutionResult, EnvironmentError> {
        self.check(handle)?;
        self.env.execute(handle, request, cancel).await
    }

    async fn read_file(
        &self,
        handle: &EnvironmentHandle,
        path: &EnvironmentPath,
    ) -> Result<FileContent, EnvironmentError> {
        self.check(handle)?;
        self.env.read_file(handle, path).await
    }

    async fn write_file(
        &self,
        handle: &EnvironmentHandle,
        path: &EnvironmentPath,
        content: FileContent,
    ) -> Result<(), EnvironmentError> {
        self.check(handle)?;
        self.env.write_file(handle, path, content).await
    }

    async fn snapshot(
        &self,
        handle: &EnvironmentHandle,
    ) -> Result<Option<EnvironmentSnapshot>, EnvironmentError> {
        self.check(handle)?;
        self.env.snapshot(handle).await
    }

    async fn stop(&self, handle: EnvironmentHandle) -> Result<(), EnvironmentError> {
        self.check(&handle)?;
        self.env.stop(handle).await
    }

    fn capabilities(&self) -> EnvironmentCapabilities {
        self.env.capabilities()
    }

    fn isolation(&self) -> IsolationDescriptor {
        self.env.isolation()
    }
}
