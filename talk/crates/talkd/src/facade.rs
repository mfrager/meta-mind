//! OpenAI-compatible facade for the stock Chabeau TUI.

use std::convert::Infallible;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::extract::rejection::JsonRejection;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures::stream::{iter, unfold, Stream};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use talk_pack::{openai_usage_json, TurnEvent, TurnEventFn};
use tokio::sync::mpsc;

use crate::turns::MAX_MESSAGE_BYTES;
use crate::{api_error, status_for_code, AppState};

const HEARTBEAT_SECONDS: u64 = 15;
const MAX_HISTORY_BYTES: usize = 256 * 1024;
const MODEL_ID: &str = "talk";

#[derive(Debug, Deserialize)]
pub(crate) struct RawMessage {
    role: String,
    #[serde(default)]
    content: Option<Value>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct ChatRequest {
    #[serde(default)]
    #[allow(dead_code)]
    model: Option<String>,
    messages: Vec<RawMessage>,
    #[serde(default)]
    stream: bool,
}

struct ParsedRequest {
    history: Vec<(String, String)>,
    user_message: String,
}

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
    payload: Result<Json<ChatRequest>, JsonRejection>,
) -> Response {
    let started = Instant::now();
    talk_pack::timing::log_at(started, "request received", "path=/v1/chat/completions");
    let Json(request) = match payload {
        Ok(value) => value,
        Err(rejection) => {
            log_reply_sent(started, None, "error");
            return api_error(StatusCode::BAD_REQUEST, "bad_request", rejection.body_text());
        }
    };
    let parsed = match parse_request(&request) {
        Ok(parsed) => parsed,
        Err(message) => {
            log_reply_sent(started, None, "error");
            return api_error(StatusCode::BAD_REQUEST, "bad_request", message);
        }
    };

    let session_id = match state.runtime.history.create_session() {
        Ok(session_id) => session_id,
        Err(error) => {
            return api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "backend_error",
                error.to_string(),
            );
        }
    };
    for (role, content) in &parsed.history {
        if let Err(error) = state.runtime.history.append_message(
            &session_id,
            role,
            content,
            None,
            None,
        ) {
            return api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "backend_error",
                error.to_string(),
            );
        }
    }

    let turn_id = state.next_id();
    let created = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    if request.stream {
        stream_chat(
            &state,
            session_id,
            turn_id,
            parsed.user_message,
            created,
            started,
        )
        .await
    } else {
        non_stream_chat(
            &state,
            session_id,
            turn_id,
            parsed.user_message,
            created,
            started,
        )
        .await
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

fn parse_request(request: &ChatRequest) -> Result<ParsedRequest, String> {
    let Some((last, history_messages)) = request.messages.split_last() else {
        return Err("messages must not be empty".into());
    };
    if last.role != "user" {
        return Err("the last message must have role user".into());
    }
    let user_message = content_text(&last.content, "user")?;
    if user_message.trim().is_empty() {
        return Err("the last user message must not be empty".into());
    }
    if user_message.len() > MAX_MESSAGE_BYTES {
        return Err(format!(
            "the last user message exceeds {MAX_MESSAGE_BYTES} bytes"
        ));
    }

    let mut history = Vec::new();
    let mut history_bytes = 0usize;
    for message in history_messages {
        match message.role.as_str() {
            "system" | "developer" => continue,
            "user" | "assistant" => {
                let text = content_text(&message.content, &message.role)?;
                if text.len() > MAX_MESSAGE_BYTES {
                    return Err(format!(
                        "a {} message exceeds {MAX_MESSAGE_BYTES} bytes",
                        message.role
                    ));
                }
                history_bytes += text.len();
                if history_bytes > MAX_HISTORY_BYTES {
                    return Err(format!(
                        "history exceeds {MAX_HISTORY_BYTES} bytes"
                    ));
                }
                history.push((message.role.clone(), text));
            }
            other => return Err(format!("unsupported message role `{other}`")),
        }
    }
    Ok(ParsedRequest {
        history,
        user_message,
    })
}

fn content_text(content: &Option<Value>, role: &str) -> Result<String, String> {
    match content {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(text)) => Ok(text.clone()),
        Some(Value::Array(parts)) => {
            let mut out = String::new();
            for part in parts {
                let Some(object) = part.as_object() else {
                    return Err(format!("{role} message content parts must be objects"));
                };
                if object.get("type").and_then(Value::as_str) != Some("text") {
                    return Err(format!("{role} message content parts must be text"));
                }
                let Some(text) = object.get("text").and_then(Value::as_str) else {
                    return Err(format!("{role} text content parts need a text field"));
                };
                out.push_str(text);
            }
            Ok(out)
        }
        Some(_) => Err(format!("{role} message content must be a string or text parts")),
    }
}

