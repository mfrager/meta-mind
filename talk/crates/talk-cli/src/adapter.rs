//! Loopback OpenAI adapter for Chabeau. It translates each request into one
//! canonical Talk turn and converts the response back to OpenAI chunks.

use std::collections::{HashSet, VecDeque};
use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::rejection::JsonRejection;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures::stream::{iter, unfold, Stream};
use serde_json::{json, Map, Value};
use talk_protocol::error::{status_for_code, ApiError, ErrorEnvelope, CANCELLED};
use talk_protocol::openai::{chat_chunk, chat_completion, OpenAiChatRequest};
use talk_protocol::result::Usage;
use talk_protocol::PromptMessage;

use crate::client::{
    unix_seconds, CanonicalClient, ClientError, ClientEvent, TurnRequest, TurnStream,
};

const MODEL_ID: &str = "talk";
const HEARTBEAT_SECONDS: u64 = 15;
const CLIENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// OpenAI loopback adapter over one canonical Talk server.
#[derive(Clone)]
pub struct Adapter {
    client: CanonicalClient,
    active: Arc<Mutex<HashSet<String>>>,
}

impl Adapter {
    #[must_use]
    pub fn new(client: CanonicalClient) -> Self {
        Self {
            client,
            active: Arc::new(Mutex::new(HashSet::new())),
        }
    }

    /// Build the loopback HTTP router. The adapter must only bind loopback.
    #[must_use]
    pub fn router(&self) -> Router {
        Router::new()
            .route("/v1/models", get(models))
            .route("/v1/chat/completions", post(chat_completions))
            .with_state(self.clone())
    }

    /// Bind the adapter on an ephemeral loopback port and serve it in the
    /// background. Call `shutdown` on every exit path.
    pub async fn bind(&self) -> Result<AdapterHandle, String> {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .map_err(|error| format!("cannot bind loopback adapter: {error}"))?;
        let addr = listener
            .local_addr()
            .map_err(|error| format!("cannot read adapter address: {error}"))?;
        if !addr.ip().is_loopback() {
            return Err(format!("refusing to bind adapter on non-loopback {addr}"));
        }
        let app = self.router();
        let task = tokio::spawn(async move {
            if let Err(error) = axum::serve(listener, app).await {
                eprintln!("talk-cli: adapter stopped: {error}");
            }
        });
        Ok(AdapterHandle {
            addr,
            url: format!("http://{addr}"),
            adapter: self.clone(),
            task: Some(task),
        })
    }

    /// Cancel every canonical turn that is still active.
    pub async fn cancel_all(&self) {
        let ids: Vec<String> = self
            .active
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .iter()
            .cloned()
            .collect();
        let futures = ids.iter().map(|request_id| {
            self.client
                .cancel_request(request_id, None, None, "session_shutdown")
        });
        let _ = futures::future::join_all(futures).await;
    }

    fn cancel_all_background(&self) {
        let ids: Vec<String> = self
            .active
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .iter()
            .cloned()
            .collect();
        if ids.is_empty() {
            return;
        }
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let client = self.client.clone();
        handle.spawn(async move {
            let futures = ids.iter().map(|request_id| {
                client.cancel_request(request_id, None, None, "session_shutdown")
            });
            let _ = futures::future::join_all(futures).await;
        });
    }

    fn insert_active(&self, request_id: &str) {
        self.active
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(request_id.to_string());
    }
}

/// Running adapter server with an ephemeral loopback address.
pub struct AdapterHandle {
    pub addr: SocketAddr,
    /// Base URL without `/v1`, for example `http://127.0.0.1:12345`.
    pub url: String,
    adapter: Adapter,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl AdapterHandle {
    /// Cancel active canonical turns and stop the adapter task.
    pub async fn shutdown(mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
        self.adapter.cancel_all().await;
    }
}

impl Drop for AdapterHandle {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
            self.adapter.cancel_all_background();
        }
    }
}

struct TurnGuard {
    client: CanonicalClient,
    active: Arc<Mutex<HashSet<String>>>,
    request_id: String,
    session_id: Option<String>,
    turn_id: Option<String>,
    armed: bool,
}

impl TurnGuard {
    fn new(adapter: &Adapter, request: &TurnRequest) -> Self {
        adapter.insert_active(&request.request_id);
        Self {
            client: adapter.client.clone(),
            active: adapter.active.clone(),
            request_id: request.request_id.clone(),
            session_id: request.session_id.clone(),
            turn_id: request.turn_id.clone(),
            armed: true,
        }
    }

    fn disarm(&mut self) {
        if self.armed {
            self.armed = false;
            self.active
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .remove(&self.request_id);
        }
    }

    fn disarm_shared(active: &Arc<Mutex<HashSet<String>>>, request_id: &str) {
        active
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(request_id);
    }
}

impl Drop for TurnGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        self.armed = false;
        Self::disarm_shared(&self.active, &self.request_id);
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let client = self.client.clone();
        let request_id = self.request_id.clone();
        let session_id = self.session_id.clone();
        let turn_id = self.turn_id.clone();
        handle.spawn(async move {
            let _ = client
                .cancel_request(
                    &request_id,
                    session_id.as_deref(),
                    turn_id.as_deref(),
                    "disconnected",
                )
                .await;
        });
    }
}

