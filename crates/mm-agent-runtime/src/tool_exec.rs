//! Tool execution: validate, authorize, dispatch, bound, spill.
//!
//! [`CoordinatorToolExecutor`] is the [`ToolExecutor`] the loops call. It
//! owns exactly one run's tool dispatch:
//!
//! 1. **Validate** arguments against the frozen tool shape (mirrors the
//!    `bash` schema's required/type/closedness rules; the backend
//!    re-validates authoritatively, so this mirror can only reject, never
//!    admit).
//! 2. **Authorize** via the injected [`PolicyGate`]. `RequireApproval`
//!    becomes a structured denial in v1 — the loop must not busy-wait for an
//!    approver that does not exist.
//! 3. **Dispatch** to the environment manager with the run idempotency key.
//!    Replays of the same key return the cached result without a second
//!    effect.
//! 4. **Bound** the inline result: streams past `max_inline_bytes` spill to
//!    the [`ArtifactStore`][mm_agent::ArtifactStore], keeping exact totals in the payload.
//!
//! Error taxonomy: cancellation propagates as `Err(Cancelled)` so loops
//! stop; a session-exhausted environment ends the run as
//! `Err(BudgetExhausted)` because no further call can succeed; unknown
//! tools and per-call failures (denials, limits on other axes, backend
//! errors) are model-visible `ok: false` results so the run can adapt.
//! Structural losses (the environment vanished mid-run) are `Err(Tool)`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use mm_agent::{AgentLoopError, PolicyDecision, PolicyGate, ToolCall, ToolExecutor, ToolResult};
use mm_runtime_environment::{EnvironmentHandle, EnvironmentManager};
use tokio_util::sync::CancellationToken;

/// Maximum accepted command size in bytes (mirrors the backend gate).
const MAX_COMMAND_BYTES: usize = 256 * 1024;

/// Maximum per-call timeout in milliseconds (Freehand Appendix B: the model
/// sets 1-86400 s per command; the outer wall-clock stays the only host kill).
const MAX_TIMEOUT_MS: u64 = 86_400_000;

/// The run-scoped tool executor.
///
/// `bash` dispatches to the environment manager; the `being` / `playbook`
/// shell CLIs inside `bash` dispatch to the substrate router when one is
/// attached (Phase 2 bash-only cutover). Substrate calls carry the run's
/// session/turn/run ids so the router can journal `internal.action`.
pub struct CoordinatorToolExecutor {
    manager: Arc<dyn EnvironmentManager>,
    handle: EnvironmentHandle,
    policy: Arc<dyn PolicyGate>,
    artifacts: Arc<dyn mm_agent::ArtifactStore>,
    max_inline_bytes: usize,
    completed: Mutex<HashMap<String, ToolResult>>,
    substrate: Option<Arc<mm_substrate::ToolRouter>>,
    sub_session: String,
    sub_turn: Option<String>,
    sub_run: String,
}

impl CoordinatorToolExecutor {
    /// Attach the substrate router for this run's session/turn/run.
    pub fn with_substrate(
        mut self,
        router: Arc<mm_substrate::ToolRouter>,
        session_id: &str,
        turn_id: Option<&str>,
        run_id: &str,
    ) -> Self {
        self.substrate = Some(router);
        self.sub_session = session_id.to_owned();
        self.sub_turn = turn_id.map(str::to_owned);
        self.sub_run = run_id.to_owned();
        self
    }

    /// Dispatch through `manager` against `handle`, spilling past
    /// `max_inline_bytes` to `artifacts`.
    pub fn new(
        manager: Arc<dyn EnvironmentManager>,
        handle: EnvironmentHandle,
        policy: Arc<dyn PolicyGate>,
        artifacts: Arc<dyn mm_agent::ArtifactStore>,
        max_inline_bytes: usize,
    ) -> Self {
        Self {
            manager,
            handle,
            policy,
            artifacts,
            max_inline_bytes,
            completed: Mutex::new(HashMap::new()),
            substrate: None,
            sub_session: String::new(),
            sub_turn: None,
            sub_run: String::new(),
        }
    }

