//! The backend: [`BashkitEnvironment`] implements
//! [`RuntimeEnvironment`] on one
//! `bashkit::Bash` interpreter per live handle.
//!
//! Session affinity is the whole point: the instance table maps each
//! [`EnvironmentId`] to its session (interpreter + resolved budgets +
//! byte counters + snapshots), and the interpreter is never recreated while
//! the handle is live, so `export`, `cd`, and files persist across calls.
//!
//! Budgets are dual-layer: bashkit enforces per-execution and
//! session-accumulated command counts itself, while this backend pre-checks
//! the session output-byte budget (fail fast, before spending model time)
//! and tracks exact output totals from the streaming callbacks for the
//! coordinator's spillover decision.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use bashkit::{Bash, ExecOptions};
use mm_runtime_environment::{
    EnvironmentCapabilities, EnvironmentConfig, EnvironmentError, EnvironmentHandle, EnvironmentId,
    EnvironmentPath, EnvironmentSnapshot, ExecutionRequest, ExecutionResult, FileContent,
    IsolationDescriptor, ResourceUsage, RuntimeEnvironment, SnapshotId, SnapshotMeta, TriState,
};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

use crate::fs::scope_path;
use crate::network::allowlist_for_policy;
use crate::profile::{
    effective_timeout_ms, execution_limits, filesystem_limits, hardened_profile, session_limits,
};

/// Backend id used in handles, snapshots, and lifecycle events.
pub const BACKEND_ID: &str = "bashkit";

/// Envelope version for [`SnapshotMeta::format_version`].
///
/// This is Meta-Mind's envelope version, pinned to bashkit 0.22 snapshot
/// semantics (reader v2). Snapshots are backend-opaque and non-portable:
/// a snapshot restores only on the same bashkit version.
pub const SNAPSHOT_FORMAT_VERSION: u32 = 1;

/// Resolved per-session configuration: the numbers actually installed in the
/// interpreter, kept for auditing via [`BashkitEnvironment::describe`].
#[derive(Debug, Clone)]
struct ActiveConfig {
    limits: mm_runtime_environment::ResourceLimits,
    network_egress: bool,
    allowlist: Vec<String>,
    working_dir: String,
    writable: bool,
    tenant: String,
    project: String,
}

/// One live interpreter and its accumulated state.
struct Session {
    bash: Bash,
    config: ActiveConfig,
    /// Output bytes kept across calls (exact totals, not truncated views).
    output_bytes: u64,
    snapshots: HashMap<SnapshotId, Vec<u8>>,
}

/// The Bashkit runtime backend.
pub struct BashkitEnvironment {
    sessions: Mutex<HashMap<EnvironmentId, Session>>,
}

impl BashkitEnvironment {
    /// An empty backend with no live environments.
    pub fn new() -> Self {
        Self {
            sessions: Mutex::new(HashMap::new()),
        }
    }

    /// Whether `id` currently resolves to a live session.
    pub async fn is_live(&self, id: &EnvironmentId) -> bool {
        self.sessions.lock().await.contains_key(id)
    }

    /// Analyze `script` without executing it: command names plus whether the
    /// script is opaque to static analysis. Advisory only — the
    /// execution-time gates stay authoritative. Unparsable scripts yield an
    /// opaque, command-less hint instead of an error.
    pub(crate) async fn analyze(
        &self,
        handle: &EnvironmentHandle,
        script: &str,
    ) -> Result<crate::inspect::ScriptHint, EnvironmentError> {
        let sessions = self.sessions.lock().await;
        let session = sessions.get(&handle.instance).ok_or_else(|| {
            EnvironmentError::NotFound(format!("no such environment: {}", handle.instance))
        })?;
        match session.bash.analyze(script) {
            Ok(analysis) => Ok(crate::inspect::ScriptHint {
                commands: analysis
                    .command_names()
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                opaque: analysis.is_opaque(),
            }),
            Err(_) => Ok(crate::inspect::ScriptHint {
                commands: Vec::new(),
                opaque: true,
            }),
        }
    }

