//! Canonical Talk protocol endpoint and cancellation by request ID.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::convert::Infallible;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures::stream::{unfold, Stream};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use talk_pack::{AgentTurnInput, PromptMessage as PackPromptMessage, TurnEvent};
use talk_protocol::error::{
    CANCELLED, INTERNAL_ERROR, INVALID_REQUEST, NOT_FOUND, REQUEST_CONFLICT, TURN_IN_PROGRESS,
    UPSTREAM_ERROR,
};
use talk_protocol::{
    is_lowercase_ulid, normalize_code, validate_request, ApiError, ErrorEnvelope, Input,
    PromptMessage, RawRequest, ToolSummary, TurnResult, Usage,
};
use tokio::sync::watch;

use crate::turns::{
    is_terminal, spawn_turn, IdempotencyEntry, InlineCancelGuard, LiveEvent, TurnState, TurnStatus,
};
use crate::AppState;

const HEARTBEAT_SECONDS: u64 = 15;
const MAX_IDEMPOTENCY_KEY_BYTES: usize = 256;

/// Build one canonical error response with an explicit HTTP status.
pub(crate) fn error_response(
    status: u16,
    code: &str,
    message: impl Into<String>,
    request_id: Option<String>,
) -> Response {
    let error = ApiError::new(code, message);
    let envelope = ErrorEnvelope::new(error, request_id);
    let status = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (status, Json(envelope)).into_response()
}

