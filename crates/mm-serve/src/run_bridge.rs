//! The new-path bridge: `RunSpec` building and run-trace persistence.
//!
//! `POST /api/turns` in `new` mode builds a [`RunSpec`] from the server
//! configuration (never from the request body beyond the task text), runs it
//! through the [`RunCoordinator`], and persists the normalized trace as
//! `run.*` agentstream events. The live model deltas already stream via the
//! gateway's `llm.*` events; the run summary lands durably at completion.
//!
//! Config mapping (see `config/server.toml`):
//!
//! - `[agent]`: loop id + run budgets → `RunSpec` limits + `LoopSelection`.
//! - `[runtime_environment]`: backend, retention (`ephemeral` | `session` |
//!   `named:<name>`), profile, filesystem, network (`deny` |
//!   `allow:<host>,...`), command/output budgets → environment selection.
//! - Anything else (unknown backend/profile/backing, malformed retention or
//!   network) fails the turn loudly at spec build — never a silent fallback.

use std::collections::HashMap;
use std::sync::Arc;

use mm_agent::{AgentMessage, ContentBlock, EnvRetention, ModelHandle, RunId};
use mm_agent_runtime::{RunCoordinator, RunOutcome, RunSpec};
use mm_agentstream::{EventStore, EventType};
use mm_core::{Config, SessionId, TurnId};
use tokio_util::sync::CancellationToken;

use crate::error::AppError;
use crate::state::AppState;

/// Build the run spec for one turn from server configuration.
///
/// Freehand Phase 3: every turn uses the ~200-word core prompt verbatim
/// (one loop, one `bash` tool, editable `transcript.json`, reply without a
/// tool call ends the turn). `extra_tools` is the model tool set (always
/// `bash`-only; the router stays an executor behind the shell CLIs).
/// `substrate_header` is accepted and ignored: the host keeps only
/// boundaries (permissions, budgets, validation), never routing or strategy.
pub fn build_spec(
    cfg: &Config,
    session_id: &SessionId,
    turn_id: &TurnId,
    text: &str,
    extra_tools: Vec<mm_agent::ResolvedTool>,
    substrate_header: Option<&str>,
) -> Result<RunSpec, AppError> {
    let agent = &cfg.agent;
    let env = &cfg.runtime_environment;
    // Backend selection: `bashkit` (in-process virtual shell, memory
    // backing) or `container` (OS isolation, mounted workspace). Anything
    // else fails loudly — never a silent fallback.
    match env.default.as_str() {
        "bashkit" => {
            if env.filesystem != "memory" {
                return Err(AppError::BadRequest(format!(
                    "unsupported filesystem `{}`: `bashkit` serves `memory` only",
                    env.filesystem
                )));
            }
        }
        "container" => {
            if env.filesystem != "mounted" {
                return Err(AppError::BadRequest(format!(
                    "unsupported filesystem `{}`: `container` serves `mounted` only \
                     (a host workspace the container bind-mounts)",
                    env.filesystem
                )));
            }
        }
        other => {
            return Err(AppError::BadRequest(format!(
                "unsupported runtime environment `{other}`: v1 serves `bashkit` or `container`"
            )));
        }
    }
    if env.profile != "hardened" {
        return Err(AppError::BadRequest(format!(
            "unsupported profile `{}`: v1 serves `hardened` only",
            env.profile
        )));
    }
    let model = cfg.model.clone().ok_or_else(|| {
        AppError::BadRequest("no turn model: set `model` in config/server.toml".into())
    })?;

    let mut spec = RunSpec::new(
        RunId::generate(),
        session_id.clone(),
        "local",
        "default",
        text,
        agent.default_loop.clone(),
        env.default.clone(),
    );
    spec.turn_id = Some(turn_id.clone());
    spec.agent_profile = "default".into();
    // Freehand core prompt (Appendix B verbatim shape): the host decides
    // nothing about strategy. Retired `[primitive]` routing/scaffolding keys
    // (`mode`, `single_bash`, `catalog_top_m`, scheduler caps) are accepted
    // in config but have no effect here.
    let _ = (cfg.primitive.enabled, substrate_header);
    let transcript = crate::transcript::transcript_logical_path(session_id.as_str());
    spec.system_prompt_base = mm_prompt::freehand::freehand_core_prompt(
        &transcript,
        mm_prompt::freehand::DEFAULT_IMAGE_PART,
    );
    spec.extra_tools = extra_tools;
    spec.model = ModelHandle::Profile(model);
    spec.limits.max_iterations = agent.max_iterations;
    spec.limits.max_model_requests = agent.max_model_requests;
    spec.limits.max_tool_calls = agent.max_tool_calls;
    spec.limits.max_tokens_in = agent.max_tokens;
    spec.limits.wall_clock_secs = agent.timeout_seconds;
    spec.env_limits.max_commands_per_execution = env.max_commands_per_execution;
    spec.env_limits.max_session_commands = env.max_session_commands;
    spec.env_limits.max_stdout_bytes = env.max_stdout_bytes;
    spec.network = parse_network(&env.network)?;
    spec.env_sel.retention = parse_retention(&env.retention)?;
    Ok(spec)
}

/// Parse `deny` | `allow:<host>,...` into a network policy.
fn parse_network(value: &str) -> Result<mm_runtime_environment::NetworkPolicy, AppError> {
    use mm_runtime_environment::NetworkPolicy;
    if value == "deny" {
        return Ok(NetworkPolicy::deny());
    }
    if let Some(hosts) = value.strip_prefix("allow:") {
        let allowlist: Vec<String> = hosts
            .split(',')
            .map(str::trim)
            .filter(|host| !host.is_empty())
            .map(str::to_owned)
            .collect();
        if allowlist.is_empty() {
            return Err(AppError::BadRequest(
                "`allow:` needs at least one host".into(),
            ));
        }
        return Ok(NetworkPolicy {
            egress: true,
            allowlist,
        });
    }
    Err(AppError::BadRequest(format!(
        "invalid network `{value}`: expected `deny` or `allow:<host>,...`"
    )))
}

/// Parse `ephemeral` | `session` | `named:<name>` into a retention.
fn parse_retention(value: &str) -> Result<EnvRetention, AppError> {
    if value == "ephemeral" {
        return Ok(EnvRetention::Ephemeral);
    }
    if value == "session" {
        return Ok(EnvRetention::Session);
    }
    if let Some(name) = value.strip_prefix("named:") {
        if !name.trim().is_empty() {
            return Ok(EnvRetention::NamedWorkspace(name.trim().to_owned()));
        }
    }
    Err(AppError::BadRequest(format!(
        "invalid retention `{value}`: expected `ephemeral`, `session`, or `named:<name>`"
    )))
}

