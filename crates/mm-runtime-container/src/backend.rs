//! The backend: [`ContainerEnvironment`] implements
//! [`RuntimeEnvironment`] over one [`ContainerRuntime`] client.
//!
//! Each live handle maps to exactly one container for the handle's whole
//! lifetime; the container idles on `sleep infinity` and every tool call
//! becomes one `exec`. Session affinity is the workspace: the host
//! workspace directory is bind-mounted into the container, so files and
//! (via the shell) cwd/variables persist across calls.
//!
//! Budgets mirror the bashkit backend: per-session command and output-byte
//! accumulators with fail-fast errors, per-stream truncation to the
//! configured cap, and tighten-only timeout overrides. Cancellation never
//! reaches the interpreter as a lie: a dead token fails fast before exec,
//! and a mid-exec cancel stops observing while honestly reporting
//! `stopped: false` (the exec may continue server-side).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use mm_runtime_bashkit::{fs::scope_path, profile::effective_timeout_ms};
use mm_runtime_environment::{
    EnvironmentCapabilities, EnvironmentConfig, EnvironmentError, EnvironmentHandle, EnvironmentId,
    EnvironmentPath, EnvironmentSnapshot, ExecutionRequest, ExecutionResult, FileContent,
    IsolationDescriptor, IsolationKind, ResourceUsage, RuntimeEnvironment, TriState,
};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;
use tracing::{debug, info};

use crate::client::{ContainerRuntime, ContainerSpec, ExecSpec};

/// Backend id used in handles, snapshots, and lifecycle events.
pub const BACKEND_ID: &str = "container";

/// One live container and its accumulated state.
struct Session {
    container_id: String,
    workspace_host: PathBuf,
    config: ActiveConfig,
    commands_used: u64,
    output_bytes: u64,
}

/// Resolved per-session configuration, kept for auditing.
#[derive(Debug, Clone)]
struct ActiveConfig {
    limits: mm_runtime_environment::ResourceLimits,
    working_dir: String,
    writable: bool,
    tenant: String,
    project: String,
}

/// The container runtime backend over any [`ContainerRuntime`] client.
pub struct ContainerEnvironment {
    runtime: Arc<dyn ContainerRuntime>,
    image: String,
    workspace_root: PathBuf,
    sessions: Mutex<HashMap<EnvironmentId, Session>>,
}

impl ContainerEnvironment {
    /// Serve environments through `runtime` (image from [`crate::ContainerConfig`]).
    pub fn new(
        runtime: Arc<dyn ContainerRuntime>,
        image: impl Into<String>,
        workspace_root: impl Into<PathBuf>,
    ) -> Self {
        Self {
            runtime,
            image: image.into(),
            workspace_root: workspace_root.into(),
            sessions: Mutex::new(HashMap::new()),
        }
    }

    /// Whether `id` currently resolves to a live session.
    pub async fn is_live(&self, id: &EnvironmentId) -> bool {
        self.sessions.lock().await.contains_key(id)
    }

    /// Auditable effective configuration for one handle.
    pub async fn describe(
        &self,
        handle: &EnvironmentHandle,
    ) -> Result<serde_json::Value, EnvironmentError> {
        let sessions = self.sessions.lock().await;
        let session = sessions.get(&handle.instance).ok_or_else(|| {
            EnvironmentError::NotFound(format!("no such environment: {}", handle.instance))
        })?;
        let config = &session.config;
        Ok(serde_json::json!({
            "backend": BACKEND_ID,
            "profile": "hardened",
            "runtime": self.runtime.name(),
            "tenant": config.tenant,
            "project": config.project,
            "limits": {
                "max_commands_per_execution": config.limits.max_commands_per_execution,
                "max_session_commands": config.limits.max_session_commands,
                "max_stdout_bytes": config.limits.max_stdout_bytes,
                "max_session_output_bytes": config.limits.max_session_output_bytes,
                "exec_timeout_ms": config.limits.exec_timeout_ms,
                "function_depth": config.limits.function_depth,
            },
            "network": {
                "egress": false,
                "allowlist": [],
            },
            "filesystem": {
                "working_dir": config.working_dir,
                "writable": config.writable,
            },
            "usage": {
                "session_commands": session.commands_used,
                "output_bytes": session.output_bytes,
            },
        }))
    }
}

impl std::fmt::Debug for ContainerEnvironment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContainerEnvironment")
            .field("backend", &BACKEND_ID)
            .field("runtime", &self.runtime.name())
            .finish_non_exhaustive()
    }
}

/// Validate env-delta keys: plain `NAME=value` identifiers only.
fn validate_env_key(key: &str) -> Result<(), EnvironmentError> {
    let mut chars = key.chars();
    let first_ok = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
    if !first_ok || !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(EnvironmentError::InvalidPath(format!(
            "invalid environment variable name: `{key}`"
        )));
    }
    Ok(())
}

