//! `POST /api/turns` and `DELETE /api/turns/{turn_id}`.
//!
//! The `202 Accepted + {session_id, turn_id, seq}` contract: `start` returns
//! before the turn's first event is written. The turn boundary and user text
//! travel in `turn.started` (emitted by the background task before the run),
//! then the run trace follows (`run.started` → `llm.*` → terminal
//! `run.*`). Cancellation is supervisor-driven: deleting a live turn fires the
//! run token, which the loop and environment observe at their next boundary.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use mm_core::{SessionId, TurnId};
use tokio_util::sync::CancellationToken;

use crate::dto::{StartTurnRequest, TurnAccepted};
use crate::error::AppError;
use crate::run_bridge::{build_spec, run_and_record};
use crate::state::AppState;

/// Start one run and return before its first event is written.
pub async fn start(
    State(state): State<Arc<AppState>>,
    Json(body): Json<StartTurnRequest>,
) -> Result<(StatusCode, Json<TurnAccepted>), AppError> {
    let text = body.text.trim().to_owned();
    if text.is_empty() {
        return Err(AppError::BadRequest("text must not be empty".into()));
    }
    if text.chars().count() > 32_000 {
        return Err(AppError::BadRequest(
            "text is longer than 32000 characters".into(),
        ));
    }
    let session_id = body
        .session_id
        .filter(|id| !id.trim().is_empty())
        .unwrap_or_else(|| SessionId::generate().to_string());
    let user_id = body.user_id.unwrap_or_else(|| "operator".into());
    state.store.ensure_session(&session_id, &user_id, None)?;
    let turn_id = TurnId::generate().to_string();
    let seq = state.store.last_seq(&session_id)?.saturating_add(1);
    // Phase 1 cutover: prod turns resolve loop + backend through registry
    // faces only. Loud fail here keeps a bad face set out of the run.
    let (loop_id, backend) = state.turn_faces().map_err(|error| {
        AppError::Internal(format!("turn faces missing: {error}"))
    })?;
    let bindings = state.active_bindings().await.bindings;

    // Phase 2 cutover: every turn is the regular loop. The model spec is
    // `bash`-only; multi-step work is model-side composition
    // (`playbook consult` → `playbook inspect` → `bash …`). The `mode`
    // field is accepted and ignored so old clients keep their 202.
    let cancel = CancellationToken::new();
    state
        .runs
        .lock()
        .await
        .insert(turn_id.clone(), cancel.clone());
    // The background task appends the turn boundary first so `turn.started`
    // sorts before the run, then runs the loop.
    tracing::debug!(turn_id = %turn_id, loop_id = %loop_id, backend = %backend, "plugin-face turn");
    // The 202 returns immediately; the transcript renders the user bubble first.
    {
        let state = Arc::clone(&state);
        tokio::spawn(dispatch_background(
            state,
            text,
            session_id.clone(),
            turn_id.clone(),
            cancel,
        ));
    }
    Ok((
        StatusCode::ACCEPTED,
        Json(TurnAccepted {
            session_id,
            turn_id,
            seq,
            active_bindings: bindings,
        }),
    ))
}

/// Background turn: turn boundary first, then the regular loop. Keeps the
/// request path non-blocking and the log ordered (`turn.started` →
/// `run.started` → …).
async fn dispatch_background(
    state: Arc<AppState>,
    text: String,
    session_id: String,
    turn_id: String,
    cancel: CancellationToken,
) {
    if cancel.is_cancelled() {
        state.runs.lock().await.remove(&turn_id);
        return;
    }
    // Turn boundary before any model call so new sessions open with user
    // text, never with a bare tool pass.
    if let Err(error) = state.store.append(mm_agentstream::turn_started(
        session_id.as_str(),
        turn_id.as_str(),
        text.as_str(),
    )) {
        tracing::warn!(%error, turn_id = %turn_id, "turn.started append failed");
    }
    dispatch_direct(state, text, session_id, turn_id, cancel).await;
}

/// Tools for the regular loop: Phase 2 bash-only cutover — the model spec
/// carries no substrate schemas. The router/registry stay as executors
/// behind the `being` / `playbook` shell CLIs inside `bash`.
fn playbook_tools(_cfg: &mm_core::Config) -> Vec<mm_agent::ResolvedTool> {
    Vec::new()
}

/// Build the regular-loop spec from server configuration.
fn direct_spec(
    state: &AppState,
    text: &str,
    session_id: &str,
    turn_id: &str,
) -> Result<mm_agent_runtime::RunSpec, AppError> {
    // Freehand Phase 3: the prompt is the core only. The model reaches
    // everything through the `bash` tool; the host keeps boundaries.
    build_spec(
        &state.cfg,
        &SessionId::new(session_id.to_owned()),
        &TurnId::new(turn_id.to_owned()),
        text,
        playbook_tools(&state.cfg),
        None,
    )
}

/// Phase 3: the executed spec takes loop + backend from registry faces.
/// Faces win over config: a bad face set fails loud before the run.
fn registry_spec(
    state: &AppState,
    text: &str,
    session_id: &str,
    turn_id: &str,
) -> Result<mm_agent_runtime::RunSpec, AppError> {
    let mut direct = direct_spec(state, text, session_id, turn_id)?;
    let (loop_id, backend) = state.turn_faces().map_err(|error| {
        AppError::Internal(format!("turn faces missing: {error}"))
    })?;
    direct.loop_sel.loop_id = loop_id;
    direct.env_sel.backend = backend;
    Ok(direct)
}

/// Background branch: already past the 202, so build + spawn.
async fn dispatch_direct(
    state: Arc<AppState>,
    text: String,
    session_id: String,
    turn_id: String,
    cancel: CancellationToken,
) {
    match registry_spec(&state, &text, &session_id, &turn_id) {
        Ok(spec) => {
            run_and_record(state, spec, session_id, turn_id, cancel).await;
        }
        Err(error) => {
            tracing::error!(%error, "direct spec build failed in background");
            let _ = state.store.append(mm_agentstream::run_setup_failed(
                session_id.as_str(),
                turn_id.as_str(),
                &error.to_string(),
            ));
            state.metrics.run_failed();
            state.metrics.turn_failed();
            state.runs.lock().await.remove(&turn_id);
        }
    }
}

/// Cancel a live coordinated run: `DELETE /api/turns/{turn_id}`.
///
/// Fires the run token; the loop and environment unwind cooperatively and
/// the trace records the cancellation. Unknown or already-finished turns
/// are `404`.
pub async fn cancel(
    State(state): State<Arc<AppState>>,
    Path(turn_id): Path<String>,
) -> Result<StatusCode, AppError> {
    let token = state.runs.lock().await.remove(&turn_id);
    match token {
        Some(token) => {
            token.cancel();
            Ok(StatusCode::ACCEPTED)
        }
        None => Err(AppError::NotFound(format!(
            "no live run for turn {turn_id}"
        ))),
    }
}