struct CancelGuard {
    cancel: Arc<AtomicBool>,
    armed: bool,
}

impl CancelGuard {
    fn new(cancel: Arc<AtomicBool>) -> Self {
        Self {
            cancel,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for CancelGuard {
    fn drop(&mut self) {
        if self.armed {
            self.cancel.store(true, Ordering::SeqCst);
        }
    }
}

struct SpawnedTurn {
    rx: mpsc::UnboundedReceiver<TurnEvent>,
    guard: CancelGuard,
    turn_id: String,
    created: u64,
}

fn spawn_facade_turn(
    state: &Arc<AppState>,
    session_id: String,
    turn_id: String,
    message: String,
    created: u64,
    started: Instant,
) -> SpawnedTurn {
    let (tx, rx) = mpsc::unbounded_channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let guard = CancelGuard::new(cancel.clone());
    let task_cancel = cancel.clone();
    let cancel_for_emit = cancel;
    let agent = state.runtime.agent.clone();
    let task_session = session_id;
    let task_turn_id = turn_id.clone();
    tokio::spawn(async move {
        let emit: TurnEventFn = Arc::new(move |event| {
            if tx.send(event).is_err() {
                cancel_for_emit.store(true, Ordering::SeqCst);
            }
        });
        let _ = talk_pack::timing::scope_request_start(
            started,
            agent.run_turn_with_events(
                &task_session,
                &task_turn_id,
                &message,
                task_cancel,
                emit,
            ),
        )
        .await;
    });
    SpawnedTurn {
        rx,
        guard,
        turn_id,
        created,
    }
}

async fn non_stream_chat(
    state: &Arc<AppState>,
    session_id: String,
    turn_id: String,
    message: String,
    created: u64,
    started: Instant,
) -> Response {
    let mut turn = spawn_facade_turn(state, session_id, turn_id.clone(), message, created, started);
    loop {
        match turn.rx.recv().await {
            Some(TurnEvent::TurnCompleted { text, usage, .. }) => {
                turn.guard.disarm();
                let mut body = Map::new();
                body.insert("id".into(), json!(format!("chatcmpl-{}", turn.turn_id)));
                body.insert("object".into(), json!("chat.completion"));
                body.insert("created".into(), json!(turn.created));
                body.insert("model".into(), json!(MODEL_ID));
                body.insert(
                    "choices".into(),
                    json!([{
                        "index": 0,
                        "message": {
                            "role": "assistant",
                            "content": text,
                        },
                        "finish_reason": "stop",
                    }]),
                );
                if let Some(usage) = openai_usage_json(usage) {
                    body.insert("usage".into(), usage);
                }
                log_reply_sent(started, Some(&turn.turn_id), "completion");
                return Json(Value::Object(body)).into_response();
            }
            Some(TurnEvent::TurnFailed { code, message }) => {
                turn.guard.disarm();
                log_reply_sent(started, Some(&turn.turn_id), "error");
                return api_error(status_for_code(&code), &code, message);
            }
            Some(TurnEvent::TurnCancelled { reason }) => {
                turn.guard.disarm();
                log_reply_sent(started, Some(&turn.turn_id), "cancelled");
                return api_error(status_for_code("cancelled"), "cancelled", reason);
            }
            Some(_) => {}
            None => {
                turn.guard.disarm();
                log_reply_sent(started, Some(&turn.turn_id), "error");
                return api_error(
                    StatusCode::BAD_GATEWAY,
                    "upstream_error",
                    "turn ended without a terminal event",
                );
            }
        }
    }
}

fn chunk_event(
    turn_id: &str,
    created: u64,
    delta: Value,
    finish_reason: Option<&str>,
    usage: Option<Value>,
) -> Event {
    let mut body = Map::new();
    body.insert("id".into(), json!(format!("chatcmpl-{turn_id}")));
    body.insert("object".into(), json!("chat.completion.chunk"));
    body.insert("created".into(), json!(created));
    body.insert("model".into(), json!(MODEL_ID));
    body.insert(
        "choices".into(),
        json!([{
            "index": 0,
            "delta": delta,
            "finish_reason": finish_reason,
        }]),
    );
    if let Some(usage) = usage {
        body.insert("usage".into(), usage);
    }
    Event::default().data(Value::Object(body).to_string())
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
    usage: Option<Value>,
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
        Some("stop"),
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
            }
        })
        .to_string(),
    )
}