    /// How many distinct idempotency keys completed (test hook).
    #[cfg(test)]
    pub fn completed_keys(&self) -> usize {
        self.completed
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .len()
    }
}

impl std::fmt::Debug for CoordinatorToolExecutor {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CoordinatorToolExecutor")
            .field("handle", &self.handle.instance)
            .field("max_inline_bytes", &self.max_inline_bytes)
            .finish_non_exhaustive()
    }
}

/// Validated `bash` arguments (mirrors the frozen schema, backend decides).
struct BashArgs {
    command: String,
    cwd: Option<String>,
    timeout_ms: Option<u64>,
}

/// Reject malformed arguments before anything else runs.
fn parse_bash_args(value: &serde_json::Value) -> Result<BashArgs, String> {
    let object = value
        .as_object()
        .ok_or_else(|| "bash arguments must be an object".to_owned())?;
    for key in object.keys() {
        if !matches!(key.as_str(), "command" | "cwd" | "timeout_ms" | "timeout_s") {
            return Err(format!("unexpected bash argument: `{key}`"));
        }
    }
    let command = object
        .get("command")
        .and_then(|value| value.as_str())
        .ok_or_else(|| "bash `command` is required and must be a string".to_owned())?;
    if command.trim().is_empty() {
        return Err("bash `command` must not be empty".to_owned());
    }
    if command.len() > MAX_COMMAND_BYTES {
        return Err(format!("bash `command` exceeds {MAX_COMMAND_BYTES} bytes"));
    }
    let cwd = object
        .get("cwd")
        .map(|value| {
            value
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| "bash `cwd` must be a string".to_owned())
        })
        .transpose()?
        .filter(|cwd| !cwd.is_empty());
    let timeout_s = object
        .get("timeout_s")
        .map(|value| {
            value
                .as_u64()
                .filter(|secs| (1..=86_400).contains(secs))
                .ok_or_else(|| "bash `timeout_s` must be an integer in 1..=86400".to_owned())
        })
        .transpose()?;
    let legacy_ms = object
        .get("timeout_ms")
        .map(|value| {
            value
                .as_u64()
                .filter(|ms| (1..=MAX_TIMEOUT_MS).contains(ms))
                .ok_or_else(|| {
                    format!("bash `timeout_ms` must be an integer in 1..={MAX_TIMEOUT_MS}")
                })
        })
        .transpose()?;
    let timeout_ms = timeout_s
        .and_then(|secs| secs.checked_mul(1_000))
        .or(legacy_ms);
    Ok(BashArgs {
        command: command.to_owned(),
        cwd,
        timeout_ms,
    })
}

fn denied(tool_call_id: &str, error: String) -> ToolResult {
    ToolResult {
        tool_call_id: tool_call_id.to_owned(),
        ok: false,
        payload: serde_json::json!({
            "stdout": "",
            "stderr": "",
            "exit_status": 0,
            "denied": true,
        }),
        error: Some(error),
        log: None,
    }
}

