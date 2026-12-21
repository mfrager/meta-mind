//! OpenAI-compatible facade as a thin profile over the shared turn service.

use std::convert::Infallible;
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use axum::extract::rejection::JsonRejection;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures::stream::{iter, unfold, Stream};
use serde_json::{json, Map, Value};
use talk_pack::{AgentTurnInput, TurnEvent};
use talk_protocol::error::default_retryable;
use talk_protocol::openai::{chat_chunk, chat_completion, OpenAiChatRequest};
use talk_protocol::Usage as ProtocolUsage;
use tokio::sync::watch;

use crate::turns::{
    create_turn, is_terminal, next_event, spawn_turn, InlineCancelGuard, LiveEvent, StartTurnError,
    TurnState,
};
use crate::{api_error, status_for_code, AppState};

const HEARTBEAT_SECONDS: u64 = 15;
const MODEL_ID: &str = "talk";

pub(crate) async fn models() -> Json<Value> {
    Json(json!({
        "object": "list",
        "data": [{
            "id": MODEL_ID,
            "object": "model",
            "created": 0,
            "owned_by": "talk",
        }]
    }))
}

pub(crate) async fn chat_completions(
    State(state): State<Arc<AppState>>,
    payload: Result<Json<Value>, JsonRejection>,
) -> Response {
    let started = Instant::now();
    talk_pack::timing::log_at(started, "request received", "path=/v1/chat/completions profile=openai");
    let value = match payload {
        Ok(Json(value)) => value,
        Err(rejection) => {
            log_reply_sent(started, None, "error");
            return api_error(StatusCode::BAD_REQUEST, "bad_request", rejection.body_text());
        }
    };
    let request = match OpenAiChatRequest::parse(&value) {
        Ok(request) => request,
        Err(error) => {
            log_reply_sent(started, None, "error");
            return api_error(StatusCode::BAD_REQUEST, "bad_request", error.message);
        }
    };

    let session_id = match state.runtime.history.create_session() {
        Ok(session_id) => session_id,
        Err(error) => {
            log_reply_sent(started, None, "error");
            return api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "backend_error",
                error.to_string(),
            );
        }
    };
    for message in &request.history {
        if let Err(error) = state.runtime.history.append_message(
            &session_id,
            &message.role,
            &message.content,
            None,
            None,
        ) {
            log_reply_sent(started, None, "error");
            return api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "backend_error",
                error.to_string(),
            );
        }
    }

    let request_id = state.next_id();
    let turn_id = state.next_id();
    let turn = match create_turn(&state, request_id, turn_id, session_id) {
        Ok(turn) => turn,
        Err(error) => {
            log_reply_sent(started, None, "error");
            return match error {
                StartTurnError::TurnInProgress(id) => api_error(
                    StatusCode::CONFLICT,
                    "turn_in_progress",
                    format!("session already runs turn {id}"),
                ),
                StartTurnError::RequestConflict(id) | StartTurnError::TurnConflict(id) => {
                    api_error(
                        StatusCode::CONFLICT,
                        "request_conflict",
                        format!("id {id} is already in use"),
                    )
                }
            };
        }
    };
    let created = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    spawn_turn(&state, turn.clone(), AgentTurnInput::message(request.user_message));
    if request.stream {
        stream_chat(turn, created, started).await
    } else {
        non_stream_chat(turn, created, started).await
    }
}

fn log_reply_sent(started: Instant, turn_id: Option<&str>, kind: &str) {
    let turn = turn_id
        .map(|id| format!(" turn={id}"))
        .unwrap_or_default();
    talk_pack::timing::log_at(
        started,
        "reply sent",
        format!("path=/v1/chat/completions kind={kind}{turn}"),
    );
}

fn protocol_usage(usage: talk_pack::Usage) -> ProtocolUsage {
    ProtocolUsage::from_counts(usage.tokens_in, usage.tokens_out)
}