/// Run one spec to completion, persist its normalized trace, and update metrics.
///
/// The outcome always produces `run.*` events — including coordinator-level
/// failures, which become `run.failed` with the setup error attached.
/// `run.started` carries the user text so the transcript can render the user
/// bubble from the normalized vocabulary alone (no `turn.started`).
///
/// Ordering: `run.started` is appended before the coordinator runs so it
/// sorts first; the gateway's `llm.*` rows land during the run; tool
/// verdicts are forwarded live through the coordinator tap so each
/// `run.tool_call` / `run.tool_result` sorts between the `llm.response` that
/// requested it and whatever follows; the terminal `run.*` row lands last.
pub async fn run_and_record(
    state: Arc<AppState>,
    mut spec: RunSpec,
    session_id: String,
    turn_id: String,
    cancel: CancellationToken,
) {
    state.metrics.run_started();
    state.metrics.turn_started();
    let text = spec.task.clone();
    // History first: prior turns of this session as a grounded conversation
    // (user text plus machine-observed tool results, not just replies), so
    // every turn builds on the last. Read before
    // `run.started` is appended so the current turn can never leak into its
    // own history. A stale read only narrows the context, never fails the run.
    spec.history = load_history(&state.store, &session_id, &turn_id);
    // `run.started` opens the run trace here so the persisted order mirrors
    // the control flow: run → llm.* ⇄ tool_* → run terminal. The turn
    // boundary and user text travel in `run.started` itself (normalized
    // lifecycle only: no `turn.*` / `user.message` rows).
    append_started(&state.store, &session_id, &turn_id, &spec, &text);
    let tap = live_tool_tap(
        Arc::clone(&state.store),
        session_id.clone(),
        turn_id.clone(),
        spec.run_id.to_string(),
    );
    let outcome = state
        .coordinator
        .run_with_tap(spec, cancel, Some(tap))
        .await;
    match outcome {
        Ok(outcome) => {
            let terminal = outcome.result.termination;
            persist_transcript(&state.cfg.data_dir, &session_id, &outcome);
            append_terminal(&state.store, &session_id, &turn_id, &outcome);
            state.metrics.run_completed(terminal);
            state.metrics.turn_completed();
        }
        Err(error) => {
            tracing::error!(%error, "coordinated run failed before starting");
            append_failure(&state.store, &session_id, &turn_id, &error.to_string());
            state.metrics.run_failed();
            state.metrics.turn_failed();
        }
    }
    state.runs.lock().await.remove(&turn_id);
}

/// Phase 3 (findings 11-12): bounded, attributable tool-observation budgets.
/// History and transcript excerpts share the Phase-2 truncation rule: any
/// cut payload carries how much was cut.
pub const HISTORY_MAX_CHARS: usize = 16_000;
/// Maximum tool-result excerpt chars kept inline per observation.
pub const TOOL_EXCERPT_CHARS: usize = 2_000;
/// Maximum tool observations folded into history per prior turn (each
/// observation is one assistant tool-call plus one tool-role result).
/// Bounds one noisy turn so it cannot evict every other turn outright; the
/// whole-log bound below still applies.
pub const MAX_TOOL_OBSERVATIONS_PER_TURN: usize = 20;

/// Short content hash (12 hex chars) identifying tool arguments, so a later
/// turn can correlate a result with its call without dumping full args.
#[must_use]
pub fn args_hash(args: &serde_json::Value) -> String {
    let canonical = serde_json::to_string(args).unwrap_or_default();
    mm_core::content_hash(canonical.as_bytes())
        .chars()
        .take(12)
        .collect()
}

/// Bound `text` to `cap` chars; any cut carries how much was cut
/// (Phase-2 truncation rule: `…[cut N chars]`).
#[must_use]
pub fn truncate_marked(text: &str, cap: usize) -> String {
    let total: usize = text.chars().count();
    if total <= cap {
        return text.to_owned();
    }
    let kept: String = text.chars().take(cap).collect();
    format!("{kept}…[cut {} chars]", total - cap)
}

/// One machine-observed tool result, attributable to its turn and call.
/// This is what distinguishes "the tool returned X" from "the model said X".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroundedObservation {
    /// Owning turn.
    pub turn_id: String,
    /// Correlating tool-call id.
    pub tool_call_id: String,
    /// Tool name.
    pub tool_name: String,
    /// [`args_hash`] of the call arguments.
    pub args_hash: String,
    /// Bounded result excerpt ([`truncate_marked`]).
    pub excerpt: String,
    /// Whether the excerpt was cut.
    pub truncated: bool,
    /// Full result length in chars.
    pub total_chars: usize,
    /// Whether the tool reported failure or denial.
    pub is_error: bool,
}

/// Split a turn's transcript tail into its judged parts: the terminal reply
/// plus every tool observation in order, with call arguments hashed for
/// correlation. Any live judge or critic must read both.
#[must_use]
pub fn collect_observations(
    turn_id: &str,
    messages: &[AgentMessage],
) -> (String, Vec<GroundedObservation>) {
    let mut calls: HashMap<String, (String, serde_json::Value)> = HashMap::new();
    for message in messages {
        for (id, name, args) in message.tool_calls() {
            calls
                .entry(id.to_owned())
                .or_insert_with(|| (name.to_owned(), args.clone()));
        }
    }
    let mut observations = Vec::new();
    for message in messages {
        for block in &message.blocks {
            if let ContentBlock::ToolResult {
                tool_call_id,
                name,
                result,
                is_error,
            } = block
            {
                let raw = match result {
                    serde_json::Value::String(text) => text.clone(),
                    other => serde_json::to_string(other).unwrap_or_default(),
                };
                let total_chars: usize = raw.chars().count();
                observations.push(GroundedObservation {
                    turn_id: turn_id.to_owned(),
                    tool_call_id: tool_call_id.clone(),
                    tool_name: name.clone(),
                    args_hash: calls
                        .get(tool_call_id)
                        .map(|(_, args)| args_hash(args))
                        .unwrap_or_else(|| "unknown".into()),
                    excerpt: truncate_marked(&raw, TOOL_EXCERPT_CHARS),
                    truncated: total_chars > TOOL_EXCERPT_CHARS,
                    total_chars,
                    is_error: *is_error,
                });
            }
        }
    }
    let reply = messages
        .iter()
        .rev()
        .filter(|message| message.role == mm_agent::AgentRole::Assistant)
        .map(|message| message.text_content(false))
        .find(|text| !text.trim().is_empty())
        .unwrap_or_default();
    (reply, observations)
}