#[async_trait::async_trait]
impl ToolExecutor for CoordinatorToolExecutor {
    async fn execute(
        &self,
        call: ToolCall,
        cancel: CancellationToken,
    ) -> Result<ToolResult, AgentLoopError> {
        if cancel.is_cancelled() {
            return Err(AgentLoopError::Cancelled);
        }
        // Idempotency: a replayed key returns the completed result without a
        // second effect. The cache holds terminal results only; errors that
        // never dispatched are retryable.
        if let Some(cached) = self
            .completed
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(&call.idempotency_key)
            .cloned()
        {
            return Ok(cached);
        }
        // Phase 2 cutover: the model spec is `bash`-only. Direct substrate
        // tool calls are no longer a model surface: the router/registry
        // stay as executors behind the `being` / `playbook` shell CLIs
        // below, never as tools. A direct substrate call is a typed
        // refusal so the model learns the shell spelling.
        if mm_substrate::is_substrate_tool(&call.name) {
            return Ok(ToolResult {
                tool_call_id: call.id.clone(),
                ok: false,
                payload: serde_json::json!({"tool": call.name}),
                error: Some(format!(
                    "substrate tool `{}` retired: use the `bash` shell CLIs (being …, playbook …)",
                    call.name
                )),
                log: None,
            });
        }
        if call.name != "bash" {
            return Ok(ToolResult {
                tool_call_id: call.id.clone(),
                ok: false,
                payload: serde_json::json!({"tool": call.name}),
                error: Some(format!("unknown tool `{}`", call.name)),
                log: None,
            });
        }
        let args = match parse_bash_args(&call.arguments) {
            Ok(args) => args,
            Err(error) => {
                return Ok(ToolResult {
                    tool_call_id: call.id.clone(),
                    ok: false,
                    payload: serde_json::json!({"tool": call.name}),
                    error: Some(error),
                    log: None,
                });
            }
        };
        // Single-`bash` collapse (Phase 2 cutover): `being …` / `playbook …` /
        // `harness …` spellings route to the same substrate backends through
        // the attached router — one tool reaching everything. Anything
        // else falls through to the shell.
        match mm_substrate::shell_cli::parse_command(&args.command) {
            Some(Ok(mm_substrate::shell_cli::ShellCommand::HarnessStatus)) => {
                return Ok(ToolResult {
                    tool_call_id: call.id.clone(),
                    ok: true,
                    payload: mm_substrate::shell_cli::harness_status(),
                    error: None,
                    log: None,
                });
            }
            Some(Ok(mm_substrate::shell_cli::ShellCommand::Substrate { tool, args })) => {
                match self.policy.decide(&tool, &args).await? {
                    PolicyDecision::Allow => {}
                    PolicyDecision::Deny { reason } => {
                        return Ok(denied(&call.id, reason));
                    }
                    PolicyDecision::RequireApproval { reason } => {
                        return Ok(denied(
                            &call.id,
                            format!("requires approval (no approver in v1): {reason}"),
                        ));
                    }
                }
                let Some(router) = self.substrate.clone() else {
                    return Ok(ToolResult {
                        tool_call_id: call.id.clone(),
                        ok: false,
                        payload: serde_json::json!({"tool": tool}),
                        error: Some(format!(
                            "shell CLI `{tool}` unavailable: no router attached"
                        )),
                        log: None,
                    });
                };
                let ctx = mm_substrate::CallCtx {
                    session_id: self.sub_session.clone(),
                    turn_id: self.sub_turn.clone(),
                    run_id: self.sub_run.clone(),
                    tool_call_id: call.id.clone(),
                    role: mm_substrate::Role::Llm,
                };
                let result = router.execute(&tool, &args, &ctx).await;
                self.completed
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .insert(call.idempotency_key.clone(), result.clone());
                return Ok(result);
            }
            Some(Err(error)) => {
                return Ok(ToolResult {
                    tool_call_id: call.id.clone(),
                    ok: false,
                    payload: serde_json::json!({"tool": "bash"}),
                    error: Some(error),
                    log: None,
                });
            }
            None => {}
        }
        match self.policy.decide(&call.name, &call.arguments).await? {
            PolicyDecision::Allow => {}
            PolicyDecision::Deny { reason } => return Ok(denied(&call.id, reason)),
            PolicyDecision::RequireApproval { reason } => {
                return Ok(denied(
                    &call.id,
                    format!("requires approval (no approver in v1): {reason}"),
                ));
            }
        }

        let request = mm_runtime_environment::ExecutionRequest {
            command: args.command,
            cwd: args.cwd,
            env_delta: HashMap::new(),
            stdin: None,
            timeout_ms: args.timeout_ms,
            output_limit_bytes: None,
            idempotency_key: call.idempotency_key.clone(),
        };
        let outcome = match self.manager.execute(&self.handle, request, cancel).await {
            Ok(execution) if execution.cancelled => Err(AgentLoopError::Cancelled),
            Ok(execution) => Ok(execution),
            Err(mm_runtime_environment::EnvironmentError::Cancelled) => {
                Err(AgentLoopError::Cancelled)
            }
            Err(mm_runtime_environment::EnvironmentError::LimitExceeded(message)) => {
                // The session is spent: no further call can succeed, so end
                // the run instead of burning model budget on doomed retries.
                // (Checked before the NotFound arm: exhaustion is a budget
                // outcome, not a structural loss.)
                let _ = message;
                Err(AgentLoopError::BudgetExhausted(
                    "environment session budget exhausted".into(),
                ))
            }
            Err(
                mm_runtime_environment::EnvironmentError::NotFound(message)
                | mm_runtime_environment::EnvironmentError::Conflict(message),
            ) => Err(AgentLoopError::Tool(format!(
                "environment unavailable mid-run: {message}"
            ))),
            Err(error) => {
                let completed = ToolResult {
                    tool_call_id: call.id.clone(),
                    ok: false,
                    payload: serde_json::json!({
                        "stdout": "",
                        "stderr": "",
                        "exit_status": 0,
                    }),
                    error: Some(error.to_string()),
                    log: None,
                };
                self.completed
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .insert(call.idempotency_key.clone(), completed.clone());
                return Ok(completed);
            }
        }?;
        let mut execution = outcome;

        // Artifact spillover: keep the inline result bounded, the totals
        // exact, and the bytes fetchable.
        let mut spilled = Vec::new();
        if execution.stdout.len() > self.max_inline_bytes {
            let overflow = execution.stdout.split_off(self.max_inline_bytes);
            let reference = self
                .artifacts
                .put(overflow.into_bytes(), "text/plain")
                .await
                .map_err(|error| AgentLoopError::Tool(error.to_string()))?;
            spilled.push(serde_json::json!({
                "stream": "stdout",
                "id": reference.id,
                "media_type": reference.media_type,
                "size_bytes": reference.size_bytes,
            }));
        }
        if execution.stderr.len() > self.max_inline_bytes {
            let overflow = execution.stderr.split_off(self.max_inline_bytes);
            let reference = self
                .artifacts
                .put(overflow.into_bytes(), "text/plain")
                .await
                .map_err(|error| AgentLoopError::Tool(error.to_string()))?;
            spilled.push(serde_json::json!({
                "stream": "stderr",
                "id": reference.id,
                "media_type": reference.media_type,
                "size_bytes": reference.size_bytes,
            }));
        }

        let ok = execution.exit_status == 0;
        let error = if ok {
            None
        } else if execution.stderr.is_empty() {
            Some(format!("exit status {}", execution.exit_status))
        } else {
            Some(execution.stderr.clone())
        };
        // Inline lengths are measured after spilling; totals come from the
        // environment's exact accounting, so the coordinator downstream
        // knows precisely what was kept vs produced.
        let bytes_kept_inline = execution.stdout.len() + execution.stderr.len();
        let completed = ToolResult {
            tool_call_id: call.id.clone(),
            ok,
            payload: serde_json::json!({
                "stdout": execution.stdout,
                "stderr": execution.stderr,
                "exit_status": execution.exit_status,
                "truncated": {
                    "truncated": execution.truncated.truncated || !spilled.is_empty(),
                    "bytes_kept": bytes_kept_inline,
                    "bytes_total": execution.truncated.bytes_total,
                },
                "duration_ms": execution.resource_usage.duration_ms,
                "exec_meta": {
                    "tool": "bash",
                    "cancelled": execution.cancelled,
                    "spilled": spilled,
                },
            }),
            error,
            log: None,
        };
        self.completed
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(call.idempotency_key.clone(), completed.clone());
        Ok(completed)
    }
}