    /// Auditable effective configuration for one handle: resolved budgets,
    /// network posture, isolation note. Returns `NotFound` for dead handles.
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
                "egress": config.network_egress,
                "allowlist": config.allowlist,
            },
            "filesystem": {
                "working_dir": config.working_dir,
                "writable": config.writable,
            },
            "usage": {
                "session_commands": session.bash.session_counters().0,
                "output_bytes": session.output_bytes,
            },
        }))
    }
}

impl Default for BashkitEnvironment {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for BashkitEnvironment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BashkitEnvironment")
            .field("backend", &BACKEND_ID)
            .finish_non_exhaustive()
    }
}

/// Map a bashkit failure to the environment taxonomy.
///
/// Fail-closed throughout: resource exhaustion is `LimitExceeded`, network
/// errors under a deny-by-default policy are `Denied`, everything else is a
/// backend error. Cancellation never surfaces here — it is reported in-band
/// via the `cancelled`/`stopped` flags.
fn map_error(error: bashkit::Error, egress: bool) -> EnvironmentError {
    match error {
        bashkit::Error::ResourceLimit(limit) => EnvironmentError::LimitExceeded(limit.to_string()),
        bashkit::Error::Network(message) if !egress => {
            EnvironmentError::Denied(format!("network egress denied by policy: {message}"))
        }
        bashkit::Error::Network(message) => {
            EnvironmentError::Backend(format!("network error: {message}"))
        }
        bashkit::Error::Io(error) if error.kind() == std::io::ErrorKind::NotFound => {
            EnvironmentError::NotFound(error.to_string())
        }
        other => EnvironmentError::Backend(other.to_string()),
    }
}

/// Single-quote a shell word.
fn sh_quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', "'\\''"))
}