async fn non_stream_chat(turn: Arc<TurnState>, created: u64, started: Instant) -> Response {
    let mut guard = InlineCancelGuard::new(turn.clone(), "disconnected");
    let events = turn.wait_terminal().await;
    guard.disarm();
    let terminal = events.iter().rev().find(|live| is_terminal(&live.event));
    match terminal.map(|live| &live.event) {
        Some(TurnEvent::TurnCompleted {
            text,
            finish_reason,
            usage,
            ..
        }) => {
            let usage = usage.map(protocol_usage);
            let body = chat_completion(
                &turn.turn_id,
                created,
                MODEL_ID,
                text,
                finish_reason,
                usage,
            );
            log_reply_sent(started, Some(&turn.turn_id), "completion");
            Json(body).into_response()
        }
        Some(TurnEvent::TurnFailed { code, message }) => {
            log_reply_sent(started, Some(&turn.turn_id), "error");
            api_error(status_for_code(code), code, message)
        }
        Some(TurnEvent::TurnCancelled { reason }) => {
            log_reply_sent(started, Some(&turn.turn_id), "cancelled");
            api_error(status_for_code("cancelled"), "cancelled", reason)
        }
        _ => {
            log_reply_sent(started, Some(&turn.turn_id), "error");
            api_error(
                StatusCode::BAD_GATEWAY,
                "upstream_error",
                "turn ended without a terminal event",
            )
        }
    }
}

fn chunk_event(
    turn_id: &str,
    created: u64,
    delta: Value,
    finish_reason: Option<&str>,
    usage: Option<ProtocolUsage>,
) -> Event {
    Event::default().data(
        chat_chunk(turn_id, created, MODEL_ID, delta, finish_reason, usage).to_string(),
    )
}

fn content_event(
    turn_id: &str,
    created: u64,
    text: &str,
    sent_role: &mut bool,
) -> Event {
    let mut delta = Map::new();
    if !*sent_role {
        delta.insert("role".into(), json!("assistant"));
        *sent_role = true;
    }
    delta.insert("content".into(), json!(text));
    chunk_event(turn_id, created, Value::Object(delta), None, None)
}

fn stop_event(
    turn_id: &str,
    created: u64,
    sent_role: &mut bool,
    finish_reason: &str,
    usage: Option<ProtocolUsage>,
) -> Event {
    let mut delta = Map::new();
    if !*sent_role {
        delta.insert("role".into(), json!("assistant"));
        *sent_role = true;
    }
    chunk_event(
        turn_id,
        created,
        Value::Object(delta),
        Some(finish_reason),
        usage,
    )
}

fn done_event() -> Event {
    Event::default().data("[DONE]")
}

fn error_event(code: &str, message: &str) -> Event {
    Event::default().data(
        json!({
            "error": {
                "code": code,
                "message": message,
                "retryable": default_retryable(code),
            }
        })
        .to_string(),
    )
}

