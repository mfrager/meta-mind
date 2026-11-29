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

use std::sync::Arc;

use mm_agent::{EnvRetention, ModelHandle, RunId};
use mm_agent_runtime::{RunCoordinator, RunOutcome, RunSpec};
use mm_agentstream::{EventStore, EventType, NewEvent};
use mm_core::{Config, SessionId, TurnId};
use tokio_util::sync::CancellationToken;

use crate::error::AppError;
use crate::state::AppState;

/// Build the run spec for one turn from server configuration.
pub fn build_spec(
    cfg: &Config,
    session_id: &SessionId,
    turn_id: &TurnId,
    text: &str,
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
    spec.system_prompt_base = if env.default == "container" {
        "You are a careful agent operating a containerized shell environment.".into()
    } else {
        "You are a careful agent operating a virtual-shell environment.".into()
    };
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
pub async fn run_and_record(
    state: Arc<AppState>,
    spec: RunSpec,
    session_id: String,
    turn_id: String,
    cancel: CancellationToken,
) {
    state.metrics.run_started();
    state.metrics.turn_started();
    let text = spec.task.clone();
    let outcome = state.coordinator.run(spec, cancel).await;
    match outcome {
        Ok(outcome) => {
            let terminal = outcome.result.termination;
            append_trace(&state.store, &session_id, &turn_id, &outcome, &text);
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

/// Persist the normalized trace: one `run.started`, one event per tool
/// verdict, and the terminal event.
fn append_trace(
    store: &EventStore,
    session_id: &str,
    turn_id: &str,
    outcome: &RunOutcome,
    text: &str,
) {
    use mm_agent::AgentEventKind as Kind;
    let record = &outcome.record;
    let turn = Some(turn_id.to_owned());
    let append = |event_type: EventType, data: serde_json::Value| {
        if let Err(error) = store.append(NewEvent::new(
            session_id,
            turn.clone(),
            event_type,
            "agent.runtime",
            None,
            data,
        )) {
            tracing::warn!(%error, "run trace append failed");
        }
    };
    append(
        EventType::RunStarted,
        serde_json::json!({
            "runId": record.run_id,
            "loop": record.loop_id,
            "backend": record.env_backend,
            "envInstance": record.env_instance,
            "agentProfile": record.agent_profile,
            "modelProfile": record.model_profile,
            "promptRef": record.prompt_ref,
            "toolRegistry": record.tool_registry_revision,
            "text": text,
        }),
    );
    for event in &outcome.events {
        match event.kind {
            Kind::ToolCallRequested => append(
                EventType::RunToolCall,
                serde_json::json!({
                    "runId": record.run_id,
                    "toolCallId": event.tool_call_id,
                    "modelRequestId": event.model_request_id,
                    "detail": event.detail,
                }),
            ),
            Kind::ToolCallCompleted | Kind::ToolCallFailed | Kind::ToolCallDenied => append(
                EventType::RunToolResult,
                serde_json::json!({
                    "runId": record.run_id,
                    "toolCallId": event.tool_call_id,
                    "modelRequestId": event.model_request_id,
                    "detail": event.detail,
                }),
            ),
            _ => {}
        }
    }
    let terminal = record.termination.to_string();
    let summary = serde_json::json!({
        "runId": record.run_id,
        "termination": terminal,
        "usage": record.usage,
        "toolSummary": record.tool_summary,
        "artifacts": record.artifacts,
        "modelRequestIds": record.model_request_ids,
        "checks": record.checks,
        "eventCount": record.event_count,
        "durationMs": record.duration_ms,
    });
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
            append(EventType::RunCompleted, completed);
        }
        mm_agent::TerminationReason::Cancelled => {
            append(EventType::RunCancelled, summary);
        }
        _ => append(EventType::RunFailed, summary),
    }
}

/// Persist a coordinator-level failure (the run never started).
fn append_failure(store: &EventStore, session_id: &str, turn_id: &str, error: &str) {
    if let Err(append_error) = store.append(NewEvent::new(
        session_id,
        Some(turn_id.to_owned()),
        EventType::RunFailed,
        "agent.runtime",
        None,
        serde_json::json!({ "error": error }),
    )) {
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
    fn spec_build_maps_server_config() {
        let spec = build_spec(&cfg(), &SessionId::new("s"), &TurnId::new("t"), "hello").unwrap();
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
        let spec = build_spec(&container, &SessionId::new("s"), &TurnId::new("t"), "hi").unwrap();
        assert_eq!(spec.env_sel.backend, "container");
        assert!(spec.system_prompt_base.contains("containerized"));
    }

    #[test]
    fn mismatched_backings_fail_loudly() {
        // Bashkit serves memory, not mounts.
        let mut bad = cfg();
        bad.runtime_environment.filesystem = "mounted".into();
        assert!(build_spec(&bad, &SessionId::new("s"), &TurnId::new("t"), "hi").is_err());
        // Container serves mounts, not memory.
        let mut bad = cfg();
        bad.runtime_environment.default = "container".into();
        assert!(build_spec(&bad, &SessionId::new("s"), &TurnId::new("t"), "hi").is_err());
    }

    #[test]
    fn unknown_backends_profiles_and_backings_fail_loudly() {
        let mut bad = cfg();
        bad.runtime_environment.default = "vm".into();
        assert!(build_spec(&bad, &SessionId::new("s"), &TurnId::new("t"), "hi").is_err());
        let mut bad = cfg();
        bad.runtime_environment.network = "wide-open".into();
        assert!(build_spec(&bad, &SessionId::new("s"), &TurnId::new("t"), "hi").is_err());
        let mut bad = cfg();
        bad.runtime_environment.retention = "forever".into();
        assert!(build_spec(&bad, &SessionId::new("s"), &TurnId::new("t"), "hi").is_err());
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
}