/// The v1 script wrapper: pin the directory, apply the env delta, run.
fn build_script(cwd: &str, env_delta: &[(String, String)], command: &str) -> String {
    let mut script = String::new();
    script.push_str("cd ");
    script.push_str(&sh_quote(cwd));
    for (key, value) in env_delta {
        script.push_str(" && export ");
        script.push_str(key);
        script.push('=');
        script.push_str(&sh_quote(value));
    }
    script.push_str(" && ");
    script.push_str(command);
    script
}

/// Single-quote a shell word.
fn sh_quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', "'\\''"))
}

#[async_trait::async_trait]
impl RuntimeEnvironment for ContainerEnvironment {
    fn id(&self) -> EnvironmentId {
        EnvironmentId::new(BACKEND_ID)
    }

    fn capabilities(&self) -> EnvironmentCapabilities {
        EnvironmentCapabilities {
            // The client can reach a network-capable runtime, but v1 policy
            // refuses it — same shape as the bashkit backend.
            network: TriState::Denied,
            persistent_workspace: TriState::Available,
            ..EnvironmentCapabilities::shell_only()
        }
    }

    fn isolation(&self) -> IsolationDescriptor {
        IsolationDescriptor {
            kind: IsolationKind::Container,
            enforcement: vec![
                mm_runtime_environment::Enforcement {
                    mechanism: "os_process_isolation".into(),
                    enforced: self.runtime.enforces_os_isolation(),
                },
                mm_runtime_environment::Enforcement {
                    mechanism: "filesystem_scope".into(),
                    enforced: true,
                },
                mm_runtime_environment::Enforcement {
                    mechanism: "network_deny_by_default".into(),
                    enforced: true,
                },
            ],
            audit_note: format!(
                "container backend via {}. {}",
                self.runtime.name(),
                self.runtime.audit()
            ),
        }
    }

    async fn start(
        &self,
        config: EnvironmentConfig,
    ) -> Result<EnvironmentHandle, EnvironmentError> {
        config.validate()?;
        if config.backend != BACKEND_ID {
            return Err(EnvironmentError::Backend(format!(
                "this backend serves `{BACKEND_ID}`, not `{}`",
                config.backend
            )));
        }
        if config.profile != "hardened" {
            return Err(EnvironmentError::Backend(format!(
                "unsupported profile `{}`: v1 serves `hardened` only",
                config.profile
            )));
        }
        // The container boundary is a mounted workspace. Memory/virtual
        // backings have no reviewed adapter here — refuse, never downgrade.
        let writable = match config.filesystem.kind {
            mm_runtime_environment::FilesystemKind::Mounted => config.filesystem.writable,
            mm_runtime_environment::FilesystemKind::Host => {
                return Err(EnvironmentError::Denied(
                    "host filesystem access is not permitted in v1".into(),
                ));
            }
            _ => {
                return Err(EnvironmentError::Denied(
                    "container backend requires a mounted workspace \
                     (filesystem = \"mounted\")"
                        .into(),
                ));
            }
        };
        // Deny-by-default is structural (`--network none`); per-host egress
        // needs a reviewed network driver — fail loudly instead.
        if config.network.egress {
            return Err(EnvironmentError::Unsupported(
                "container egress allowlists require a reviewed network driver \
                 (Phase 7 follow-up); v1 denies all egress"
                    .into(),
            ));
        }
        let id = EnvironmentId::generate();
        let workspace_host = self
            .workspace_root
            .join(format!("{}-{}", config.tenant, config.project))
            .join(id.as_str());
        std::fs::create_dir_all(&workspace_host).map_err(|error| {
            EnvironmentError::Backend(format!(
                "cannot provision workspace {}: {error}",
                workspace_host.display()
            ))
        })?;
        let container_id = self
            .runtime
            .create(&ContainerSpec {
                image: self.image.clone(),
                workspace_host: workspace_host.clone(),
                working_dir: config.working_dir.clone(),
                hostname: "metamind".into(),
                network_none: true,
                memory_bytes: 512 * 1024 * 1024,
            })
            .await?;
        info!(
            backend = BACKEND_ID,
            env = %id,
            tenant = %config.tenant,
            project = %config.project,
            "environment started"
        );
        self.sessions.lock().await.insert(
            id.clone(),
            Session {
                container_id,
                workspace_host,
                config: ActiveConfig {
                    limits: config.limits.clone(),
                    working_dir: config.working_dir.clone(),
                    writable,
                    tenant: config.tenant.clone(),
                    project: config.project.clone(),
                },
                commands_used: 0,
                output_bytes: 0,
            },
        );
        Ok(EnvironmentHandle {
            backend: BACKEND_ID.into(),
            instance: id,
            tenant: config.tenant,
            project: config.project,
            session_id: None,
            run_id: None,
            state: mm_runtime_environment::LifecycleState::Ready,
        })
    }

