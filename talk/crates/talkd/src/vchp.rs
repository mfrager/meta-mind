//! VCHP v1 compatibility profile over the shared Talk turn service.

use std::convert::Infallible;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::rejection::JsonRejection;
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures::stream::{unfold, Stream};
use serde_json::{json, Map, Value};
use talk_pack::{AgentTurnInput, PromptMessage as PackPromptMessage, TurnEvent};
use talk_protocol::error::{CANCELLED, INVALID_REQUEST, UPSTREAM_ERROR};
use talk_protocol::{
    validate_request, ApiError, Input, PromptMessage, RawRequest, Usage,
};
use tokio::sync::watch;

use crate::canonical::{
    api_error_response, body_request_id, conflict_response, error_response, hash_value,
    header_string, reserve_turn, validate_header_id, Reservation,
};
use crate::turns::{
    is_terminal, next_event, spawn_turn, InlineCancelGuard, LiveEvent, TurnState, TurnStatus,
};
use crate::AppState;

const HEARTBEAT_SECONDS: u64 = 15;
const MAX_IDEMPOTENCY_KEY_BYTES: usize = 256;

fn invalid(message: impl Into<String>) -> ApiError {
    ApiError::new(INVALID_REQUEST, message)
}

fn require_vchp_fields(value: &Value) -> Result<(), ApiError> {
    let object = value
        .as_object()
        .ok_or_else(|| invalid("the request body must be an object"))?;
    for field in ["protocol_version", "request_id", "session_id", "turn_id", "model"] {
        match object.get(field).and_then(Value::as_str) {
            Some(text) if !text.trim().is_empty() => {}
            _ => {
                return Err(invalid(format!(
                    "{field} is required and must be a non-empty string"
                )));
            }
        }
    }
    if !matches!(object.get("stream"), Some(Value::Bool(_))) {
        return Err(invalid("stream is required and must be a boolean"));
    }
    if object.get("message").is_some() {
        return Err(invalid(
            "the VCHP profile requires messages input; message is not supported",
        ));
    }
    if object.get("messages").is_none() {
        return Err(invalid("messages is required"));
    }
    Ok(())
}

fn protocol_usage(usage: talk_pack::Usage) -> Usage {
    Usage::from_counts(usage.tokens_in, usage.tokens_out)
}

fn completion_object(
    turn: &TurnState,
    text: &str,
    finish_reason: &str,
    usage: Option<Usage>,
) -> Value {
    let mut body = Map::new();
    body.insert("id".into(), json!(turn.turn_id));
    body.insert("object".into(), json!("chat.completion"));
    body.insert("protocol_version".into(), json!("1"));
    body.insert("request_id".into(), json!(turn.request_id));
    body.insert("session_id".into(), json!(turn.session_id));
    body.insert("turn_id".into(), json!(turn.turn_id));
    body.insert("created_at".into(), json!(turn.created_at));
    body.insert("model".into(), json!(turn.model));
    body.insert(
        "choices".into(),
        json!([{
            "index": 0,
            "message": {
                "role": "assistant",
                "content": text,
            },
            "finish_reason": finish_reason,
        }]),
    );
    if let Some(usage) = usage {
        body.insert("usage".into(), json!(usage));
    }
    Value::Object(body)
}

fn completed_object(turn: &TurnState, events: &[LiveEvent]) -> Option<Value> {
    events.iter().rev().find_map(|live| match &live.event {
        TurnEvent::TurnCompleted {
            text,
            finish_reason,
            usage,
            ..
        } => Some(completion_object(
            turn,
            text,
            finish_reason,
            usage.map(protocol_usage),
        )),
        _ => None,
    })
}

fn delta_text(events: &[LiveEvent]) -> String {
    events
        .iter()
        .filter_map(|live| match &live.event {
            TurnEvent::TextDelta { delta } => Some(delta.as_str()),
            _ => None,
        })
        .collect()
}

