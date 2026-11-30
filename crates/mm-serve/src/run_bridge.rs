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
use mm_agentstream::{EventStore, EventType};
use mm_core::{Config, SessionId, TurnId};
use tokio_util::sync::CancellationToken;

use crate::error::AppError;
use crate::state::AppState;

/// Build the run spec for one turn from server configuration.
///
/// `substrate_header` (identity/user/topic/capability summary plus the
/// topic-refresh rule) is prepended to the system prompt; `extra_tools` is
/// the six frozen substrate tools. Both are computed by the caller from live
/// state (graph topic, registry capabilities) so this builder stays pure.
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
    let base = if env.default == "container" {
        "You are a careful agent operating a containerized shell environment."
    } else {
        "You are a careful agent operating a virtual-shell environment."
    };
    spec.system_prompt_base = match substrate_header {
        Some(header) => format!("{header}\n\n{base}"),
        None => base.to_owned(),
    };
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
    // History first: prior turns of this session as a normal user/assistant
    // conversation, so every turn builds on the last. Read before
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

/// Prior turns of one session as a normal conversation, oldest first.
///
/// Folds the normalized lifecycle the store already keeps: each earlier
/// turn's `run.started{text}` becomes a `user` message and its
/// `run.completed{reply}` the matching `assistant` message. The current
/// turn is excluded, empty texts are skipped, and the whole log is bounded
/// so a long session cannot blow the prompt budget.
fn load_history(
    store: &EventStore,
    session_id: &str,
    current_turn_id: &str,
) -> Vec<mm_agent::AgentMessage> {
    const MAX_CHARS: usize = 16_000;
    let events = store.events(session_id, 1, None).unwrap_or_default();
    let mut history = Vec::new();
    for event in &events {
        if event.turn_id.as_deref() == Some(current_turn_id) {
            continue;
        }
        match event.event_type {
            EventType::RunStarted => {
                if let Some(text) = event.data.get("text").and_then(|value| value.as_str()) {
                    let text = text.trim();
                    if !text.is_empty() {
                        history.push(mm_agent::AgentMessage::user(text.to_owned()));
                    }
                }
            }
            EventType::RunCompleted | EventType::RunFailed | EventType::RunCancelled => {
                // Terminal reply only (the final assistant message). Tool
                // verdicts (`run.tool_*`) and model deltas (`llm.*`) are
                // intermediate requests inside the turn and never enter the
                // next turn's history — only each turn's start (user task)
                // and end (final reply) accumulate.
                if let Some(reply) = event.data.get("reply").and_then(|value| value.as_str()) {
                    let reply = reply.trim();
                    if !reply.is_empty() {
                        history.push(mm_agent::AgentMessage::assistant_text(reply.to_owned()));
                    }
                }
            }
            _ => {}
        }
    }
    // Bound from the front: keep the newest turns that fit.
    let mut total = 0usize;
    let mut keep_from = history.len();
    for (index, message) in history.iter().enumerate().rev() {
        let size = message.text_content(false).chars().count() + 16;
        if total + size > MAX_CHARS {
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
        assert!(spec.system_prompt_base.contains("containerized"));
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
    fn substrate_tools_and_header_flow_into_the_spec() {
        let header = mm_substrate::system_prompt_header(
            "Test Being",
            "Test User",
            None,
            &["context".to_owned()],
        );
        let tools = mm_substrate::resolved_tools();
        assert_eq!(tools.len(), 6);
        let spec = build_spec(
            &cfg(),
            &SessionId::new("s"),
            &TurnId::new("t"),
            "hello",
            tools,
            Some(&header),
        )
        .unwrap();
        assert_eq!(spec.extra_tools.len(), 6);
        assert!(spec.system_prompt_base.contains("Test Being"));
        assert!(spec.system_prompt_base.contains("<None>"));
        assert!(spec.system_prompt_base.contains("call `topic.refresh`"));
        assert!(spec.system_prompt_base.contains("virtual-shell"));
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
        // Intermediate requests inside the turn (tool verdicts, model
        // deltas) must never leak into the next turn's history.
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
}
