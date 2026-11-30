//! `POST /api/turns` and `DELETE /api/turns/{turn_id}`.
//!
//! The `202 Accepted + {session_id, turn_id, seq}` contract: `start` builds a
//! [`RunSpec`][mm_agent_runtime::RunSpec] from server configuration and runs
//! it through the coordinator, returning before its first event is written.
//! The turn boundary and user text travel in the background task's
//! `run.started` (normalized lifecycle only: no `turn.*` / `user.message`
//! rows). Cancellation is supervisor-driven: deleting a live turn fires the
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

    // Phase 5: the model sees the six substrate tools plus the sandbox
    // `bash` tool, with identity/topic/capability context in the prompt.
    let topic = state.graph.topic_label().ok().flatten();
    let tool_names: Vec<String> = mm_substrate::TOOL_NAMES
        .iter()
        .map(|name| (*name).to_owned())
        .collect();
    let header = mm_substrate::system_prompt_header(
        &state.cfg.being.being_name,
        &state.cfg.being.user_name,
        topic.as_deref(),
        &tool_names,
    );
    let spec = build_spec(
        &state.cfg,
        &SessionId::new(session_id.clone()),
        &TurnId::new(turn_id.clone()),
        &text,
        mm_substrate::resolved_tools(),
        Some(&header),
    )?;
    let cancel = CancellationToken::new();
    state
        .runs
        .lock()
        .await
        .insert(turn_id.clone(), cancel.clone());
    let state = Arc::clone(&state);
    tokio::spawn(run_and_record(
        state,
        spec,
        session_id.clone(),
        turn_id.clone(),
        cancel,
    ));

    Ok((
        StatusCode::ACCEPTED,
        Json(TurnAccepted {
            session_id,
            turn_id,
            seq,
        }),
    ))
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