async fn models() -> Json<Value> {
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

async fn chat_completions(
    State(adapter): State<Adapter>,
    payload: Result<Json<Value>, JsonRejection>,
) -> Response {
    let value = match payload {
        Ok(Json(value)) => value,
        Err(rejection) => {
            return error_response(
                400,
                ApiError::new("invalid_request", rejection.body_text()),
                None,
            );
        }
    };
    let parsed = match OpenAiChatRequest::parse(&value) {
        Ok(parsed) => parsed,
        Err(error) => return api_error_response(error.status_code(), error, None),
    };

    let mut messages = parsed.history;
    messages.push(PromptMessage {
        role: "user".into(),
        content: parsed.user_message,
    });
    let mut request = adapter.client.new_turn(messages);
    request.stream = parsed.stream;
    request.metadata = Some(json!({
        "client": "talk-tui",
        "client_version": CLIENT_VERSION,
    }));

    if parsed.stream {
        stream_chat(adapter, request).await
    } else {
        complete_chat(adapter, request).await
    }
}

async fn complete_chat(adapter: Adapter, request: TurnRequest) -> Response {
    let mut guard = TurnGuard::new(&adapter, &request);
    let result = adapter.client.turn_complete(&request).await;
    guard.disarm();
    match result {
        Ok(result) => {
            let created = unix_seconds(&result.created_at);
            Json(chat_completion(
                &result.turn_id,
                created,
                MODEL_ID,
                &result.text,
                &result.finish_reason,
                result.usage,
            ))
            .into_response()
        }
        Err(error) => client_error_response(error, &request.request_id),
    }
}

async fn stream_chat(adapter: Adapter, request: TurnRequest) -> Response {
    let mut guard = TurnGuard::new(&adapter, &request);
    let mut stream = match adapter.client.turn_stream(&request).await {
        Ok(stream) => stream,
        Err(error) => {
            guard.disarm();
            return client_error_response(error, &request.request_id);
        }
    };
    let mut created = unix_seconds("");
    let mut turn_id = request.turn_id.clone().unwrap_or_default();
    let mut first_delta = None;
    let mut completed_without_delta = None;

    loop {
        match stream.next_event().await {
            Ok(Some(ClientEvent::Started {
                created_at,
                turn_id: started_turn,
                ..
            })) => {
                created = unix_seconds(&created_at);
                turn_id = started_turn;
            }
            Ok(Some(ClientEvent::TextDelta { delta, .. })) => {
                first_delta = Some(delta);
                break;
            }
            Ok(Some(ClientEvent::ToolStarted { .. }))
            | Ok(Some(ClientEvent::ToolFinished { .. })) => {}
            Ok(Some(ClientEvent::Completed(result))) => {
                completed_without_delta = Some(result);
                break;
            }
            Ok(Some(ClientEvent::Failed(error))) => {
                guard.disarm();
                return api_error_response(
                    status_for_code(&error.code),
                    error,
                    Some(request.request_id.clone()),
                );
            }
            Ok(Some(ClientEvent::Cancelled { reason })) => {
                guard.disarm();
                return api_error_response(
                    status_for_code(CANCELLED),
                    ApiError {
                        code: CANCELLED.into(),
                        message: reason,
                        retryable: false,
                        retry_after_ms: None,
                        details: None,
                    },
                    Some(request.request_id.clone()),
                );
            }
            Ok(None) => {
                guard.disarm();
                return error_response(
                    502,
                    ApiError::new(
                        "upstream_error",
                        "canonical stream ended before a terminal event",
                    ),
                    Some(request.request_id.clone()),
                );
            }
            Err(error) => {
                guard.disarm();
                return client_error_response(error, &request.request_id);
            }
        }
    }

    if let Some(result) = completed_without_delta {
        guard.disarm();
        let mut sent_role = false;
        let mut items: Vec<Result<Event, Infallible>> = Vec::new();
        if !result.text.is_empty() {
            items.push(Ok(content_event(
                &result.turn_id,
                created,
                &result.text,
                &mut sent_role,
            )));
        }
        items.push(Ok(stop_event(
            &result.turn_id,
            created,
            &mut sent_role,
            &result.finish_reason,
            result.usage,
        )));
        items.push(Ok(done_event()));
        return Sse::new(iter(items))
            .keep_alive(keep_alive())
            .into_response();
    }

    let state = AdapterStreamState {
        stream,
        guard,
        created,
        turn_id,
        first_delta,
        sent_role: false,
        pending: VecDeque::new(),
        done: false,
    };
    Sse::new(adapter_event_stream(state))
        .keep_alive(keep_alive())
        .into_response()
}

struct AdapterStreamState {
    stream: TurnStream,
    guard: TurnGuard,
    created: u64,
    turn_id: String,
    first_delta: Option<String>,
    sent_role: bool,
    pending: VecDeque<Event>,
    done: bool,
}

fn adapter_event_stream(
    state: AdapterStreamState,
) -> impl Stream<Item = Result<Event, Infallible>> {
    unfold(state, |mut state| async move {
        loop {
            if let Some(event) = state.pending.pop_front() {
                return Some((Ok(event), state));
            }
            if state.done {
                return None;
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
            match state.stream.next_event().await {
                Ok(Some(ClientEvent::Started {
                    created_at,
                    turn_id,
                    ..
                })) => {
                    state.created = unix_seconds(&created_at);
                    state.turn_id = turn_id;
                }
                Ok(Some(ClientEvent::TextDelta { delta, .. })) => {
                    let event = content_event(
                        &state.turn_id,
                        state.created,
                        &delta,
                        &mut state.sent_role,
                    );
                    return Some((Ok(event), state));
                }
                Ok(Some(ClientEvent::ToolStarted { .. }))
                | Ok(Some(ClientEvent::ToolFinished { .. })) => {}
                Ok(Some(ClientEvent::Completed(result))) => {
                    state.guard.disarm();
                    let stop = stop_event(
                        &state.turn_id,
                        state.created,
                        &mut state.sent_role,
                        &result.finish_reason,
                        result.usage,
                    );
                    state.pending.push_back(done_event());
                    state.done = true;
                    return Some((Ok(stop), state));
                }
                Ok(Some(ClientEvent::Failed(error))) => {
                    state.guard.disarm();
                    state.done = true;
                    return Some((Ok(stream_error_event(&error)), state));
                }
                Ok(Some(ClientEvent::Cancelled { reason })) => {
                    state.guard.disarm();
                    state.done = true;
                    let error = ApiError {
                        code: CANCELLED.into(),
                        message: reason,
                        retryable: false,
                        retry_after_ms: None,
                        details: None,
                    };
                    return Some((Ok(stream_error_event(&error)), state));
                }
                Ok(None) => {
                    state.guard.disarm();
                    state.done = true;
                    let error = ApiError::new(
                        "upstream_error",
                        "canonical stream ended before a terminal event",
                    );
                    return Some((Ok(stream_error_event(&error)), state));
                }
                Err(error) => {
                    state.guard.disarm();
                    state.done = true;
                    let (_, error) = client_error_to_api(error);
                    return Some((Ok(stream_error_event(&error)), state));
                }
            }
        }
    })
}

fn content_event(turn_id: &str, created: u64, text: &str, sent_role: &mut bool) -> Event {
    let mut delta = Map::new();
    if !*sent_role {
        delta.insert("role".into(), json!("assistant"));
        *sent_role = true;
    }
    delta.insert("content".into(), json!(text));
    Event::default().data(
        chat_chunk(turn_id, created, MODEL_ID, Value::Object(delta), None, None).to_string(),
    )
}

fn stop_event(
    turn_id: &str,
    created: u64,
    sent_role: &mut bool,
    finish_reason: &str,
    usage: Option<Usage>,
) -> Event {
    let mut delta = Map::new();
    if !*sent_role {
        delta.insert("role".into(), json!("assistant"));
        *sent_role = true;
    }
    Event::default().data(
        chat_chunk(
            turn_id,
            created,
            MODEL_ID,
            Value::Object(delta),
            Some(finish_reason),
            usage,
        )
        .to_string(),
    )
}

fn done_event() -> Event {
    Event::default().data("[DONE]")
}

fn stream_error_event(error: &ApiError) -> Event {
    let mut body = Map::new();
    body.insert("code".into(), json!(error.code));
    body.insert("message".into(), json!(error.message));
    body.insert("retryable".into(), json!(error.retryable));
    if let Some(retry_after_ms) = error.retry_after_ms {
        body.insert("retry_after_ms".into(), json!(retry_after_ms));
    }
    Event::default().data(json!({"error": Value::Object(body)}).to_string())
}

fn keep_alive() -> KeepAlive {
    KeepAlive::new()
        .interval(Duration::from_secs(HEARTBEAT_SECONDS))
        .text("heartbeat")
}

fn client_error_to_api(error: ClientError) -> (u16, ApiError) {
    match error {
        ClientError::Api { status, error, .. } => (status, error),
        ClientError::Incomplete { .. } => (
            502,
            ApiError {
                code: "incomplete_stream".into(),
                message: "canonical stream ended before a terminal event".into(),
                retryable: false,
                retry_after_ms: None,
                details: None,
            },
        ),
        ClientError::Validation(message) => (
            502,
            ApiError::new("upstream_error", format!("invalid canonical response: {message}")),
        ),
        ClientError::Network(message) => (503, ApiError::new("unavailable", message)),
        ClientError::Timeout => (
            504,
            ApiError::new("timeout", "canonical request timed out"),
        ),
    }
}

fn client_error_response(error: ClientError, request_id: &str) -> Response {
    let (status, error) = client_error_to_api(error);
    api_error_response(status, error, Some(request_id.to_string()))
}

fn api_error_response(status: u16, error: ApiError, request_id: Option<String>) -> Response {
    let status =
        StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (
        status,
        Json(ErrorEnvelope::new(error, request_id)),
    )
        .into_response()
}

fn error_response(status: u16, error: ApiError, request_id: Option<String>) -> Response {
    api_error_response(status, error, request_id)
}