/// Live VERIFY/judge parity (§3.3): render the grounded context any live
/// judge, critic, or "did this turn establish X" check must read — the
/// reply paragraph PLUS the tool observations with identity and cut
/// markers, never the reply alone.
#[must_use]
pub fn render_grounded_context(reply: &str, observations: &[GroundedObservation]) -> String {
    let mut out = String::from("Reply:\n");
    out.push_str(reply.trim());
    out.push_str("\n\nTool observations:\n");
    if observations.is_empty() {
        out.push_str("(none)\n");
    } else {
        for observation in observations {
            out.push_str(&format!(
                "- [turn {} tool {}#{} args_sha:{}]{}: {}\n",
                observation.turn_id,
                observation.tool_name,
                observation.tool_call_id,
                observation.args_hash,
                if observation.is_error { " [error]" } else { "" },
                observation.excerpt,
            ));
        }
    }
    out
}

/// Trimmed non-empty text payload under `key`, if the tap row carries one.
fn event_text(event: &mm_agentstream::Event, key: &str) -> Option<String> {
    event
        .data
        .get(key)
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

/// Tap-row identity: the store envelope carries correlation (`toolCallId`)
/// and the loop verdict (`detail`) inside `data`, not as top-level fields.
fn tap_identity(event: &mm_agentstream::Event) -> (Option<String>, serde_json::Value) {
    let call_id = event
        .data
        .get("toolCallId")
        .and_then(|value| value.as_str())
        .map(str::to_owned);
    let detail = event
        .data
        .get("detail")
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    (call_id, detail)
}
fn tool_call_parts(detail: &serde_json::Value) -> (String, serde_json::Value) {
    let name = detail
        .get("name")
        .or_else(|| detail.get("tool"))
        .and_then(|value| value.as_str())
        .unwrap_or("unknown")
        .to_owned();
    let args = detail
        .get("args")
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    (name, args)
}

/// Machine-observed result from a `run.tool_result` tap row:
/// (tool name, model-visible output text, is_error).
fn tool_result_parts(detail: &serde_json::Value) -> (String, String, bool) {
    let name = detail
        .get("tool")
        .or_else(|| detail.get("name"))
        .and_then(|value| value.as_str())
        .unwrap_or("unknown")
        .to_owned();
    let output = detail
        .get("output")
        .and_then(|value| value.as_str())
        .map(str::to_owned)
        .unwrap_or_else(|| match detail.get("payload") {
            Some(serde_json::Value::String(text)) => text.clone(),
            Some(other) => serde_json::to_string(other).unwrap_or_default(),
            None => detail
                .get("reason")
                .and_then(|value| value.as_str())
                .map(|reason| format!("denied: {reason}"))
                .unwrap_or_default(),
        });
    let is_error = detail
        .get("is_error")
        .and_then(|value| value.as_bool())
        .unwrap_or_else(|| detail.get("ok").and_then(|value| value.as_bool()) == Some(false));
    (name, output, is_error)
}

/// Cost of one history message in chars: visible text plus tool-call args
/// and tool-result bytes (which `text_content` skips but the model still
/// receives), plus a per-message framing allowance.
fn history_message_cost(message: &AgentMessage) -> usize {
    let mut size = message.text_content(false).chars().count();
    for block in &message.blocks {
        match block {
            ContentBlock::ToolCall { arguments, .. } => {
                size += serde_json::to_string(arguments)
                    .map(|s| s.len())
                    .unwrap_or(0);
            }
            ContentBlock::ToolResult {
                result,
                name,
                tool_call_id,
                ..
            } => {
                size += match result {
                    serde_json::Value::String(text) => text.len(),
                    other => serde_json::to_string(other).map(|s| s.len()).unwrap_or(0),
                } + name.len()
                    + tool_call_id.len();
            }
            _ => {}
        }
    }
    size + 16
}

/// Prior turns of one session as a grounded conversation, oldest first.
///
/// Folds the normalized lifecycle the store already keeps: each earlier
/// turn's `run.started{text}` becomes a `user` message, each attributable
/// `run.tool_call` / `run.tool_result` pair becomes an assistant tool-call
/// plus a `tool`-role observation (tool name + args hash + bounded result
/// excerpt, §3.1), and the terminal `run.*{reply}` becomes the closing
/// `assistant` message. Tool observations keep their identity (turn, tool,
/// call id) so a later turn can tell "the tool returned X" from "the model
/// said X". The terminal reply remains the last assistant text, but it is
/// no longer the *only* record of what the turn established.
///
/// Unattributable tap rows (no tool name and no output) are skipped: they
/// carry nothing a later turn could ground on. The whole log is bounded
/// from the front so a long session cannot blow the prompt budget.
pub fn load_history(
    store: &EventStore,
    session_id: &str,
    current_turn_id: &str,
) -> Vec<AgentMessage> {
    struct TurnTrace {
        user_text: Option<String>,
        tool_messages: Vec<AgentMessage>,
        reply: Option<String>,
    }
    let events = store.events(session_id, 1, None).unwrap_or_default();
    let mut turns: Vec<(String, TurnTrace)> = Vec::new();
    let mut call_args: HashMap<(String, String), serde_json::Value> = HashMap::new();
    for event in &events {
        let turn_id = match event.turn_id.as_deref() {
            Some(turn_id) => turn_id,
            None => continue,
        };
        if turn_id == current_turn_id {
            continue;
        }
        let index = match turns.iter().position(|(id, _)| id == turn_id) {
            Some(index) => index,
            None => {
                turns.push((
                    turn_id.to_owned(),
                    TurnTrace {
                        user_text: None,
                        tool_messages: Vec::new(),
                        reply: None,
                    },
                ));
                turns.len() - 1
            }
        };
        match event.event_type {
            EventType::RunStarted if turns[index].1.user_text.is_none() => {
                turns[index].1.user_text = event_text(event, "text");
            }
            EventType::RunToolCall => {
                let (call_id_opt, detail) = tap_identity(event);
                let (name, args) = tool_call_parts(&detail);
                // A bare call id with no name and no args carries nothing a
                // later turn could ground on, so it stays out of history.
                if name == "unknown" && args.is_null() {
                    continue;
                }
                let call_id = call_id_opt.unwrap_or_default();
                if !call_id.is_empty() {
                    call_args
                        .entry((turn_id.to_owned(), call_id.clone()))
                        .or_insert(args.clone());
                }
                if turns[index].1.tool_messages.len() < MAX_TOOL_OBSERVATIONS_PER_TURN * 2 {
                    turns[index].1.tool_messages.push(AgentMessage {
                        role: mm_agent::AgentRole::Assistant,
                        blocks: vec![ContentBlock::ToolCall {
                            id: call_id,
                            name,
                            arguments: args,
                        }],
                    });
                }
            }
            EventType::RunToolResult => {
                let (call_id_opt, detail) = tap_identity(event);
                let (name, output, is_error) = tool_result_parts(&detail);
                let call_id = call_id_opt.unwrap_or_default();
                if output.is_empty() && name == "unknown" {
                    continue;
                }
                let hash = call_args
                    .get(&(turn_id.to_owned(), call_id.clone()))
                    .map(args_hash)
                    .unwrap_or_else(|| "unknown".into());
                if turns[index].1.tool_messages.len() < MAX_TOOL_OBSERVATIONS_PER_TURN * 2 {
                    turns[index].1.tool_messages.push(AgentMessage {
                        role: mm_agent::AgentRole::Tool,
                        blocks: vec![ContentBlock::ToolResult {
                            tool_call_id: call_id.clone(),
                            name: name.clone(),
                            result: serde_json::Value::String(format!(
                                "[turn {turn_id} tool {name}#{call_id} args_sha:{hash}]\n{}",
                                truncate_marked(&output, TOOL_EXCERPT_CHARS),
                            )),
                            is_error,
                        }],
                    });
                }
            }
            EventType::RunCompleted | EventType::RunFailed | EventType::RunCancelled
                if turns[index].1.reply.is_none() =>
            {
                turns[index].1.reply = event_text(event, "reply");
            }
            _ => {}
        }
    }
    let mut history = Vec::new();
    for (_, trace) in &turns {
        if let Some(user_text) = &trace.user_text {
            history.push(AgentMessage::user(user_text.clone()));
        }
        history.extend(trace.tool_messages.iter().cloned());
        if let Some(reply) = &trace.reply {
            history.push(AgentMessage::assistant_text(reply.clone()));
        }
    }
    // Bound from the front: keep the newest turns that fit.
    let mut total = 0usize;
    let mut keep_from = history.len();
    for (index, message) in history.iter().enumerate().rev() {
        let size = history_message_cost(message);
        if total + size > HISTORY_MAX_CHARS {
            break;
        }
        total += size;
        keep_from = index;
    }
    if keep_from > 0 {
        history.drain(..keep_from);
    }
    history
}

/// Append `run.started` before the run so it sorts before every `llm.*` row.
/// Only spec-known fields are available here; the terminal row carries the
/// full audit record (usage, artifacts, checks).
fn append_started(store: &EventStore, session_id: &str, turn_id: &str, spec: &RunSpec, text: &str) {
    let model_profile = spec.model.profile_name().unwrap_or("agentstream-handle");
    if let Err(error) = store.append(mm_agentstream::run_started(
        session_id,
        turn_id,
        &spec.run_id.to_string(),
        &spec.loop_sel.loop_id,
        &spec.env_sel.backend,
        &spec.agent_profile,
        model_profile,
        text,
    )) {
        tracing::warn!(%error, "run start append failed");
    }
}

/// Forward each loop tool verdict to the store live, preserving the
/// request → tool_call → tool_result → next-request interleave.
fn live_tool_tap(
    store: Arc<EventStore>,
    session_id: String,
    turn_id: String,
    run_id: String,
) -> std::sync::Arc<dyn Fn(&mm_agent::AgentEvent) + Send + Sync> {
    use mm_agent::AgentEventKind as Kind;
    std::sync::Arc::new(move |event: &mm_agent::AgentEvent| {
        let tool_call_id = event.tool_call_id.clone();
        let model_request_id = event.model_request_id.clone();
        let appended = match event.kind {
            Kind::ToolCallRequested => store.append(mm_agentstream::run_tool_call(
                session_id.clone(),
                turn_id.clone(),
                &run_id,
                tool_call_id,
                model_request_id,
                &event.detail,
            )),
            Kind::ToolCallCompleted | Kind::ToolCallFailed | Kind::ToolCallDenied => {
                store.append(mm_agentstream::run_tool_result(
                    session_id.clone(),
                    turn_id.clone(),
                    &run_id,
                    tool_call_id,
                    model_request_id,
                    &event.detail,
                ))
            }
            _ => return,
        };
        if let Err(error) = appended {
            tracing::warn!(%error, "run tool trace append failed");
        }
    })
}

/// Persist the terminal `run.*` row. `run.started` was already appended
/// before the run and tool verdicts were forwarded live, so this row sorts
/// last by construction.
fn append_terminal(store: &EventStore, session_id: &str, turn_id: &str, outcome: &RunOutcome) {
    let record = &outcome.record;
    let append = |event: mm_agentstream::NewEvent| {
        if let Err(error) = store.append(event) {
            tracing::warn!(%error, "run trace append failed");
        }
    };
    let terminal = record.termination.to_string();
    // The pre-run `run.started` carries only spec-known fields; repeat the
    // resolved audit fields here so nothing from the old started payload is
    // lost (additive: readers keep working, auditors keep env/prompt data).
    let summary = serde_json::json!({
        "runId": record.run_id,
        "loop": record.loop_id,
        "backend": record.env_backend,
        "envInstance": record.env_instance,
        "agentProfile": record.agent_profile,
        "modelProfile": record.model_profile,
        "promptRef": record.prompt_ref,
        "toolRegistry": record.tool_registry_revision,
        "termination": terminal,
        "usage": record.usage,
        "toolSummary": record.tool_summary,
        "artifacts": record.artifacts,
        "modelRequestIds": record.model_request_ids,
        "checks": record.checks,
        "eventCount": record.event_count,
        "durationMs": record.duration_ms,
    });
    // Freehand meter (Appendix B): one footer line on every terminal row.
    let texts: Vec<String> = outcome
        .result
        .messages
        .iter()
        .map(|message| message.text_content(false))
        .collect();
    let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
    let footer = crate::transcript::render_footer(
        turn_id,
        crate::transcript::estimate_context_tokens(&refs),
        u64::from(record.usage.tokens_in),
        0,
        u64::from(record.usage.tokens_out),
        record.usage.cost_micros,
        record.duration_ms as f64 / 60_000.0,
    );
    let mut summary = summary;
    summary["footer"] = serde_json::Value::String(footer);
    match record.termination {
        mm_agent::TerminationReason::Completed | mm_agent::TerminationReason::ModelStop => {
            // The user-visible reply, mirroring `turn.completed{reply}` so
            // the transcript renders without a second history read.
            let reply = outcome
                .result
                .messages
                .iter()
                .rev()
                .find_map(|message| {
                    (message.role == mm_agent::AgentRole::Assistant
                        && !message.text_content(false).is_empty())
                    .then(|| message.text_content(false))
                })
                .unwrap_or_default();
            let mut completed = summary.clone();
            completed["reply"] = serde_json::Value::String(reply);
            append(mm_agentstream::run_completed(
                session_id, turn_id, completed,
            ));
        }
        mm_agent::TerminationReason::Cancelled => {
            append(mm_agentstream::run_cancelled(session_id, turn_id, summary));
        }
        _ => append(mm_agentstream::run_failed(session_id, turn_id, summary)),
    }
}

/// One editable-transcript entry for a terminal transcript message.
///
/// Phase 3 (finding 12): beyond `{role, text, toolCalls}` the entry names
/// the tools (call id + name + args hash + bounded args excerpt) and carries
/// each tool result's excerpt with identity and cut markers — sufficient for
/// a later turn consulting the transcript file to see *what tools returned*,
/// not merely *that tools ran*. The model-editable protocol is unchanged:
/// entries stay plain JSON the model may prune and reorganize; malformed
/// edits still revert with error feedback.
#[must_use]
pub fn transcript_entry(message: &AgentMessage) -> serde_json::Value {
    let mut entry = serde_json::json!({
        "role": format!("{:?}", message.role).to_lowercase(),
        "text": message.text_content(false),
        "toolCalls": message.tool_calls().len(),
    });
    let calls: Vec<serde_json::Value> = message
        .tool_calls()
        .iter()
        .map(|(id, name, args)| {
            let args_str = serde_json::to_string(args).unwrap_or_default();
            serde_json::json!({
                "id": id,
                "name": name,
                "args_hash": args_hash(args),
                "args_excerpt": truncate_marked(&args_str, TOOL_EXCERPT_CHARS),
            })
        })
        .collect();
    if !calls.is_empty() {
        entry["tools"] = serde_json::Value::Array(calls);
    }
    let mut results = Vec::new();
    for block in &message.blocks {
        if let ContentBlock::ToolResult {
            tool_call_id,
            name,
            result,
            is_error,
        } = block
        {
            let raw = match result {
                serde_json::Value::String(text) => text.clone(),
                other => serde_json::to_string(other).unwrap_or_default(),
            };
            let total_chars: usize = raw.chars().count();
            results.push(serde_json::json!({
                "tool_call_id": tool_call_id,
                "name": name,
                "excerpt": truncate_marked(&raw, TOOL_EXCERPT_CHARS),
                "truncated": total_chars > TOOL_EXCERPT_CHARS,
                "bytes_total": total_chars,
                "is_error": is_error,
            }));
        }
    }
    if !results.is_empty() {
        if entry.get("text").and_then(|value| value.as_str()) == Some("") {
            // `text_content` skips tool results, so a tool-role message
            // would otherwise persist as empty text: the transcript would
            // show that tools ran but not what they returned (finding 12).
            let joined = results
                .iter()
                .map(|result| {
                    format!(
                        "[tool {}#{}]: {}",
                        result["name"].as_str().unwrap_or("?"),
                        result["tool_call_id"].as_str().unwrap_or("?"),
                        result["excerpt"].as_str().unwrap_or(""),
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            entry["text"] = serde_json::Value::String(joined);
        }
        entry["toolResults"] = serde_json::Value::Array(results);
    }
    entry
}

/// Persist the editable `transcript.json` snapshot (Freehand Appendix B).
/// Best-effort: filesystem failures are logged, never fail the turn.
fn persist_transcript(data_dir: &std::path::Path, session_id: &str, outcome: &RunOutcome) {
    let path = crate::transcript::transcript_path(data_dir, session_id);
    let messages: Vec<serde_json::Value> = outcome
        .result
        .messages
        .iter()
        .map(transcript_entry)
        .collect();
    if let Err(error) =
        crate::transcript::write_transcript(&path, &serde_json::Value::Array(messages))
    {
        tracing::warn!(%error, "transcript persist failed");
    }
}

/// Persist a coordinator-level failure (the run never started).
fn append_failure(store: &EventStore, session_id: &str, turn_id: &str, error: &str) {
    if let Err(append_error) =
        store.append(mm_agentstream::run_setup_failed(session_id, turn_id, error))
    {
        tracing::warn!(%append_error, "run failure append failed");
    }
}

/// Coordinator type shared by state and routes.
pub type Coordinator = RunCoordinator;

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> Config {
        let mut cfg = Config::for_data_dir("data/core");
        cfg.model = Some("test-model".into());
        cfg
    }

    #[test]
    fn prompt_is_the_freehand_core_only() {
        // Phase 3: the system prompt is the Appendix B core verbatim shape.
        // Retired routing/scaffolding keys have no effect on the prompt.
        let spec = build_spec(
            &cfg(),
            &SessionId::new("s"),
            &TurnId::new("t"),
            "hello",
            vec![],
            None,
        )
        .unwrap();
        assert!(spec.system_prompt_base.contains("Tool: bash."));
        assert!(spec
            .system_prompt_base
            .contains("reply without calling a tool"));
        assert!(spec
            .system_prompt_base
            .contains("/freehand/s/transcript.json"));
        let words = spec.system_prompt_base.split_whitespace().count();
        assert!(words <= 250, "prompt is {words} words, budget is 250");
        // No per-tool behavioral prescriptions leak into the core.
        assert!(!spec.system_prompt_base.contains("The playbook"));
        assert!(!spec.system_prompt_base.contains("shell commands"));
        assert!(!spec.system_prompt_base.contains("\"parameters\""));
        assert!(!spec.system_prompt_base.contains("additionalProperties"));
    }

    #[test]
    fn retired_primitive_keys_do_not_change_the_prompt() {
        // Host decides nothing about strategy: retired keys parse but the
        // prompt is identical with or without them.
        let plain = build_spec(
            &cfg(),
            &SessionId::new("s"),
            &TurnId::new("t"),
            "hello",
            vec![],
            None,
        )
        .unwrap();
        let mut retired = cfg();
        retired.primitive.mode = "off".into();
        retired.primitive.single_bash = false;
        retired.primitive.catalog_top_m = 99;
        retired.primitive.max_nodes = 99;
        retired.primitive.max_rounds = 99;
        let other = build_spec(
            &retired,
            &SessionId::new("s"),
            &TurnId::new("t"),
            "hello",
            vec![],
            Some("ignored header"),
        )
        .unwrap();
        assert_eq!(plain.system_prompt_base, other.system_prompt_base);
    }

    #[test]
    fn spec_build_maps_server_config() {
        let spec = build_spec(
            &cfg(),
            &SessionId::new("s"),
            &TurnId::new("t"),
            "hello",
            vec![],
            None,
        )
        .unwrap();
        assert_eq!(spec.loop_sel.loop_id, "yoagent");
        assert_eq!(spec.limits.max_iterations, 40);
        assert_eq!(spec.limits.wall_clock_secs, 900);
        assert!(matches!(spec.env_sel.retention, EnvRetention::Session));
    }

    #[test]
    fn container_selection_builds_with_mounted_workspace() {
        let mut container = cfg();
        container.runtime_environment.default = "container".into();
        container.runtime_environment.filesystem = "mounted".into();
        let spec = build_spec(
            &container,
            &SessionId::new("s"),
            &TurnId::new("t"),
            "hi",
            vec![],
            None,
        )
        .unwrap();
        assert_eq!(spec.env_sel.backend, "container");
        assert!(spec.system_prompt_base.contains("Tool: bash."));
    }

    #[test]
    fn mismatched_backings_fail_loudly() {
        // Bashkit serves memory, not mounts.
        let mut bad = cfg();
        bad.runtime_environment.filesystem = "mounted".into();
        assert!(build_spec(
            &bad,
            &SessionId::new("s"),
            &TurnId::new("t"),
            "hi",
            vec![],
            None
        )
        .is_err());
        // Container serves mounts, not memory.
        let mut bad = cfg();
        bad.runtime_environment.default = "container".into();
        assert!(build_spec(
            &bad,
            &SessionId::new("s"),
            &TurnId::new("t"),
            "hi",
            vec![],
            None
        )
        .is_err());
    }

    #[test]
    fn unknown_backends_profiles_and_backings_fail_loudly() {
        let mut bad = cfg();
        bad.runtime_environment.default = "vm".into();
        assert!(build_spec(
            &bad,
            &SessionId::new("s"),
            &TurnId::new("t"),
            "hi",
            vec![],
            None
        )
        .is_err());
        let mut bad = cfg();
        bad.runtime_environment.network = "wide-open".into();
        assert!(build_spec(
            &bad,
            &SessionId::new("s"),
            &TurnId::new("t"),
            "hi",
            vec![],
            None
        )
        .is_err());
        let mut bad = cfg();
        bad.runtime_environment.retention = "forever".into();
        assert!(build_spec(
            &bad,
            &SessionId::new("s"),
            &TurnId::new("t"),
            "hi",
            vec![],
            None
        )
        .is_err());
    }

    #[test]
    fn bash_only_spec_carries_no_substrate_tools() {
        // Phase 3: production passes no substrate schemas — the model spec
        // is `bash`-only and the prompt is the Freehand core. The header is
        // accepted and ignored (host keeps boundaries, not routing).
        let header = mm_substrate::system_prompt_header("Test Being", "Test User", None, &[]);
        let spec = build_spec(
            &cfg(),
            &SessionId::new("s"),
            &TurnId::new("t"),
            "hello",
            vec![],
            Some(&header),
        )
        .unwrap();
        assert!(spec.extra_tools.is_empty());
        assert!(spec.system_prompt_base.contains("Tool: bash."));
        assert!(!spec.system_prompt_base.contains("Test Being"));
    }

    #[test]
    fn started_tools_and_terminal_sort_in_run_order() {
        use mm_agent::{AgentEvent, AgentEventKind, RunId};
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(EventStore::new(dir.path()).unwrap());
        store.ensure_session("s", "u", None).unwrap();
        let spec = build_spec(
            &cfg(),
            &SessionId::new("s"),
            &TurnId::new("t"),
            "hello",
            vec![],
            None,
        )
        .unwrap();
        let run_id = spec.run_id.to_string();
        append_started(&store, "s", "t", &spec, "hello");
        let tap = live_tool_tap(Arc::clone(&store), "s".into(), "t".into(), run_id.clone());
        let tool_event = |kind: AgentEventKind| AgentEvent {
            run_id: RunId::new(&run_id),
            session_id: SessionId::new("s"),
            turn_id: Some(TurnId::new("t")),
            seq: 0,
            iteration: 0,
            kind,
            parent_seq: None,
            model_request_id: Some("m1".into()),
            tool_call_id: Some("tc1".into()),
            detail: serde_json::Value::Null,
        };
        tap(&tool_event(AgentEventKind::ToolCallRequested));
        tap(&tool_event(AgentEventKind::ToolCallCompleted));
        // Non-tool loop events never become store rows.
        tap(&tool_event(AgentEventKind::LoopContinued));
        append_failure(&store, "s", "t", "boom");
        let types: Vec<EventType> = store
            .events("s", 1, None)
            .unwrap()
            .iter()
            .map(|event| event.event_type)
            .collect();
        assert_eq!(
            types,
            vec![
                EventType::SessionStarted,
                EventType::RunStarted,
                EventType::RunToolCall,
                EventType::RunToolResult,
                EventType::RunFailed,
            ]
        );
    }

    #[test]
    fn history_folds_prior_turns_and_skips_the_current_one() {
        let dir = tempfile::tempdir().unwrap();
        let store = EventStore::new(dir.path()).unwrap();
        store.ensure_session("s", "u", None).unwrap();
        store
            .append(mm_agentstream::run_started(
                "s",
                "prev",
                "r-prev",
                "yoagent",
                "bashkit",
                "default",
                "m",
                "first question",
            ))
            .unwrap();
        store
            .append(mm_agentstream::run_completed(
                "s",
                "prev",
                serde_json::json!({ "reply": "first answer" }),
            ))
            .unwrap();
        // Unattributable tap rows (no tool name, no output) carry nothing
        // a later turn could ground on, so they stay out of history — but
        // attributable tool verdicts below do enter it (Phase 3).
        store
            .append(mm_agentstream::run_tool_call(
                "s".to_owned(),
                "prev".to_owned(),
                "r-prev",
                Some("tc1".into()),
                Some("m1".into()),
                &serde_json::Value::Null,
            ))
            .unwrap();
        store
            .append(mm_agentstream::run_tool_result(
                "s".to_owned(),
                "prev".to_owned(),
                "r-prev",
                Some("tc1".into()),
                Some("m1".into()),
                &serde_json::Value::Null,
            ))
            .unwrap();
        // The current turn must never leak into its own history.
        store
            .append(mm_agentstream::run_started(
                "s",
                "t",
                "r-cur",
                "yoagent",
                "bashkit",
                "default",
                "m",
                "follow-up",
            ))
            .unwrap();
        let history = load_history(&store, "s", "t");
        assert_eq!(history.len(), 2);
        assert!(matches!(history[0].role, mm_agent::AgentRole::User));
        assert_eq!(history[0].text_content(false), "first question");
        assert!(matches!(history[1].role, mm_agent::AgentRole::Assistant));
        assert_eq!(history[1].text_content(false), "first answer");
    }

    #[test]
    fn network_and_retention_grammars() {
        assert!(!parse_network("deny").unwrap().egress);
        let allow = parse_network("allow:example.com, api.example.com").unwrap();
        assert!(allow.egress);
        assert_eq!(allow.allowlist.len(), 2);
        assert!(parse_network("allow:").is_err());
        assert!(matches!(
            parse_retention("named:ws-1").unwrap(),
            EnvRetention::NamedWorkspace(_)
        ));
    }

    /// Planted observable shared by the Phase-3 replay gates: the 3-bullet
    /// timeline whose survival reply → history → next-turn prompt is the
    /// program's done-criterion.
    const BULLETS: &str = "- 1998: founded\n- 2004: launched\n- 2020: rewrote";

    fn append_grounded_turn(
        store: &EventStore,
        turn: &str,
        run: &str,
        question: &str,
        reply: &str,
    ) {
        store
            .append(mm_agentstream::run_started(
                "s", turn, run, "yoagent", "bashkit", "default", "m", question,
            ))
            .unwrap();
        store
            .append(mm_agentstream::run_tool_call(
                "s".to_owned(),
                turn.to_owned(),
                run,
                Some("tc1".into()),
                Some("m1".into()),
                &serde_json::json!({"name": "bash", "args": {"command": "produce timeline"}}),
            ))
            .unwrap();
        store
            .append(mm_agentstream::run_tool_result(
                "s".to_owned(),
                turn.to_owned(),
                run,
                Some("tc1".into()),
                Some("m1".into()),
                &serde_json::json!({"tool": "bash", "output": BULLETS, "is_error": false}),
            ))
            .unwrap();
        store
            .append(mm_agentstream::run_completed(
                "s",
                turn,
                serde_json::json!({ "reply": reply }),
            ))
            .unwrap();
    }

    fn tool_result_texts(history: &[AgentMessage]) -> Vec<String> {
        let mut out = Vec::new();
        for message in history {
            for block in &message.blocks {
                if let ContentBlock::ToolResult { result, .. } = block {
                    out.push(match result {
                        serde_json::Value::String(text) => text.clone(),
                        other => serde_json::to_string(other).unwrap_or_default(),
                    });
                }
            }
        }
        out
    }

    #[test]
    fn history_grounding() {
        // Gate `history_grounding`: two-turn replay — turn 1 runs a tool
        // returning the planted observable; turn 2's history must contain
        // the observable bytes, not just the turn-1 reply paragraph.
        let dir = tempfile::tempdir().unwrap();
        let store = EventStore::new(dir.path()).unwrap();
        store.ensure_session("s", "u", None).unwrap();
        append_grounded_turn(
            &store,
            "prev",
            "r-prev",
            "first question",
            "first answer (see tool output)",
        );
        store
            .append(mm_agentstream::run_started(
                "s",
                "t",
                "r-cur",
                "yoagent",
                "bashkit",
                "default",
                "m",
                "follow-up",
            ))
            .unwrap();
        let history = load_history(&store, "s", "t");
        // The observable survives: a tool-role message carries the bullets.
        let results = tool_result_texts(&history);
        assert!(
            results.iter().any(|text| text.contains("- 2004: launched")),
            "turn-2 history must contain the tool observable, got {results:?}"
        );
        // And it is distinguishable from the model restatement: tool role
        // for the observation, assistant role for the reply.
        let tool_roles = history
            .iter()
            .filter(|message| message.role == mm_agent::AgentRole::Tool)
            .count();
        assert_eq!(
            tool_roles, 1,
            "exactly one tool observation, got {tool_roles}"
        );
        // The terminal reply remains the last assistant text.
        let last = history.last().expect("history is non-empty");
        assert!(matches!(last.role, mm_agent::AgentRole::Assistant));
        assert_eq!(last.text_content(false), "first answer (see tool output)");
        assert_eq!(history[0].text_content(false), "first question");
    }

    #[test]
    fn transcript_grounding() {
        // Gate `transcript_grounding`: a tool turn persists tool names plus
        // result excerpts, and they round-trip through a prune-and-
        // reorganize edit without losing attribution.
        let messages = vec![
            AgentMessage {
                role: mm_agent::AgentRole::Assistant,
                blocks: vec![
                    ContentBlock::Text {
                        text: "working".into(),
                    },
                    ContentBlock::ToolCall {
                        id: "tc1".into(),
                        name: "bash".into(),
                        arguments: serde_json::json!({"command": "echo bullets"}),
                    },
                ],
            },
            AgentMessage {
                role: mm_agent::AgentRole::Tool,
                blocks: vec![ContentBlock::ToolResult {
                    tool_call_id: "tc1".into(),
                    name: "bash".into(),
                    result: serde_json::Value::String(BULLETS.into()),
                    is_error: false,
                }],
            },
            AgentMessage::assistant_text("done: timeline delivered"),
        ];
        let entries: Vec<serde_json::Value> = messages.iter().map(transcript_entry).collect();
        // Assistant call entry names the tool with an args hash.
        let tools = entries[0]["tools"].as_array().expect("tools array");
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0]["name"], "bash");
        assert_eq!(tools[0]["args_hash"].as_str().unwrap_or("").len(), 12);
        // Tool entry shows WHAT the tool returned, not just that it ran.
        assert!(
            entries[1]["text"]
                .as_str()
                .unwrap_or("")
                .contains("- 2004: launched"),
            "tool entry text must carry the excerpt"
        );
        let tool_results = entries[1]["toolResults"].as_array().expect("results array");
        assert_eq!(tool_results[0]["name"], "bash");
        assert!(tool_results[0]["excerpt"]
            .as_str()
            .unwrap_or("")
            .contains("- 2004: launched"));
        assert_eq!(tool_results[0]["truncated"], false);
        // Over-long payloads carry a cut marker (Phase-2 truncation rule).
        let long = "x".repeat(TOOL_EXCERPT_CHARS + 37);
        let long_message = AgentMessage {
            role: mm_agent::AgentRole::Tool,
            blocks: vec![ContentBlock::ToolResult {
                tool_call_id: "tc9".into(),
                name: "bash".into(),
                result: serde_json::Value::String(long),
                is_error: false,
            }],
        };
        let long_entry = transcript_entry(&long_message);
        assert_eq!(long_entry["toolResults"][0]["truncated"], true);
        assert!(
            long_entry["toolResults"][0]["excerpt"]
                .as_str()
                .unwrap_or("")
                .ends_with("…[cut 37 chars]"),
            "cut payload must say how much was cut"
        );
        // Round-trip: persist, reload, prune-and-reorganize — attribution
        // on the surviving entries is intact.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("transcript.json");
        crate::transcript::write_transcript(&path, &serde_json::Value::Array(entries)).unwrap();
        let adopted = crate::transcript::adopt_transcript(&path, &serde_json::json!([])).unwrap();
        let mut kept = adopted.as_array().expect("array").clone();
        // Model prunes the first entry and reorders the rest.
        kept.remove(0);
        kept.reverse();
        crate::transcript::write_transcript(&path, &serde_json::Value::Array(kept)).unwrap();
        let reloaded = crate::transcript::adopt_transcript(&path, &serde_json::json!([])).unwrap();
        let reloaded = reloaded.as_array().expect("array");
        assert_eq!(reloaded.len(), 2);
        let tool_entry = reloaded
            .iter()
            .find(|entry| entry.get("toolResults").is_some())
            .expect("tool entry survives the edit");
        assert_eq!(tool_entry["toolResults"][0]["name"], "bash");
        assert!(tool_entry["toolResults"][0]["excerpt"]
            .as_str()
            .unwrap_or("")
            .contains("- 2004: launched"));
    }

    #[test]
    fn live_seq15_analog() {
        // Gate `live_seq15_analog`: a split artifact (summary paragraph +
        // tool-result bullets) fed to the live judge path must judge both —
        // the reply alone would repeat the seq-15/16 false fail.
        let reply = "The timeline is complete.";
        let messages = vec![
            AgentMessage {
                role: mm_agent::AgentRole::Assistant,
                blocks: vec![ContentBlock::ToolCall {
                    id: "tc1".into(),
                    name: "bash".into(),
                    arguments: serde_json::json!({"command": "produce timeline"}),
                }],
            },
            AgentMessage {
                role: mm_agent::AgentRole::Tool,
                blocks: vec![ContentBlock::ToolResult {
                    tool_call_id: "tc1".into(),
                    name: "bash".into(),
                    result: serde_json::Value::String(BULLETS.into()),
                    is_error: false,
                }],
            },
            AgentMessage::assistant_text(reply),
        ];
        let (judged_reply, observations) = collect_observations("prev", &messages);
        assert_eq!(judged_reply, reply);
        assert_eq!(observations.len(), 1);
        let context = render_grounded_context(&judged_reply, &observations);
        assert!(
            context.contains(reply),
            "judge context must contain the reply paragraph"
        );
        for bullet in ["- 1998: founded", "- 2004: launched", "- 2020: rewrote"] {
            assert!(
                context.contains(bullet),
                "judge context must contain the tool bullet `{bullet}`"
            );
        }
        // The failure mode this closes: judging the reply paragraph alone
        // hides every bullet.
        let reply_only = format!("Reply:\n{reply}");
        assert!(
            !reply_only.contains("- 2004: launched"),
            "reply-only judging is the seq-15 shape and must stay insufficient"
        );
    }

    #[test]
    fn skew_guards() {
        // Gates `skew_guards`: the seq-12/13/15/16/24 log shapes replayed
        // against `run_bridge` must not reproduce.
        let dir = tempfile::tempdir().unwrap();
        let store = EventStore::new(dir.path()).unwrap();
        store.ensure_session("s", "u", None).unwrap();
        // Two prior turns, each with its own attributable tool result
        // (seq-24 pattern: a delayed delivery must not become another
        // turn's "own inbound context").
        for (turn, run, output) in [("a", "r-a", "ALPHA-1"), ("b", "r-b", "BETA-2")] {
            store
                .append(mm_agentstream::run_started(
                    "s", turn, run, "yoagent", "bashkit", "default", "m", "q",
                ))
                .unwrap();
            store
                .append(mm_agentstream::run_tool_call(
                    "s".to_owned(),
                    turn.to_owned(),
                    run,
                    Some("tc1".into()),
                    Some("m1".into()),
                    &serde_json::json!({"name": "bash", "args": {"command": output}}),
                ))
                .unwrap();
            store
                .append(mm_agentstream::run_tool_result(
                    "s".to_owned(),
                    turn.to_owned(),
                    run,
                    Some("tc1".into()),
                    Some("m1".into()),
                    &serde_json::json!({"tool": "bash", "output": output, "is_error": false}),
                ))
                .unwrap();
            store
                .append(mm_agentstream::run_completed(
                    "s",
                    turn,
                    serde_json::json!({ "reply": "done" }),
                ))
                .unwrap();
        }
        let history = load_history(&store, "s", "t");
        // No silent drops: every attributable result survives.
        let results = tool_result_texts(&history);
        assert_eq!(
            results.len(),
            2,
            "both observations survive, got {results:?}"
        );
        // Turn-scoped identity: each observation is attributed to its own
        // turn, so nothing surfaces as another turn's inbound context.
        assert!(
            results[0].contains("[turn a tool bash#tc1"),
            "got {}",
            results[0]
        );
        assert!(results[0].contains("ALPHA-1"));
        assert!(
            results[1].contains("[turn b tool bash#tc1"),
            "got {}",
            results[1]
        );
        assert!(results[1].contains("BETA-2"));
        // Same tool, different turns stay distinguishable (identity-strip).
        assert_ne!(results[0], results[1]);
        // Turn order is preserved with no skipped values: user, tools,
        // reply per turn, oldest first (attempt-skip / revision-rewrite).
        let roles: Vec<String> = history
            .iter()
            .map(|message| format!("{:?}", message.role).to_lowercase())
            .collect();
        assert_eq!(
            roles,
            vec![
                "user",
                "assistant",
                "tool",
                "assistant",
                "user",
                "assistant",
                "tool",
                "assistant"
            ],
            "turn order must be preserved verbatim, got {roles:?}"
        );
        assert_eq!(history.last().unwrap().text_content(false), "done");
        // Live-surface parity (Item-13 skew, live terms): the core prompt
        // the composer sees says tool results enter the context, and the
        // playbook fragment describes outputs — the executor produces both.
        assert!(
            mm_prompt::freehand::FREEHAND_PROMPT.contains("appends their results"),
            "core prompt must describe tool results entering context"
        );
        assert!(
            crate::primitive_catalog::playbook_fragment().contains("outputs"),
            "playbook fragment must describe entry outputs"
        );
    }

    #[test]
    fn args_hash_is_stable_and_short() {
        let args = serde_json::json!({"command": "ls", "cwd": "/tmp"});
        let first = args_hash(&args);
        assert_eq!(first.len(), 12);
        assert_eq!(args_hash(&args), first);
        assert_ne!(args_hash(&serde_json::json!({"command": "pwd"})), first);
    }
}