fn failed_event(
    turn: &TurnState,
    event_id: u64,
    code: &str,
    message: &str,
) -> Event {
    let error = ApiError::new(code, message);
    Event::default()
        .id(event_id.to_string())
        .event("response.failed")
        .data(
            json!({
                "response_id": turn.turn_id,
                "error": error,
            })
            .to_string(),
        )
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
        "path=/v1/chat/completions profile=vchp",
    );

    match version.to_str() {
        Ok("1") => {}
        Ok(other) => {
            return error_response(
                400,
                INVALID_REQUEST,
                format!("unsupported X-Voice-Protocol version `{other}`"),
                None,
            );
        }
        Err(_) => {
            return error_response(
                400,
                INVALID_REQUEST,
                "X-Voice-Protocol must be UTF-8 text",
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
    if let Err(error) = require_vchp_fields(&value) {
        return api_error_response(error, error_request_id);
    }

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
    let input = match validated.input {
        Input::Messages(messages) => messages,
        Input::Message(_) => {
            return error_response(
                400,
                INVALID_REQUEST,
                "the VCHP profile requires messages input",
                error_request_id,
            );
        }
    };

    let request_id = validated
        .request_id
        .clone()
        .expect("VCHP validation requires request_id");
    let header_request_id = match header_string(&headers, "x-request-id").and_then(|value| {
        validate_header_id("X-Request-ID", value.as_deref()).map(|()| value)
    }) {
        Ok(value) => value,
        Err(error) => return api_error_response(error, Some(request_id)),
    };
    if let Some(header) = header_request_id {
        if header != request_id {
            return error_response(
                400,
                INVALID_REQUEST,
                "X-Request-ID and body request_id must match",
                Some(request_id),
            );
        }
    }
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
    let session_id = validated
        .session_id
        .clone()
        .expect("VCHP validation requires session_id");
    match state.runtime.history.session_exists(&session_id) {
        Ok(true) => {}
        Ok(false) => {
            if let Err(error) = state.runtime.history.ensure_session(&session_id) {
                return error_response(500, "internal_error", error.to_string(), Some(request_id));
            }
        }
        Err(error) => {
            return error_response(500, "internal_error", error.to_string(), Some(request_id));
        }
    }
    let turn_id = validated
        .turn_id
        .clone()
        .expect("VCHP validation requires turn_id");

    let mut messages = input;
    let user_message = messages
        .pop()
        .map(|message| message.content)
        .unwrap_or_default();
    let history = messages
        .into_iter()
        .map(|message: PromptMessage| PackPromptMessage {
            role: message.role,
            content: message.content,
            tool_call_id: None,
            tool_name: None,
        })
        .collect::<Vec<_>>();
    let generation = validated.generation;
    let agent_input = AgentTurnInput {
        message: user_message,
        history: Some(history),
        max_tokens: generation
            .and_then(|options| options.max_tokens)
            .map(|max_tokens| max_tokens.min(state.config.llm.max_tokens)),
        temperature: generation.and_then(|options| options.temperature),
    };
    let stream = validated.stream;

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
        if let Some(body) = completed_object(turn, &events) {
            return (StatusCode::OK, Json(body)).into_response();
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
        return Sse::new(vchp_event_stream(turn, guard))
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
    if let Some(terminal) = events.iter().rev().find(|live| is_terminal(&live.event)) {
        match &terminal.event {
            TurnEvent::TurnCompleted { .. } => {
                if let Some(body) = completed_object(turn, events) {
                    return (StatusCode::OK, Json(body)).into_response();
                }
            }
            TurnEvent::TurnCancelled { .. } => {
                let text = delta_text(events);
                let body = completion_object(turn, &text, "cancelled", None);
                return (StatusCode::OK, Json(body)).into_response();
            }
            TurnEvent::TurnFailed { code, message } => {
                return api_error_response(
                    ApiError::new(code, message),
                    Some(request_id.to_string()),
                );
            }
            _ => {}
        }
    }
    api_error_response(
        ApiError::new(UPSTREAM_ERROR, "turn ended without a terminal event"),
        Some(request_id.to_string()),
    )
}

struct VchpStreamState {
    turn: Arc<TurnState>,
    rx: watch::Receiver<u64>,
    cursor: u64,
    next_id: u64,
    done: bool,
    guard: InlineCancelGuard,
}

fn vchp_event_stream(
    turn: Arc<TurnState>,
    guard: InlineCancelGuard,
) -> impl Stream<Item = Result<Event, Infallible>> {
    let rx = turn.subscribe();
    unfold(
        VchpStreamState {
            turn,
            rx,
            cursor: 0,
            next_id: 0,
            done: false,
            guard,
        },
        |mut state| async move {
            loop {
                if state.done {
                    return None;
                }
                let Some(live) = next_event(&state.turn, &mut state.rx, &mut state.cursor).await
                else {
                    state.guard.disarm();
                    return None;
                };
                let event_id = state.next_id;
                match &live.event {
                    TurnEvent::TurnStarted { .. } => {
                        state.next_id += 1;
                        let data = json!({
                            "response_id": state.turn.turn_id,
                            "request_id": state.turn.request_id,
                            "session_id": state.turn.session_id,
                            "turn_id": state.turn.turn_id,
                            "model": state.turn.model,
                            "created_at": state.turn.created_at,
                        });
                        let event = Event::default()
                            .id(event_id.to_string())
                            .event("response.started")
                            .data(data.to_string());
                        return Some((Ok(event), state));
                    }
                    TurnEvent::TextDelta { delta } => {
                        state.next_id += 1;
                        let data = json!({
                            "response_id": state.turn.turn_id,
                            "seq": live.seq.unwrap_or(0),
                            "text": delta,
                        });
                        let event = Event::default()
                            .id(event_id.to_string())
                            .event("response.text.delta")
                            .data(data.to_string());
                        return Some((Ok(event), state));
                    }
                    TurnEvent::TurnCompleted {
                        finish_reason,
                        usage,
                        ..
                    } => {
                        state.guard.disarm();
                        state.done = true;
                        let mut data = Map::new();
                        data.insert("response_id".into(), json!(state.turn.turn_id));
                        data.insert("delta_count".into(), json!(live.delta_count));
                        data.insert("finish_reason".into(), json!(finish_reason));
                        if let Some(usage) = usage {
                            data.insert(
                                "usage".into(),
                                json!(protocol_usage(*usage)),
                            );
                        }
                        let event = Event::default()
                            .id(event_id.to_string())
                            .event("response.completed")
                            .data(Value::Object(data).to_string());
                        return Some((Ok(event), state));
                    }
                    TurnEvent::TurnFailed { code, message } => {
                        state.guard.disarm();
                        state.done = true;
                        let event = failed_event(&state.turn, event_id, code, message);
                        return Some((Ok(event), state));
                    }
                    TurnEvent::TurnCancelled { reason } => {
                        state.guard.disarm();
                        state.done = true;
                        let reason = state
                            .turn
                            .cancel_reason()
                            .unwrap_or_else(|| reason.clone());
                        let event =
                            failed_event(&state.turn, event_id, CANCELLED, &reason);
                        return Some((Ok(event), state));
                    }
                    _ => {}
                }
            }
        },
    )
}