    async fn execute(
        &self,
        handle: &EnvironmentHandle,
        request: ExecutionRequest,
        cancel: CancellationToken,
    ) -> Result<ExecutionResult, EnvironmentError> {
        if handle.backend != BACKEND_ID {
            return Err(EnvironmentError::NotFound(format!(
                "handle belongs to backend `{}`, not `{BACKEND_ID}`",
                handle.backend
            )));
        }
        if !handle.is_live() {
            return Err(EnvironmentError::Conflict(format!(
                "environment {} is not live",
                handle.instance
            )));
        }
        // Fail fast on cancellation: a dead token never reaches the runtime.
        if cancel.is_cancelled() {
            return Ok(cancelled_result(0, 0));
        }

        let sessions = self.sessions.lock().await;
        let session = sessions.get(&handle.instance).ok_or_else(|| {
            EnvironmentError::NotFound(format!("no such environment: {}", handle.instance))
        })?;
        // Fail fast: spent budgets never start another execution.
        if session.commands_used >= session.config.limits.max_session_commands {
            return Err(EnvironmentError::LimitExceeded(format!(
                "session command budget exhausted: {} used",
                session.commands_used
            )));
        }
        if session.output_bytes >= session.config.limits.max_session_output_bytes {
            return Err(EnvironmentError::LimitExceeded(format!(
                "session output budget exhausted: {} bytes used",
                session.output_bytes
            )));
        }
        // Scoped cwd override: resolve now so escapes fail before execution.
        let working_dir = session.config.working_dir.clone();
        let cwd_override = request
            .cwd
            .as_deref()
            .map(|cwd| {
                let scoped = scope_path(&working_dir, &EnvironmentPath::new(cwd)?)?;
                Ok::<String, EnvironmentError>(scoped.to_string_lossy().into_owned())
            })
            .transpose()?;
        for key in request.env_delta.keys() {
            validate_env_key(key)?;
        }
        // The request override may only tighten the configured timeout.
        let timeout_ms =
            effective_timeout_ms(session.config.limits.exec_timeout_ms, request.timeout_ms);
        let cap = request
            .output_limit_bytes
            .unwrap_or(session.config.limits.max_stdout_bytes);
        let env_delta: Vec<(String, String)> = request
            .env_delta
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let script = build_script(
            cwd_override
                .as_deref()
                .unwrap_or(&session.config.working_dir),
            &env_delta,
            &request.command,
        );
        let spec = ExecSpec {
            script,
            cwd: session.config.working_dir.clone(),
            env: env_delta,
            stdin: request.stdin.clone(),
            timeout_ms,
        };
        let container_id = session.container_id.clone();
        drop(sessions);

        // Bridge run cancellation: a dead token stops the wait, and the
        // result reports cancellation without claiming the exec stopped.
        let started = Instant::now();
        let exec = self.runtime.exec(&container_id, &spec);
        let output = tokio::select! {
            biased;
            _ = cancel.cancelled() => None,
            result = exec => Some(result),
        };
        let duration_ms = started.elapsed().as_millis().min(u64::MAX as u128) as u64;
        let cancelled = cancel.is_cancelled();
        let output = match output {
            Some(result) => result?,
            None => {
                return Ok(ExecutionResult {
                    stdout: String::new(),
                    stderr: String::new(),
                    exit_status: 130,
                    truncated: mm_runtime_environment::TruncationInfo {
                        truncated: false,
                        bytes_kept: 0,
                        bytes_total: 0,
                    },
                    resource_usage: ResourceUsage {
                        commands_used: 0,
                        output_bytes: 0,
                        duration_ms,
                    },
                    cancelled: true,
                    stopped: false,
                });
            }
        };

        let mut sessions = self.sessions.lock().await;
        let session = sessions.get_mut(&handle.instance).ok_or_else(|| {
            EnvironmentError::NotFound(format!("no such environment: {}", handle.instance))
        })?;
        session.commands_used += 1;
        // Truncate byte vectors first (byte slicing is always safe), then
        // decode lossily — mirroring the bashkit backend per-stream cap.
        let mut stdout_kept = output.stdout;
        let mut stderr_kept = output.stderr;
        let stdout_total = stdout_kept.len();
        let stderr_total = stderr_kept.len();
        stdout_kept.truncate(cap);
        stderr_kept.truncate(cap);
        session.output_bytes += (stdout_total + stderr_total) as u64;
        let truncated = stdout_total > stdout_kept.len() || stderr_total > stderr_kept.len();
        let kept = stdout_kept.len() + stderr_kept.len();
        let stdout = String::from_utf8_lossy(&stdout_kept).into_owned();
        let stderr = String::from_utf8_lossy(&stderr_kept).into_owned();
        debug!(
            env = %handle.instance,
            exit = output.exit_status,
            stdout_bytes = stdout_total,
            stderr_bytes = stderr_total,
            cancelled,
            "execution finished"
        );
        Ok(ExecutionResult {
            stdout,
            stderr,
            exit_status: output.exit_status,
            truncated: mm_runtime_environment::TruncationInfo {
                truncated,
                bytes_kept: kept,
                bytes_total: stdout_total + stderr_total,
            },
            resource_usage: ResourceUsage {
                commands_used: session.commands_used,
                output_bytes: session.output_bytes,
                duration_ms: output.duration_ms.max(duration_ms),
            },
            // A cancel that lands after completion ran to completion:
            // report it, but never claim the run stopped.
            cancelled,
            stopped: false,
        })
    }