async fn stream_chat(
    state: &Arc<AppState>,
    session_id: String,
    turn_id: String,
    message: String,
    created: u64,
    started: Instant,
) -> Response {
    let mut turn = spawn_facade_turn(state, session_id, turn_id.clone(), message, created, started);
    let mut first_delta = None;
    let mut completed_without_delta = None;
    loop {
        match turn.rx.recv().await {
            Some(TurnEvent::TextDelta { delta }) => {
                first_delta = Some(delta);
                break;
            }
            Some(TurnEvent::TurnCompleted { text, usage, .. }) => {
                turn.guard.disarm();
                completed_without_delta = Some((text, openai_usage_json(usage)));
                break;
            }
            Some(TurnEvent::TurnFailed { code, message }) => {
                turn.guard.disarm();
                log_reply_sent(started, Some(&turn.turn_id), "error");
                return api_error(status_for_code(&code), &code, message);
            }
            Some(TurnEvent::TurnCancelled { reason }) => {
                turn.guard.disarm();
                log_reply_sent(started, Some(&turn.turn_id), "cancelled");
                return api_error(status_for_code("cancelled"), "cancelled", reason);
            }
            Some(_) => {}
            None => {
                turn.guard.disarm();
                log_reply_sent(started, Some(&turn.turn_id), "error");
                return api_error(
                    StatusCode::BAD_GATEWAY,
                    "upstream_error",
                    "turn ended without a terminal event",
                );
            }
        }
    }

    if let Some((text, usage)) = completed_without_delta {
        let mut sent_role = false;
        let mut items: Vec<Result<Event, Infallible>> = Vec::new();
        if !text.is_empty() {
            items.push(Ok(content_event(
                &turn.turn_id,
                turn.created,
                &text,
                &mut sent_role,
            )));
        }
        items.push(Ok(stop_event(
            &turn.turn_id,
            turn.created,
            &mut sent_role,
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
        rx: turn.rx,
        guard: turn.guard,
        turn_id: turn.turn_id,
        created: turn.created,
        first_delta,
        sent_role: false,
        phase: StreamPhase::Active,
    });
    Sse::new(stream).keep_alive(keep_alive()).into_response()
}

fn keep_alive() -> KeepAlive {
    KeepAlive::new()
        .interval(Duration::from_secs(HEARTBEAT_SECONDS))
        .text("heartbeat")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StreamPhase {
    Active,
    EmitDone,
    Finished,
}

struct ChatStreamState {
    rx: mpsc::UnboundedReceiver<TurnEvent>,
    guard: CancelGuard,
    turn_id: String,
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
                    &state.turn_id,
                    state.created,
                    &delta,
                    &mut state.sent_role,
                );
                return Some((Ok(event), state));
            }
            match state.rx.recv().await {
                Some(TurnEvent::TextDelta { delta }) => {
                    let event = content_event(
                        &state.turn_id,
                        state.created,
                        &delta,
                        &mut state.sent_role,
                    );
                    return Some((Ok(event), state));
                }
                Some(TurnEvent::TurnCompleted { usage, .. }) => {
                    state.guard.disarm();
                    let event = stop_event(
                        &state.turn_id,
                        state.created,
                        &mut state.sent_role,
                        openai_usage_json(usage),
                    );
                    state.phase = StreamPhase::EmitDone;
                    return Some((Ok(event), state));
                }
                Some(TurnEvent::TurnFailed { code, message }) => {
                    state.guard.disarm();
                    state.phase = StreamPhase::Finished;
                    return Some((Ok(error_event(&code, &message)), state));
                }
                Some(TurnEvent::TurnCancelled { reason }) => {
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