pub(crate) fn api_error_response(error: ApiError, request_id: Option<String>) -> Response {
    let status =
        StatusCode::from_u16(error.status_code()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let envelope = ErrorEnvelope::new(error, request_id);
    (status, Json(envelope)).into_response()
}

pub(crate) fn conflict_response(
    message: impl Into<String>,
    request_id: Option<String>,
    details: Value,
) -> Response {
    let error = ApiError::new(REQUEST_CONFLICT, message).with_details(details);
    api_error_response(error, request_id)
}

pub(crate) fn header_string(headers: &HeaderMap, name: &str) -> Result<Option<String>, ApiError> {
    match headers.get(name) {
        None => Ok(None),
        Some(value) => value
            .to_str()
            .map(|text| Some(text.trim().to_string()))
            .map_err(|_| ApiError::new(INVALID_REQUEST, format!("{name} must be UTF-8 text"))),
    }
}

pub(crate) fn validate_header_id(name: &str, value: Option<&str>) -> Result<(), ApiError> {
    if let Some(value) = value {
        if !is_lowercase_ulid(value) {
            return Err(ApiError::new(
                INVALID_REQUEST,
                format!("{name} must be a lowercase ULID"),
            ));
        }
    }
    Ok(())
}

pub(crate) fn hash_value(value: &Value) -> u64 {
    let bytes = serde_json::to_vec(value).unwrap_or_default();
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

pub(crate) fn body_request_id(value: &Value) -> Option<String> {
    value
        .get("request_id")
        .and_then(Value::as_str)
        .filter(|value| is_lowercase_ulid(value))
        .map(str::to_string)
}

pub(crate) enum Reservation {
    New(Arc<TurnState>),
    Duplicate(Arc<TurnState>),
}

pub(crate) fn reserve_turn(
    state: &Arc<AppState>,
    request_id: &str,
    session_id: &str,
    turn_id: &str,
    idempotency_key: Option<String>,
    body_hash: u64,
) -> Result<Reservation, Response> {
    let mut table = state.lock_turns();
    table.cleanup_and_clear_busy();

    if let Some(key) = &idempotency_key {
        if let Some(entry) = table.idempotency_by_key(key).cloned() {
            if entry.request_id != request_id || entry.body_hash != body_hash {
                return Err(conflict_response(
                    "Idempotency-Key was used for a different request",
                    Some(request_id.to_string()),
                    json!({}),
                ));
            }
            let Some(turn) = table.turn_by_id(&entry.turn_id) else {
                return Err(conflict_response(
                    "idempotency entry is no longer available",
                    Some(request_id.to_string()),
                    json!({"status": "expired"}),
                ));
            };
            return Ok(Reservation::Duplicate(turn));
        }
    }

    if let Some(entry) = table.idempotency_by_request(request_id).cloned() {
        if entry.body_hash != body_hash
            || (idempotency_key.is_some() && entry.key != idempotency_key)
        {
            return Err(conflict_response(
                "request_id was used for a different request",
                Some(request_id.to_string()),
                json!({}),
            ));
        }
        let Some(turn) = table.turn_by_id(&entry.turn_id) else {
            return Err(conflict_response(
                "idempotency entry is no longer available",
                Some(request_id.to_string()),
                json!({"status": "expired"}),
            ));
        };
        return Ok(Reservation::Duplicate(turn));
    }
    if table.request_exists(request_id) {
        return Err(conflict_response(
            "request_id is already in use",
            Some(request_id.to_string()),
            json!({}),
        ));
    }
    if table.turn_id_exists(turn_id) {
        return Err(conflict_response(
            "turn_id is already in use",
            Some(request_id.to_string()),
            json!({"turn_id": turn_id}),
        ));
    }
    if let Some(busy) = table.busy_turn(session_id) {
        let busy = busy.to_string();
        let error = ApiError::new(
            TURN_IN_PROGRESS,
            format!("session {session_id} already runs turn {busy}"),
        )
        .with_details(json!({"turn_id": busy}));
        return Err(api_error_response(error, Some(request_id.to_string())));
    }

    let turn = Arc::new(TurnState::new(
        request_id.to_string(),
        session_id.to_string(),
        turn_id.to_string(),
        state.runtime.model.clone(),
        Arc::new(std::sync::atomic::AtomicBool::new(false)),
    ));
    table.insert(turn.clone());
    table.register_idempotency(IdempotencyEntry {
        request_id: request_id.to_string(),
        key: idempotency_key,
        body_hash,
        turn_id: turn_id.to_string(),
    });
    Ok(Reservation::New(turn))
}

pub(crate) async fn chat_completions(
    State(state): State<Arc<AppState>>,
    version: &HeaderValue,
    headers: HeaderMap,
    payload: Result<Json<Value>, JsonRejection>,
) -> Response {
    let started = Instant::now();
    talk_pack::timing::log_at(
        started,
        "request received",
        "path=/v1/chat/completions profile=canonical",
    );

    match version.to_str() {
        Ok("1") => {}
        Ok(other) => {
            return error_response(
                400,
                INVALID_REQUEST,
                format!("unsupported X-Talk-Protocol version `{other}`"),
                None,
            );
        }
        Err(_) => {
            return error_response(
                400,
                INVALID_REQUEST,
                "X-Talk-Protocol must be UTF-8 text",
                None,
            );
        }
    }

    let value = match payload {
        Ok(Json(value)) => value,
        Err(rejection) => {
            return error_response(400, INVALID_REQUEST, rejection.body_text(), None);
        }
    };
    let error_request_id = body_request_id(&value);
    let body_hash = hash_value(&value);

    let raw: RawRequest = match serde_json::from_value(value) {
        Ok(raw) => raw,
        Err(error) => {
            return error_response(400, INVALID_REQUEST, error.to_string(), error_request_id);
        }
    };
    let validated = match validate_request(&raw) {
        Ok(validated) => validated,
        Err(error) => return api_error_response(error, error_request_id),
    };

    let header_request_id = match header_string(&headers, "x-request-id").and_then(|value| {
        validate_header_id("X-Request-ID", value.as_deref()).map(|()| value)
    }) {
        Ok(value) => value,
        Err(error) => return api_error_response(error, error_request_id),
    };
    if let (Some(body), Some(header)) = (&validated.request_id, &header_request_id) {
        if body != header {
            return error_response(
                400,
                INVALID_REQUEST,
                "X-Request-ID and body request_id must match",
                error_request_id,
            );
        }
    }
    let request_id = validated
        .request_id
        .clone()
        .or(header_request_id)
        .unwrap_or_else(|| state.next_id());

    let idempotency_key = match header_string(&headers, "idempotency-key") {
        Ok(Some(key)) if key.is_empty() => None,
        Ok(Some(key)) if key.len() > MAX_IDEMPOTENCY_KEY_BYTES => {
            return error_response(
                400,
                INVALID_REQUEST,
                format!("Idempotency-Key exceeds {MAX_IDEMPOTENCY_KEY_BYTES} bytes"),
                Some(request_id),
            );
        }
        Ok(value) => value,
        Err(error) => return api_error_response(error, Some(request_id)),
    };

    let session_id = match &validated.input {
        Input::Message(_) => {
            let session_id = validated
                .session_id
                .clone()
                .expect("message input requires session_id after validation");
            match state.runtime.history.session_exists(&session_id) {
                Ok(true) => session_id,
                Ok(false) => {
                    return error_response(
                        404,
                        NOT_FOUND,
                        format!("session {session_id} not found"),
                        Some(request_id),
                    );
                }
                Err(error) => {
                    return error_response(
                        500,
                        INTERNAL_ERROR,
                        error.to_string(),
                        Some(request_id),
                    );
                }
            }
        }
        Input::Messages(_) => match &validated.session_id {
            Some(session_id) => match state.runtime.history.session_exists(session_id) {
                Ok(true) => session_id.clone(),
                Ok(false) => {
                    if let Err(error) = state.runtime.history.ensure_session(session_id) {
                        return error_response(
                            500,
                            INTERNAL_ERROR,
                            error.to_string(),
                            Some(request_id),
                        );
                    }
                    session_id.clone()
                }
                Err(error) => {
                    return error_response(
                        500,
                        INTERNAL_ERROR,
                        error.to_string(),
                        Some(request_id),
                    );
                }
            },
            None => match state.runtime.history.create_session() {
                Ok(session_id) => session_id,
                Err(error) => {
                    return error_response(
                        500,
                        INTERNAL_ERROR,
                        error.to_string(),
                        Some(request_id),
                    );
                }
            },
        },
    };

    let turn_id = validated.turn_id.clone().unwrap_or_else(|| state.next_id());
    let stream = validated.stream;
    let (user_message, history) = match validated.input {
        Input::Message(message) => (message, None),
        Input::Messages(messages) => {
            let mut messages = messages;
            let user = messages
                .pop()
                .map(|message| message.content)
                .unwrap_or_default();
            (user, Some(messages))
        }
    };
    let history = history.map(|messages| {
        messages
            .into_iter()
            .map(|message: PromptMessage| PackPromptMessage {
                role: message.role,
                content: message.content,
                tool_call_id: None,
                tool_name: None,
            })
            .collect::<Vec<_>>()
    });
    let generation = validated.generation;
    let agent_input = AgentTurnInput {
        message: user_message,
        history,
        max_tokens: generation
            .and_then(|options| options.max_tokens)
            .map(|max_tokens| max_tokens.min(state.config.llm.max_tokens)),
        temperature: generation.and_then(|options| options.temperature),
    };

    match reserve_turn(
        &state,
        &request_id,
        &session_id,
        &turn_id,
        idempotency_key,
        body_hash,
    ) {
        Err(response) => response,
        Ok(Reservation::Duplicate(turn)) => duplicate_response(&turn, stream, &request_id),
        Ok(Reservation::New(turn)) => {
            respond_new(&state, turn, agent_input, stream, &request_id).await
        }
    }
}

fn duplicate_response(turn: &Arc<TurnState>, stream: bool, request_id: &str) -> Response {
    let status = turn.status();
    if status == TurnStatus::Completed && !stream {
        let events = turn.events_snapshot();
        if let Some(result) = completed_result(turn, &events, true, None) {
            return (StatusCode::OK, Json(result)).into_response();
        }
    }
    let events_url = format!(
        "/v1/sessions/{}/turns/{}/events",
        turn.session_id, turn.turn_id
    );
    conflict_response(
        format!("request is already {}", status.as_str()),
        Some(request_id.to_string()),
        json!({
            "status": status.as_str(),
            "turn_id": turn.turn_id,
            "events_url": events_url,
        }),
    )
}

async fn respond_new(
    state: &Arc<AppState>,
    turn: Arc<TurnState>,
    input: AgentTurnInput,
    stream: bool,
    request_id: &str,
) -> Response {
    spawn_turn(state, turn.clone(), input);
    if stream {
        let guard = InlineCancelGuard::new(turn.clone(), "disconnected");
        return Sse::new(canonical_event_stream(turn, guard))
            .keep_alive(
                KeepAlive::new()
                    .interval(Duration::from_secs(HEARTBEAT_SECONDS))
                    .text("heartbeat"),
            )
            .into_response();
    }

    let mut guard = InlineCancelGuard::new(turn.clone(), "disconnected");
    let events = turn.wait_terminal().await;
    guard.disarm();
    terminal_response(&turn, &events, request_id)
}

fn terminal_response(turn: &TurnState, events: &[LiveEvent], request_id: &str) -> Response {
    match events.iter().rev().find_map(|live| match &live.event {
        TurnEvent::TurnCompleted { .. } => Some(&live.event),
        _ => None,
    }) {
        Some(TurnEvent::TurnCompleted { .. }) => {
            if let Some(result) = completed_result(turn, events, true, None) {
                return (StatusCode::OK, Json(result)).into_response();
            }
        }
        _ => {}
    }
    match events.iter().rev().find(|live| is_terminal(&live.event)) {
        Some(live) => match &live.event {
            TurnEvent::TurnFailed { code, message } => {
                api_error_response(ApiError::new(code, message), Some(request_id.to_string()))
            }
            TurnEvent::TurnCancelled { reason } => {
                let reason = turn.cancel_reason().unwrap_or_else(|| reason.clone());
                api_error_response(ApiError::new(CANCELLED, reason), Some(request_id.to_string()))
            }
            TurnEvent::TurnCompleted { .. } => api_error_response(
                ApiError::new(UPSTREAM_ERROR, "turn completed without a result"),
                Some(request_id.to_string()),
            ),
            _ => api_error_response(
                ApiError::new(UPSTREAM_ERROR, "turn ended without a terminal event"),
                Some(request_id.to_string()),
            ),
        },
        None => api_error_response(
            ApiError::new(UPSTREAM_ERROR, "turn ended without a terminal event"),
            Some(request_id.to_string()),
        ),
    }
}

fn completed_result(
    turn: &TurnState,
    events: &[LiveEvent],
    include_tools: bool,
    delta_count: Option<u64>,
) -> Option<TurnResult> {
    let (text, finish_reason, steps, usage) = events.iter().rev().find_map(|live| match &live.event {
        TurnEvent::TurnCompleted {
            text,
            finish_reason,
            steps,
            usage,
        } => Some((text.clone(), finish_reason.clone(), *steps, *usage)),
        _ => None,
    })?;
    let tools = include_tools
        .then(|| tool_summaries(events))
        .filter(|tools| !tools.is_empty());
    Some(TurnResult {
        request_id: turn.request_id.clone(),
        session_id: turn.session_id.clone(),
        turn_id: turn.turn_id.clone(),
        model: turn.model.clone(),
        created_at: turn.created_at.clone(),
        text,
        finish_reason,
        steps,
        usage: usage.map(|usage| Usage::from_counts(usage.tokens_in, usage.tokens_out)),
        delta_count,
        tools,
    })
}

fn tool_summaries(events: &[LiveEvent]) -> Vec<ToolSummary> {
    let mut names: HashMap<String, String> = HashMap::new();
    let mut summaries = Vec::new();
    for live in events {
        match &live.event {
            TurnEvent::ToolStarted { call_id, name, .. } => {
                names.insert(call_id.clone(), name.clone());
            }
            TurnEvent::ToolFinished {
                call_id,
                ok,
                output,
                error,
            } => summaries.push(ToolSummary {
                call_id: call_id.clone(),
                name: names.get(call_id).cloned().unwrap_or_default(),
                ok: *ok,
                output: output.clone(),
                error: error.clone(),
            }),
            _ => {}
        }
    }
    summaries
}

struct CanonicalStreamState {
    turn: Arc<TurnState>,
    rx: watch::Receiver<u64>,
    cursor: u64,
    done: bool,
    guard: InlineCancelGuard,
}

fn canonical_event_stream(
    turn: Arc<TurnState>,
    guard: InlineCancelGuard,
) -> impl Stream<Item = Result<Event, Infallible>> {
    let rx = turn.subscribe();
    unfold(
        CanonicalStreamState {
            turn,
            rx,
            cursor: 0,
            done: false,
            guard,
        },
        |mut state| async move {
            loop {
                if state.done {
                    return None;
                }
                if let Some(live) = state.turn.next_event_after(state.cursor) {
                    state.cursor = live.id;
                    let terminal = is_terminal(&live.event);
                    if terminal {
                        state.guard.disarm();
                        state.done = true;
                    }
                    let event = canonical_sse_event(&state.turn, &live);
                    return Some((Ok(event), state));
                }
                if state.turn.is_terminal() {
                    return None;
                }
                if state.rx.changed().await.is_err() {
                    return None;
                }
            }
        },
    )
}

fn canonical_sse_event(turn: &TurnState, live: &LiveEvent) -> Event {
    Event::default()
        .id(live.id.to_string())
        .event(live.event.name())
        .data(canonical_event_data(turn, live).to_string())
}

fn canonical_event_data(turn: &TurnState, live: &LiveEvent) -> Value {
    match &live.event {
        TurnEvent::TurnStarted { .. } => json!({
            "request_id": turn.request_id,
            "session_id": turn.session_id,
            "turn_id": turn.turn_id,
            "model": turn.model,
            "created_at": turn.created_at,
        }),
        TurnEvent::TextDelta { delta } => json!({
            "seq": live.seq.unwrap_or(0),
            "delta": delta,
        }),
        TurnEvent::ToolStarted {
            call_id,
            name,
            command,
        } => json!({
            "call_id": call_id,
            "name": name,
            "command": command,
        }),
        TurnEvent::ToolFinished {
            call_id,
            ok,
            output,
            error,
        } => {
            let mut data = Map::new();
            data.insert("call_id".into(), json!(call_id));
            data.insert("ok".into(), json!(ok));
            if let Some(output) = output {
                data.insert("output".into(), json!(output));
            }
            if let Some(error) = error {
                data.insert("error".into(), json!(error));
            }
            Value::Object(data)
        }
        TurnEvent::TurnCompleted { .. } => {
            let events = turn.events_snapshot();
            completed_result(turn, &events, false, Some(live.delta_count))
                .and_then(|result| serde_json::to_value(result).ok())
                .unwrap_or_else(|| json!({}))
        }
        TurnEvent::TurnFailed { code, message } => {
            let error = ApiError::new(normalize_code(code), message);
            serde_json::to_value(error).unwrap_or_else(|_| json!({"code": code, "message": message}))
        }
        TurnEvent::TurnCancelled { reason } => {
            let reason = turn.cancel_reason().unwrap_or_else(|| reason.clone());
            json!({ "reason": reason })
        }
    }
}

#[derive(Debug, Default, Deserialize)]
struct CancelBody {
    #[serde(default)]
    session_id: Option<String>,
    #[serde(default)]
    turn_id: Option<String>,
    #[serde(default)]
    reason: Option<String>,
}

pub(crate) async fn cancel_request(
    State(state): State<Arc<AppState>>,
    Path(request_id): Path<String>,
    body: Bytes,
) -> Response {
    if !is_lowercase_ulid(&request_id) {
        return error_response(
            400,
            INVALID_REQUEST,
            "request_id must be a lowercase ULID",
            None,
        );
    }
    let cancel: CancelBody = if body.is_empty() {
        CancelBody::default()
    } else {
        match serde_json::from_slice(&body) {
            Ok(cancel) => cancel,
            Err(error) => {
                return error_response(
                    400,
                    INVALID_REQUEST,
                    error.to_string(),
                    Some(request_id),
                );
            }
        }
    };
    if let Some(session_id) = &cancel.session_id {
        if !is_lowercase_ulid(session_id) {
            return error_response(
                400,
                INVALID_REQUEST,
                "session_id must be a lowercase ULID",
                Some(request_id),
            );
        }
    }
    if let Some(turn_id) = &cancel.turn_id {
        if !is_lowercase_ulid(turn_id) {
            return error_response(
                400,
                INVALID_REQUEST,
                "turn_id must be a lowercase ULID",
                Some(request_id),
            );
        }
    }

    let turn = state.lock_turns().turn_by_request(&request_id);
    let Some(turn) = turn else {
        return (
            StatusCode::OK,
            Json(json!({"request_id": request_id, "status": "not_found"})),
        )
            .into_response();
    };
    if cancel
        .session_id
        .as_deref()
        .is_some_and(|value| value != turn.session_id)
        || cancel
            .turn_id
            .as_deref()
            .is_some_and(|value| value != turn.turn_id)
    {
        return conflict_response(
            "cancel body does not match the request",
            Some(request_id),
            json!({}),
        );
    }
    let status = turn.status();
    if status == TurnStatus::Active {
        let reason = cancel
            .reason
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or("user_stop");
        turn.cancel_with_reason(reason);
        (
            StatusCode::ACCEPTED,
            Json(json!({
                "request_id": request_id,
                "status": "cancellation_requested",
            })),
        )
            .into_response()
    } else {
        (
            StatusCode::OK,
            Json(json!({"request_id": request_id, "status": status.as_str()})),
        )
            .into_response()
    }
}