    async fn read_file(
        &self,
        handle: &EnvironmentHandle,
        path: &EnvironmentPath,
    ) -> Result<FileContent, EnvironmentError> {
        if handle.backend != BACKEND_ID {
            return Err(EnvironmentError::NotFound(format!(
                "handle belongs to backend `{}`, not `{BACKEND_ID}`",
                handle.backend
            )));
        }
        if !handle.is_live() {
            return Err(EnvironmentError::Conflict(format!(
                "environment {} is not live",
                handle.instance
            )));
        }
        let sessions = self.sessions.lock().await;
        let session = sessions.get(&handle.instance).ok_or_else(|| {
            EnvironmentError::NotFound(format!("no such environment: {}", handle.instance))
        })?;
        let bytes = self.runtime.read_file(&session.container_id, path).await?;
        Ok(FileContent {
            bytes,
            media_type: "application/octet-stream".into(),
        })
    }

    async fn write_file(
        &self,
        handle: &EnvironmentHandle,
        path: &EnvironmentPath,
        content: FileContent,
    ) -> Result<(), EnvironmentError> {
        if handle.backend != BACKEND_ID {
            return Err(EnvironmentError::NotFound(format!(
                "handle belongs to backend `{}`, not `{BACKEND_ID}`",
                handle.backend
            )));
        }
        if !handle.is_live() {
            return Err(EnvironmentError::Conflict(format!(
                "environment {} is not live",
                handle.instance
            )));
        }
        let sessions = self.sessions.lock().await;
        let session = sessions.get(&handle.instance).ok_or_else(|| {
            EnvironmentError::NotFound(format!("no such environment: {}", handle.instance))
        })?;
        if !session.config.writable {
            return Err(EnvironmentError::Denied("environment is read-only".into()));
        }
        self.runtime
            .write_file(&session.container_id, path, &content.bytes)
            .await
    }

    async fn snapshot(
        &self,
        handle: &EnvironmentHandle,
    ) -> Result<Option<EnvironmentSnapshot>, EnvironmentError> {
        let sessions = self.sessions.lock().await;
        if !sessions.contains_key(&handle.instance) {
            return Err(EnvironmentError::NotFound(format!(
                "no such environment: {}",
                handle.instance
            )));
        }
        // No checkpoint capability in v1; the coordinator resumes from a
        // fresh environment instead.
        Ok(None)
    }

    async fn stop(&self, handle: EnvironmentHandle) -> Result<(), EnvironmentError> {
        let session = self.sessions.lock().await.remove(&handle.instance);
        let session = session.ok_or_else(|| {
            EnvironmentError::NotFound(format!("no such environment: {}", handle.instance))
        })?;
        let result = self.runtime.remove(&session.container_id).await;
        // Workspace GC: best-effort, never masks a remove failure.
        let _ = std::fs::remove_dir_all(&session.workspace_host);
        result
    }
}

/// A pre-execution cancellation: nothing started, so nothing continued.
fn cancelled_result(commands_used: u64, output_bytes: u64) -> ExecutionResult {
    ExecutionResult {
        stdout: String::new(),
        stderr: String::new(),
        exit_status: 130,
        truncated: mm_runtime_environment::TruncationInfo {
            truncated: false,
            bytes_kept: 0,
            bytes_total: 0,
        },
        resource_usage: ResourceUsage {
            commands_used,
            output_bytes,
            duration_ms: 0,
        },
        cancelled: true,
        stopped: true,
    }
}

impl Default for ContainerEnvironment {
    fn default() -> Self {
        Self::new(
            Arc::new(crate::FakeContainerRuntime::new()),
            "debian:stable-slim",
            std::path::PathBuf::from("data/core/container-workspaces"),
        )
    }
}