/// Build the effective script: force the scoped directory, apply the
/// per-execution env delta, then run the command.
///
/// The `cd` prefix re-pins the directory on every call because scripts may
/// `cd` away persistently; a failed `cd` fails the execution instead of
/// running the command somewhere unexpected.
fn build_script(
    working_dir: &str,
    cwd_override: Option<&str>,
    env_delta: &[(String, String)],
    command: &str,
) -> String {
    let mut script = String::new();
    script.push_str("cd ");
    script.push_str(&sh_quote(cwd_override.unwrap_or(working_dir)));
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

/// Validate env-delta keys: plain `NAME=value` identifiers only, so a delta
/// can never smuggle shell syntax through the `export` prefix.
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

#[async_trait::async_trait]
impl RuntimeEnvironment for BashkitEnvironment {
    fn id(&self) -> EnvironmentId {
        EnvironmentId::new(BACKEND_ID)
    }

    fn capabilities(&self) -> EnvironmentCapabilities {
        EnvironmentCapabilities {
            // The transport is compiled in, but the default policy refuses
            // it; per-environment policy is auditable via `describe`.
            network: TriState::Denied,
            ..EnvironmentCapabilities::shell_only()
        }
    }

    fn isolation(&self) -> IsolationDescriptor {
        IsolationDescriptor::in_process_virtual(
            "bashkit 0.22 hardened profile: in-memory VFS, empty network \
             allowlist unless the manager allowlists hosts, session + \
             per-execution command budgets, 64 MiB FS quota. In-process \
             virtual shell — not an OS sandbox.",
        )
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
        let writable = match config.filesystem.kind {
            mm_runtime_environment::FilesystemKind::Memory
            | mm_runtime_environment::FilesystemKind::Virtual => config.filesystem.writable,
            // Config validation already rejects Host; Mounted has no
            // reviewed adapter in v1, so refuse it here too (defense in
            // depth — never silently downgrade to memory).
            mm_runtime_environment::FilesystemKind::Mounted => {
                return Err(EnvironmentError::Denied(
                    "workspace mounts are not supported in v1".into(),
                ));
            }
            mm_runtime_environment::FilesystemKind::Host => {
                return Err(EnvironmentError::Denied(
                    "host filesystem access is not permitted in v1".into(),
                ));
            }
        };

        let allowlist = allowlist_for_policy(&config.network);
        let bash = Bash::builder()
            .profile(hardened_profile())
            .limits(execution_limits(&config.limits))
            .session_limits(session_limits(&config.limits))
            .filesystem_limits(filesystem_limits())
            .username(&config.identity)
            .hostname("metamind")
            .cwd(&config.working_dir)
            .network(allowlist)
            .build();

        // The fresh VFS only provisions the user's home; the scoped working
        // dir must exist before the `cd` prefix can pin it.
        bash.fs()
            .mkdir(Path::new(&config.working_dir), true)
            .await
            .map_err(|error| map_error(error, config.network.egress))?;

        let id = EnvironmentId::generate();
        info!(
            backend = BACKEND_ID,
            env = %id,
            tenant = %config.tenant,
            project = %config.project,
            egress = config.network.egress,
            "environment started"
        );
        self.sessions.lock().await.insert(
            id.clone(),
            Session {
                bash,
                config: ActiveConfig {
                    limits: config.limits.clone(),
                    network_egress: config.network.egress,
                    allowlist: config.network.allowlist.clone(),
                    working_dir: config.working_dir.clone(),
                    writable,
                    tenant: config.tenant.clone(),
                    project: config.project.clone(),
                },
                output_bytes: 0,
                snapshots: HashMap::new(),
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
        let mut sessions = self.sessions.lock().await;
        let session = sessions.get_mut(&handle.instance).ok_or_else(|| {
            EnvironmentError::NotFound(format!("no such environment: {}", handle.instance))
        })?;

        // Fail fast on cancellation: a dead token never reaches the
        // interpreter. Stopped is honest here — nothing started, so nothing
        // continued.
        if cancel.is_cancelled() {
            let (commands, _) = session.bash.session_counters();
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
                    commands_used: commands,
                    output_bytes: session.output_bytes,
                    duration_ms: 0,
                },
                cancelled: true,
                stopped: true,
            });
        }

        // Fail fast: a session that already spent its output budget never
        // starts another execution.
        if session.output_bytes >= session.config.limits.max_session_output_bytes {
            return Err(EnvironmentError::LimitExceeded(format!(
                "session output budget exhausted: {} bytes used",
                session.output_bytes
            )));
        }

        // Scoped cwd override: resolve now so escapes fail before execution.
        let cwd_override = request
            .cwd
            .as_deref()
            .map(|cwd| {
                let scoped = scope_path(&session.config.working_dir, &EnvironmentPath::new(cwd)?)?;
                Ok::<String, EnvironmentError>(scoped.to_string_lossy().into_owned())
            })
            .transpose()?;
        for key in request.env_delta.keys() {
            validate_env_key(key)?;
        }

        // The request override may only tighten the configured timeout —
        // never raise it (anti-evasion).
        let timeout_ms =
            effective_timeout_ms(session.config.limits.exec_timeout_ms, request.timeout_ms);
        let cap = request
            .output_limit_bytes
            .unwrap_or(session.config.limits.max_stdout_bytes);
        let egress = session.config.network_egress;

        let env_delta: Vec<(String, String)> = request
            .env_delta
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let script = build_script(
            &session.config.working_dir,
            cwd_override.as_deref(),
            &env_delta,
            &request.command,
        );

        let mut options = ExecOptions::new().timeout(std::time::Duration::from_millis(timeout_ms));
        if let Some(stdin) = request.stdin.clone() {
            options = options.stdin(stdin);
        }

        // Bridge the run cancellation into bashkit's abort flag. The flag is
        // per-execution: a late cancel (after the run finished) sets it, but
        // it is dropped here, so it can never leak into the next execution.
        let abort = Arc::new(AtomicBool::new(false));
        let abort_watch = Arc::clone(&abort);
        let cancel_watch = cancel.clone();
        let watch = tokio::spawn(async move {
            cancel_watch.cancelled().await;
            abort_watch.store(true, Ordering::SeqCst);
        });

        // Exact byte accounting: keep the first `cap` bytes per stream for
        // the result, count every byte for the truncation record. Chunk
        // boundaries are observed here; the run-sink wiring for live chunks
        // lands with Phase 4's tool adapter.
        let mut stdout_kept: Vec<u8> = Vec::new();
        let mut stderr_kept: Vec<u8> = Vec::new();
        let mut stdout_total: usize = 0;
        let mut stderr_total: usize = 0;
        let started = Instant::now();
        let outcome = session
            .bash
            .execute(&script)
            .options(options)
            .cancel_with(Arc::clone(&abort))
            .stdout_fn(|chunk| {
                stdout_total += chunk.len();
                let room = cap.saturating_sub(stdout_kept.len());
                stdout_kept.extend_from_slice(&chunk[..chunk.len().min(room)]);
                async { Ok::<(), bashkit::Error>(()) }
            })
            .stderr_fn(|chunk| {
                stderr_total += chunk.len();
                let room = cap.saturating_sub(stderr_kept.len());
                stderr_kept.extend_from_slice(&chunk[..chunk.len().min(room)]);
                async { Ok::<(), bashkit::Error>(()) }
            })
            .await;
        watch.abort();
        let duration_ms = started.elapsed().as_millis().min(u64::MAX as u128) as u64;

        // Restore env-delta keys so a per-execution delta never leaks into
        // later calls. Best-effort: a failed restore warns, it never fails
        // an otherwise good execution.
        if !env_delta.is_empty() {
            let restore = format!(
                "unset {}",
                env_delta
                    .iter()
                    .map(|(key, _)| key.as_str())
                    .collect::<Vec<_>>()
                    .join(" ")
            );
            if let Err(error) = session.bash.exec(restore.as_str()).await {
                warn!(env = %handle.instance, "env-delta restore failed: {error}");
            }
        }

        // Token state, not the watcher flag: the watcher may lose the race
        // against a fast execution, but the token never lies.
        let cancelled = cancel.is_cancelled();
        let _ = abort.load(Ordering::SeqCst);
        let (session_commands, _) = session.bash.session_counters();
        session.output_bytes += (stdout_total + stderr_total) as u64;

        match outcome {
            Ok(result) => {
                let stdout = String::from_utf8_lossy(&stdout_kept).into_owned();
                let stderr = String::from_utf8_lossy(&stderr_kept).into_owned();
                debug!(
                    env = %handle.instance,
                    exit = result.exit_code,
                    stdout_bytes = stdout_total,
                    stderr_bytes = stderr_total,
                    cancelled,
                    "execution finished"
                );
                Ok(ExecutionResult {
                    stdout,
                    stderr,
                    exit_status: result.exit_code,
                    truncated: mm_runtime_environment::TruncationInfo {
                        truncated: stdout_total > stdout_kept.len()
                            || stderr_total > stderr_kept.len(),
                        bytes_kept: stdout_kept.len() + stderr_kept.len(),
                        bytes_total: stdout_total + stderr_total,
                    },
                    resource_usage: ResourceUsage {
                        commands_used: session_commands,
                        output_bytes: session.output_bytes,
                        duration_ms,
                    },
                    // A cancel that lands after completion ran to completion:
                    // report it, but never claim the run stopped.
                    cancelled,
                    stopped: false,
                })
            }
            Err(bashkit::Error::Cancelled) => Ok(ExecutionResult {
                stdout: String::new(),
                stderr: String::new(),
                exit_status: 130,
                truncated: mm_runtime_environment::TruncationInfo {
                    truncated: false,
                    bytes_kept: 0,
                    bytes_total: stdout_total + stderr_total,
                },
                resource_usage: ResourceUsage {
                    commands_used: session_commands,
                    output_bytes: session.output_bytes,
                    duration_ms,
                },
                cancelled: true,
                stopped: true,
            }),
            // Bashkit reports session-command exhaustion as a plain
            // execution error, not a ResourceLimit. Reclassify against the
            // authoritative counters: if the session budget is spent, this
            // is LimitExceeded, not a backend failure.
            Err(bashkit::Error::Execution(message)) => {
                let (commands, _) = session.bash.session_counters();
                if commands >= session.config.limits.max_session_commands {
                    Err(EnvironmentError::LimitExceeded(format!(
                        "session command budget exhausted: {commands} commands used"
                    )))
                } else {
                    Err(EnvironmentError::Backend(format!(
                        "execution error: {message}"
                    )))
                }
            }
            Err(error) => Err(map_error(error, egress)),
        }
    }

    async fn read_file(
        &self,
        handle: &EnvironmentHandle,
        path: &EnvironmentPath,
    ) -> Result<FileContent, EnvironmentError> {
        let sessions = self.sessions.lock().await;
        let session = sessions.get(&handle.instance).ok_or_else(|| {
            EnvironmentError::NotFound(format!("no such environment: {}", handle.instance))
        })?;
        let scoped = scope_path(&session.config.working_dir, path)?;
        let egress = session.config.network_egress;
        let bytes = session
            .bash
            .fs()
            .read_file(&scoped)
            .await
            .map_err(|error| map_error(error, egress))?;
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
        let sessions = self.sessions.lock().await;
        let session = sessions.get(&handle.instance).ok_or_else(|| {
            EnvironmentError::NotFound(format!("no such environment: {}", handle.instance))
        })?;
        if !session.config.writable {
            return Err(EnvironmentError::Denied(
                "writes are disabled by policy for this environment".into(),
            ));
        }
        let scoped = scope_path(&session.config.working_dir, path)?;
        let egress = session.config.network_egress;
        // Ensure the parent exists: the VFS starts near-empty and scripts
        // routinely write into fresh subdirectories.
        if let Some(parent) = scoped.parent() {
            session
                .bash
                .fs()
                .mkdir(parent, true)
                .await
                .map_err(|error| map_error(error, egress))?;
        }
        session
            .bash
            .fs()
            .write_file(&scoped, &content.bytes)
            .await
            .map_err(|error| map_error(error, egress))
    }

    async fn snapshot(
        &self,
        handle: &EnvironmentHandle,
    ) -> Result<Option<EnvironmentSnapshot>, EnvironmentError> {
        let mut sessions = self.sessions.lock().await;
        let session = sessions.get_mut(&handle.instance).ok_or_else(|| {
            EnvironmentError::NotFound(format!("no such environment: {}", handle.instance))
        })?;
        let egress = session.config.network_egress;
        let bytes = session
            .bash
            .snapshot()
            .map_err(|error| map_error(error, egress))?;
        let id = SnapshotId::generate();
        session.snapshots.insert(id.clone(), bytes);
        Ok(Some(EnvironmentSnapshot {
            id,
            meta: SnapshotMeta {
                backend: BACKEND_ID.into(),
                format_version: SNAPSHOT_FORMAT_VERSION,
                env_id: handle.instance.clone(),
                counters: ResourceUsage {
                    commands_used: session.bash.session_counters().0,
                    output_bytes: session.output_bytes,
                    duration_ms: 0,
                },
                project: session.config.project.clone(),
                session: None,
            },
        }))
    }

    async fn stop(&self, handle: EnvironmentHandle) -> Result<(), EnvironmentError> {
        let mut sessions = self.sessions.lock().await;
        if sessions.remove(&handle.instance).is_none() {
            return Err(EnvironmentError::NotFound(format!(
                "no such environment: {}",
                handle.instance
            )));
        }
        info!(backend = BACKEND_ID, env = %handle.instance, "environment stopped");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_words_are_single_quoted() {
        assert_eq!(sh_quote("hi"), "'hi'");
        assert_eq!(sh_quote("a'b"), "'a'\\''b'");
        assert_eq!(sh_quote("/work dir/x"), "'/work dir/x'");
    }

    #[test]
    fn script_pins_cwd_and_exports() {
        let script = build_script("/workspace", None, &[("K".into(), "v'v".into())], "echo hi");
        assert_eq!(script, "cd '/workspace' && export K='v'\\''v' && echo hi");
    }

    #[test]
    fn script_honors_cwd_override() {
        let script = build_script("/workspace", Some("/workspace/sub"), &[], "pwd");
        assert_eq!(script, "cd '/workspace/sub' && pwd");
    }

    #[test]
    fn env_keys_reject_shell_syntax() {
        assert!(validate_env_key("FOO").is_ok());
        assert!(validate_env_key("_a1").is_ok());
        for bad in ["", "1A", "A-B", "A B", "A;rm", "A=V", "a'b"] {
            assert!(validate_env_key(bad).is_err(), "{bad}");
        }
    }
}