async fn stream_chat(turn: Arc<TurnState>, created: u64, started: Instant) -> Response {
    let mut guard = InlineCancelGuard::new(turn.clone(), "disconnected");
    let mut rx = turn.subscribe();
    let mut cursor = 0u64;
    let mut first_delta = None;
    let mut completed_without_delta = None;

    loop {
        match next_event(&turn, &mut rx, &mut cursor).await {
            Some(live) => match live.event {
                TurnEvent::TextDelta { delta } => {
                    first_delta = Some(delta);
                    break;
                }
                TurnEvent::TurnCompleted {
                    text,
                    finish_reason,
                    usage,
                    ..
                } => {
                    guard.disarm();
                    completed_without_delta =
                        Some((text, finish_reason, usage.map(protocol_usage)));
                    break;
                }
                TurnEvent::TurnFailed { code, message } => {
                    guard.disarm();
                    log_reply_sent(started, Some(&turn.turn_id), "error");
                    return api_error(status_for_code(&code), &code, message);
                }
                TurnEvent::TurnCancelled { reason } => {
                    guard.disarm();
                    log_reply_sent(started, Some(&turn.turn_id), "cancelled");
                    return api_error(status_for_code("cancelled"), "cancelled", reason);
                }
                _ => {}
            },
            None => {
                guard.disarm();
                log_reply_sent(started, Some(&turn.turn_id), "error");
                return api_error(
                    StatusCode::BAD_GATEWAY,
                    "upstream_error",
                    "turn ended without a terminal event",
                );
            }
        }
    }

    if let Some((text, finish_reason, usage)) = completed_without_delta {
        let mut sent_role = false;
        let mut items: Vec<Result<Event, Infallible>> = Vec::new();
        if !text.is_empty() {
            items.push(Ok(content_event(
                &turn.turn_id,
                created,
                &text,
                &mut sent_role,
            )));
        }
        items.push(Ok(stop_event(
            &turn.turn_id,
            created,
            &mut sent_role,
            &finish_reason,
            usage,
        )));
        items.push(Ok(done_event()));
        log_reply_sent(started, Some(&turn.turn_id), "stream");
        return Sse::new(iter(items))
            .keep_alive(keep_alive())
            .into_response();
    }

    log_reply_sent(started, Some(&turn.turn_id), "stream");
    let stream = chat_event_stream(ChatStreamState {
        turn,
        rx,
        cursor,
        guard,
        created,
        first_delta,
        sent_role: false,
        phase: StreamPhase::Active,
    });
    Sse::new(stream).keep_alive(keep_alive()).into_response()
}

fn keep_alive() -> KeepAlive {
    KeepAlive::new()
        .interval(std::time::Duration::from_secs(HEARTBEAT_SECONDS))
        .text("heartbeat")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StreamPhase {
    Active,
    EmitDone,
    Finished,
}

struct ChatStreamState {
    turn: Arc<TurnState>,
    rx: watch::Receiver<u64>,
    cursor: u64,
    guard: InlineCancelGuard,
    created: u64,
    first_delta: Option<String>,
    sent_role: bool,
    phase: StreamPhase,
}

fn chat_event_stream(
    state: ChatStreamState,
) -> impl Stream<Item = Result<Event, Infallible>> {
    unfold(state, |mut state| async move {
        loop {
            match state.phase {
                StreamPhase::Finished => return None,
                StreamPhase::EmitDone => {
                    state.phase = StreamPhase::Finished;
                    return Some((Ok(done_event()), state));
                }
                StreamPhase::Active => {}
            }
            if let Some(delta) = state.first_delta.take() {
                let event = content_event(
                    &state.turn.turn_id,
                    state.created,
                    &delta,
                    &mut state.sent_role,
                );
                return Some((Ok(event), state));
            }
            match next_event(&state.turn, &mut state.rx, &mut state.cursor).await {
                Some(LiveEvent {
                    event: TurnEvent::TextDelta { delta },
                    ..
                }) => {
                    let event = content_event(
                        &state.turn.turn_id,
                        state.created,
                        &delta,
                        &mut state.sent_role,
                    );
                    return Some((Ok(event), state));
                }
                Some(LiveEvent {
                    event:
                        TurnEvent::TurnCompleted {
                            finish_reason,
                            usage,
                            ..
                        },
                    ..
                }) => {
                    state.guard.disarm();
                    let event = stop_event(
                        &state.turn.turn_id,
                        state.created,
                        &mut state.sent_role,
                        &finish_reason,
                        usage.map(protocol_usage),
                    );
                    state.phase = StreamPhase::EmitDone;
                    return Some((Ok(event), state));
                }
                Some(LiveEvent {
                    event: TurnEvent::TurnFailed { code, message },
                    ..
                }) => {
                    state.guard.disarm();
                    state.phase = StreamPhase::Finished;
                    return Some((Ok(error_event(&code, &message)), state));
                }
                Some(LiveEvent {
                    event: TurnEvent::TurnCancelled { reason },
                    ..
                }) => {
                    state.guard.disarm();
                    state.phase = StreamPhase::Finished;
                    return Some((Ok(error_event("cancelled", &reason)), state));
                }
                Some(_) => {}
                None => {
                    state.guard.disarm();
                    return None;
                }
            }
        }
    })
}
