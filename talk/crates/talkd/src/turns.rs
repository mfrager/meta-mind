//! Turns: shared live turn state, native routes, replay, cancellation, and idempotency.

use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{SecondsFormat, Utc};
use futures::stream::{unfold, Stream};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use talk_pack::{AgentTurnInput, PromptMessage as PackPromptMessage, TalkRuntime, TurnEvent, TurnEventFn};
use talk_protocol::error::default_retryable;
use talk_protocol::{is_lowercase_ulid, validate_request, Input, RawRequest, Usage as ProtocolUsage};
use tokio::sync::watch;

use crate::{api_error, AppState};

const MAX_MESSAGE_BYTES: usize = 32 * 1024;
pub(crate) const REPLAY_RETENTION: Duration = Duration::from_secs(60);
const HEARTBEAT_SECONDS: u64 = 15;
const MAX_REPLAY_EVENTS: usize = 4096;

#[derive(Debug, Clone)]
pub(crate) struct LiveEvent {
    pub id: u64,
    pub event: TurnEvent,
    pub seq: Option<u64>,
    pub delta_count: u64,
}

#[derive(Default)]
struct TurnInner {
    events: Vec<LiveEvent>,
    next_id: u64,
    next_seq: u64,
    delta_count: u64,
    terminal: bool,
    finished_at: Option<Instant>,
}

/// One live or recently finished turn with its bounded replay buffer.
pub(crate) struct TurnState {
    pub request_id: String,
    pub session_id: String,
    pub turn_id: String,
    pub model: String,
    pub created_at: String,
    pub cancel: Arc<AtomicBool>,
    cancel_reason: Mutex<Option<String>>,
    inner: Mutex<TurnInner>,
    watch: watch::Sender<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TurnStatus {
    Active,
    Completed,
    Failed,
    Cancelled,
}

impl TurnStatus {
    #[must_use]
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            TurnStatus::Active => "running",
            TurnStatus::Completed => "completed",
            TurnStatus::Failed => "failed",
            TurnStatus::Cancelled => "cancelled",
        }
    }
}

impl TurnState {
    pub(crate) fn new(
        request_id: String,
        session_id: String,
        turn_id: String,
        model: String,
        cancel: Arc<AtomicBool>,
    ) -> Self {
        let (watch, _) = watch::channel(0u64);
        Self {
            request_id,
            session_id,
            turn_id,
            model,
            created_at: now_rfc3339(),
            cancel,
            cancel_reason: Mutex::new(None),
            inner: Mutex::new(TurnInner {
                next_id: 1,
                ..TurnInner::default()
            }),
            watch,
        }
    }

    fn lock_inner(&self) -> MutexGuard<'_, TurnInner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Append one event and wake every waiting subscriber.
    pub(crate) fn push(&self, event: TurnEvent) {
        let mut inner = self.lock_inner();
        let id = inner.next_id;
        inner.next_id += 1;
        let terminal = is_terminal(&event);
        let (seq, delta_count) = match &event {
            TurnEvent::TextDelta { .. } => {
                let seq = inner.next_seq;
                inner.next_seq += 1;
                inner.delta_count += 1;
                (Some(seq), inner.delta_count)
            }
            TurnEvent::TurnCompleted { .. } => (None, inner.delta_count),
            _ => (None, inner.delta_count),
        };
        if inner.events.len() >= MAX_REPLAY_EVENTS {
            inner.events.remove(0);
        }
        inner.events.push(LiveEvent {
            id,
            event,
            seq,
            delta_count,
        });
        if terminal {
            inner.terminal = true;
            inner.finished_at = Some(Instant::now());
        }
        let version = id;
        drop(inner);
        let _ = self.watch.send(version);
    }

    pub(crate) fn set_cancel_reason(&self, reason: &str) {
        let mut slot = self
            .cancel_reason
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if slot.is_none() {
            *slot = Some(reason.to_string());
        }
    }

    pub(crate) fn cancel_with_reason(&self, reason: &str) {
        self.set_cancel_reason(reason);
        self.cancel.store(true, Ordering::SeqCst);
    }

    pub(crate) fn cancel_reason(&self) -> Option<String> {
        self.cancel_reason
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub(crate) fn events_snapshot(&self) -> Vec<LiveEvent> {
        self.lock_inner().events.clone()
    }

    pub(crate) fn terminal_event(&self) -> Option<LiveEvent> {
        self.lock_inner()
            .events
            .iter()
            .rev()
            .find(|live| is_terminal(&live.event))
            .cloned()
    }

    pub(crate) fn status(&self) -> TurnStatus {
        match self.terminal_event().map(|live| live.event) {
            Some(TurnEvent::TurnCompleted { .. }) => TurnStatus::Completed,
            Some(TurnEvent::TurnFailed { .. }) => TurnStatus::Failed,
            Some(TurnEvent::TurnCancelled { .. }) => TurnStatus::Cancelled,
            _ => TurnStatus::Active,
        }
    }

    pub(crate) fn subscribe(&self) -> watch::Receiver<u64> {
        self.watch.subscribe()
    }

    pub(crate) fn next_event_after(&self, cursor: u64) -> Option<LiveEvent> {
        self.lock_inner()
            .events
            .iter()
            .find(|live| live.id > cursor)
            .cloned()
    }

    pub(crate) fn is_terminal(&self) -> bool {
        self.lock_inner().terminal
    }

    pub(crate) fn earliest_event_id(&self) -> Option<u64> {
        self.lock_inner().events.first().map(|live| live.id)
    }

    pub(crate) async fn wait_terminal(&self) -> Vec<LiveEvent> {
        let mut rx = self.subscribe();
        loop {
            if self.is_terminal() {
                return self.events_snapshot();
            }
            if rx.changed().await.is_err() {
                return self.events_snapshot();
            }
        }
    }
}

pub(crate) fn is_terminal(event: &TurnEvent) -> bool {
    matches!(
        event,
        TurnEvent::TurnCompleted { .. }
            | TurnEvent::TurnFailed { .. }
            | TurnEvent::TurnCancelled { .. }
    )
}

/// Cancel the turn on drop unless the caller disarms the guard.
pub(crate) struct InlineCancelGuard {
    turn: Arc<TurnState>,
    armed: bool,
    reason: String,
}

impl InlineCancelGuard {
    pub(crate) fn new(turn: Arc<TurnState>, reason: &str) -> Self {
        Self {
            turn,
            armed: true,
            reason: reason.to_string(),
        }
    }

    pub(crate) fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for InlineCancelGuard {
    fn drop(&mut self) {
        if self.armed {
            self.turn.cancel_with_reason(&self.reason);
        }
    }
}

/// Wait for the next event after `cursor`, or return None at terminal/closed.
pub(crate) async fn next_event(
    turn: &TurnState,
    rx: &mut watch::Receiver<u64>,
    cursor: &mut u64,
) -> Option<LiveEvent> {
    loop {
        if let Some(live) = turn.next_event_after(*cursor) {
            *cursor = live.id;
            return Some(live);
        }
        if turn.is_terminal() {
            return None;
        }
        if rx.changed().await.is_err() {
            return None;
        }
    }
}

#[derive(Debug)]
pub(crate) enum StartTurnError {
    TurnInProgress(String),
    RequestConflict(String),
    TurnConflict(String),
}

/// Insert one turn into the shared table with duplicate and busy checks.
pub(crate) fn create_turn(
    state: &Arc<AppState>,
    request_id: String,
    turn_id: String,
    session_id: String,
) -> Result<Arc<TurnState>, StartTurnError> {
    let mut table = state.lock_turns();
    table.cleanup_and_clear_busy();
    if let Some(busy) = table.busy_turn(&session_id) {
        return Err(StartTurnError::TurnInProgress(busy.to_string()));
    }
    if table.request_exists(&request_id) {
        return Err(StartTurnError::RequestConflict(request_id));
    }
    if table.turn_id_exists(&turn_id) {
        return Err(StartTurnError::TurnConflict(turn_id));
    }
    let turn = Arc::new(TurnState::new(
        request_id,
        session_id,
        turn_id,
        state.runtime.model.clone(),
        Arc::new(AtomicBool::new(false)),
    ));
    table.insert(turn.clone());
    Ok(turn)
}

#[derive(Debug, Clone)]
pub(crate) struct IdempotencyEntry {
    pub request_id: String,
    pub key: Option<String>,
    pub body_hash: u64,
    pub turn_id: String,
}

#[derive(Default)]
pub(crate) struct TurnTable {
    turns: HashMap<String, Arc<TurnState>>,
    requests: HashMap<String, String>,
    idempotency_keys: HashMap<String, IdempotencyEntry>,
    idempotency_requests: HashMap<String, IdempotencyEntry>,
    busy: HashMap<String, String>,
}

impl TurnTable {
    fn cleanup_expired(&mut self) {
        let now = Instant::now();
        self.turns.retain(|_, turn| {
            let inner = turn.lock_inner();
            !matches!(
                inner.finished_at,
                Some(finished) if now.duration_since(finished) >= REPLAY_RETENTION
            )
        });
        let live: std::collections::HashSet<String> = self.turns.keys().cloned().collect();
        self.requests.retain(|_, turn_id| live.contains(turn_id));
        self.idempotency_keys
            .retain(|_, entry| live.contains(&entry.turn_id));
        self.idempotency_requests
            .retain(|_, entry| live.contains(&entry.turn_id));
    }

    pub(crate) fn busy_turn(&self, session_id: &str) -> Option<&str> {
        self.busy.get(session_id).map(String::as_str)
    }

    pub(crate) fn insert(&mut self, turn: Arc<TurnState>) {
        self.busy
            .insert(turn.session_id.clone(), turn.turn_id.clone());
        self.requests
            .insert(turn.request_id.clone(), turn.turn_id.clone());
        self.turns.insert(turn.turn_id.clone(), turn);
    }

    pub(crate) fn register_idempotency(&mut self, entry: IdempotencyEntry) {
        if let Some(key) = &entry.key {
            self.idempotency_keys.insert(key.clone(), entry.clone());
        }
        self.idempotency_requests
            .insert(entry.request_id.clone(), entry);
    }

    pub(crate) fn idempotency_by_key(&self, key: &str) -> Option<&IdempotencyEntry> {
        self.idempotency_keys.get(key)
    }

    pub(crate) fn idempotency_by_request(&self, request_id: &str) -> Option<&IdempotencyEntry> {
        self.idempotency_requests.get(request_id)
    }

    pub(crate) fn request_exists(&self, request_id: &str) -> bool {
        self.requests.contains_key(request_id)
    }

    pub(crate) fn turn_id_exists(&self, turn_id: &str) -> bool {
        self.turns.contains_key(turn_id)
    }

    pub(crate) fn turn_by_request(&mut self, request_id: &str) -> Option<Arc<TurnState>> {
        self.cleanup_expired();
        self.requests
            .get(request_id)
            .and_then(|turn_id| self.turns.get(turn_id))
            .cloned()
    }

    pub(crate) fn turn_by_id(&mut self, turn_id: &str) -> Option<Arc<TurnState>> {
        self.cleanup_expired();
        self.turns.get(turn_id).cloned()
    }

    pub(crate) fn cancel_all(&mut self) {
        for turn in self.turns.values() {
            turn.cancel.store(true, Ordering::SeqCst);
        }
    }

    pub(crate) fn clear_busy(&mut self, session_id: &str, turn_id: &str) {
        if self.busy.get(session_id).map(String::as_str) == Some(turn_id) {
            self.busy.remove(session_id);
        }
    }

    fn get(&mut self, session_id: &str, turn_id: &str) -> Option<Arc<TurnState>> {
        self.cleanup_expired();
        self.turns
            .get(turn_id)
            .filter(|turn| turn.session_id == session_id)
            .cloned()
    }

    fn remove_finished(&mut self, session_id: &str, turn_id: &str) {
        let removable = self
            .turns
            .get(turn_id)
            .is_some_and(|turn| turn.session_id == session_id && turn.lock_inner().terminal);
        if removable {
            self.turns.remove(turn_id);
            self.requests.retain(|_, value| value != turn_id);
            self.idempotency_keys
                .retain(|_, entry| entry.turn_id != turn_id);
            self.idempotency_requests
                .retain(|_, entry| entry.turn_id != turn_id);
        }
    }

    fn clear_finished_busy(&mut self) {
        let finished: Vec<(String, String)> = self
            .turns
            .iter()
            .filter(|(_, turn)| turn.lock_inner().terminal)
            .map(|(turn_id, turn)| (turn.session_id.clone(), turn_id.clone()))
            .collect();
        for (session_id, turn_id) in finished {
            self.clear_busy(&session_id, &turn_id);
        }
    }

    pub(crate) fn cleanup_and_clear_busy(&mut self) {
        self.cleanup_expired();
        self.clear_finished_busy();
    }
}

#[must_use]
pub(crate) fn now_rfc3339() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

#[derive(Debug, Deserialize)]
struct NativeMessageRequest {
    message: String,
    #[serde(default)]
    request_id: Option<String>,
    #[serde(default)]
    turn_id: Option<String>,
}

struct NativeTurnParsed {
    input: AgentTurnInput,
    request_id: Option<String>,
    turn_id: Option<String>,
}

fn parse_native_turn(
    value: Value,
    session_id: &str,
    max_tokens_limit: u32,
) -> Result<NativeTurnParsed, String> {
    if !value.is_object() {
        return Err("request body must be an object".into());
    }
    if value.get("messages").is_some() {
        if value.get("message").is_some() {
            return Err("send exactly one of `messages` or `message`".into());
        }
        let mut raw: RawRequest = serde_json::from_value(value).map_err(|error| error.to_string())?;
        if let Some(body_session) = &raw.session_id {
            if body_session != session_id {
                return Err("session_id must match the path".into());
            }
        }
        raw.session_id = Some(session_id.to_string());
        let validated = validate_request(&raw).map_err(|error| error.message)?;
        let Input::Messages(messages) = validated.input else {
            return Err("messages is required".into());
        };
        let mut messages = messages;
        let user_message = messages
            .pop()
            .map(|message| message.content)
            .unwrap_or_default();
        let history = messages
            .into_iter()
            .map(|message| PackPromptMessage {
                role: message.role,
                content: message.content,
                tool_call_id: None,
                tool_name: None,
            })
            .collect::<Vec<_>>();
        let generation = validated.generation;
        return Ok(NativeTurnParsed {
            input: AgentTurnInput {
                message: user_message,
                history: Some(history),
                max_tokens: generation
                    .and_then(|options| options.max_tokens)
                    .map(|max_tokens| max_tokens.min(max_tokens_limit)),
                temperature: generation.and_then(|options| options.temperature),
            },
            request_id: validated.request_id,
            turn_id: validated.turn_id,
        });
    }

    let request: NativeMessageRequest =
        serde_json::from_value(value).map_err(|error| error.to_string())?;
    if request.message.trim().is_empty() {
        return Err("message must not be empty".into());
    }
    if request.message.len() > MAX_MESSAGE_BYTES {
        return Err(format!("message exceeds {MAX_MESSAGE_BYTES} bytes"));
    }
    if let Some(value) = &request.request_id {
        if !is_lowercase_ulid(value) {
            return Err("request_id must be a lowercase ULID".into());
        }
    }
    if let Some(value) = &request.turn_id {
        if !is_lowercase_ulid(value) {
            return Err("turn_id must be a lowercase ULID".into());
        }
    }
    Ok(NativeTurnParsed {
        input: AgentTurnInput::message(request.message),
        request_id: request.request_id,
        turn_id: request.turn_id,
    })
}

pub(crate) async fn create_session(State(state): State<Arc<AppState>>) -> Response {
    match state.runtime.history.create_session() {
        Ok(session_id) => (
            StatusCode::CREATED,
            Json(json!({ "session_id": session_id })),
        )
            .into_response(),
        Err(error) => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "backend_error",
            error.to_string(),
        ),
    }
}

pub(crate) async fn start_turn(
    State(state): State<Arc<AppState>>,
    Path(session_id): Path<String>,
    payload: Result<Json<Value>, JsonRejection>,
) -> Response {
    let started = Instant::now();
    talk_pack::timing::log_at(
        started,
        "request received",
        format!("path=/v1/sessions/{session_id}/turns"),
    );
    let Json(value) = match payload {
        Ok(value) => value,
        Err(rejection) => {
            return api_error(StatusCode::BAD_REQUEST, "bad_request", rejection.body_text());
        }
    };
    let parsed = match parse_native_turn(
        value,
        &session_id,
        state.config.llm.max_tokens,
    ) {
        Ok(parsed) => parsed,
        Err(message) => {
            return api_error(StatusCode::BAD_REQUEST, "bad_request", message);
        }
    };

    match state.runtime.history.session_exists(&session_id) {
        Ok(true) => {}
        Ok(false) => {
            return api_error(
                StatusCode::NOT_FOUND,
                "not_found",
                format!("session {session_id} not found"),
            );
        }
        Err(error) => {
            return api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "backend_error",
                error.to_string(),
            );
        }
    }

    let request_id = parsed
        .request_id
        .unwrap_or_else(|| state.next_id());
    let turn_id = parsed.turn_id.unwrap_or_else(|| state.next_id());
    let turn = match create_turn(&state, request_id, turn_id, session_id.clone()) {
        Ok(turn) => turn,
        Err(StartTurnError::TurnInProgress(busy)) => {
            return api_error(
                StatusCode::CONFLICT,
                "turn_in_progress",
                format!("session {session_id} already runs turn {busy}"),
            );
        }
        Err(StartTurnError::RequestConflict(request_id)) => {
            return api_error(
                StatusCode::CONFLICT,
                "request_conflict",
                format!("request_id {request_id} is already in use"),
            );
        }
        Err(StartTurnError::TurnConflict(turn_id)) => {
            return api_error(
                StatusCode::CONFLICT,
                "request_conflict",
                format!("turn_id {turn_id} is already in use"),
            );
        }
    };

    let turn_id = turn.turn_id.clone();
    let request_id = turn.request_id.clone();
    let events_url = format!("/v1/sessions/{session_id}/turns/{turn_id}/events");

    spawn_turn(&state, turn, parsed.input);

    talk_pack::timing::log_at(
        started,
        "reply sent",
        format!("path=/v1/sessions/{session_id}/turns kind=accepted turn={turn_id}"),
    );
    (
        StatusCode::ACCEPTED,
        Json(json!({
            "request_id": request_id,
            "session_id": session_id,
            "turn_id": turn_id,
            "status": "accepted",
            "events_url": events_url,
        })),
    )
        .into_response()
}

/// Spawn the agent loop for one already-inserted turn.
pub(crate) fn spawn_turn(state: &Arc<AppState>, turn: Arc<TurnState>, input: AgentTurnInput) {
    let runtime: Arc<TalkRuntime> = state.runtime.clone();
    let weak_state = Arc::downgrade(state);
    let weak_for_emit = Arc::downgrade(state);
    let session_for_emit = turn.session_id.clone();
    let turn_for_emit = turn.clone();
    let turn_id_for_emit = turn.turn_id.clone();
    let turn_id_for_task = turn.turn_id.clone();
    let session_for_task = turn.session_id.clone();
    let cancel = turn.cancel.clone();
    let started = Instant::now();
    tokio::spawn(async move {
        let emit: TurnEventFn = Arc::new(move |event| {
            let terminal = is_terminal(&event);
            turn_for_emit.push(event);
            if terminal {
                if let Some(state) = weak_for_emit.upgrade() {
                    state.finish_turn(&session_for_emit, &turn_id_for_emit);
                }
            }
        });
        let _ = talk_pack::timing::scope_request_start(
            started,
            runtime.agent.run_turn_with_input(
                &session_for_task,
                &turn_id_for_task,
                input,
                cancel,
                emit,
            ),
        )
        .await;
        drop(runtime);
        if let Some(state) = weak_state.upgrade() {
            state.finish_turn(&session_for_task, &turn_id_for_task);
        }
        tokio::time::sleep(REPLAY_RETENTION).await;
        if let Some(state) = weak_state.upgrade() {
            state
                .lock_turns()
                .remove_finished(&session_for_task, &turn_id_for_task);
        }
    });
}

pub(crate) async fn turn_events(
    State(state): State<Arc<AppState>>,
    Path((session_id, turn_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let last_event_id = match headers.get("last-event-id") {
        None => 0,
        Some(value) => match value
            .to_str()
            .ok()
            .and_then(|text| text.trim().parse::<u64>().ok())
        {
            Some(id) => id,
            None => {
                return api_error(
                    StatusCode::BAD_REQUEST,
                    "bad_request",
                    "Last-Event-ID must be a non-negative integer",
                );
            }
        },
    };
    let turn = match state.lock_turns().get(&session_id, &turn_id) {
        Some(turn) => turn,
        None => {
            return api_error(
                StatusCode::NOT_FOUND,
                "not_found",
                format!("turn {turn_id} in session {session_id} not found"),
            );
        }
    };
    if has_replay_gap(&turn, last_event_id) {
        return api_error(
            StatusCode::CONFLICT,
            "request_conflict",
            "requested replay point is older than the retained window",
        );
    }
    let stream = native_event_stream(turn, last_event_id);
    Sse::new(stream)
        .keep_alive(
            KeepAlive::new()
                .interval(Duration::from_secs(HEARTBEAT_SECONDS))
                .text("heartbeat"),
        )
        .into_response()
}

pub(crate) fn has_replay_gap(turn: &TurnState, last_event_id: u64) -> bool {
    if last_event_id == 0 {
        return false;
    }
    turn.earliest_event_id()
        .is_some_and(|earliest| earliest > last_event_id.saturating_add(1))
}

pub(crate) async fn cancel_turn(
    State(state): State<Arc<AppState>>,
    Path((session_id, turn_id)): Path<(String, String)>,
) -> Response {
    let turn = match state.lock_turns().get(&session_id, &turn_id) {
        Some(turn) => turn,
        None => {
            return api_error(
                StatusCode::NOT_FOUND,
                "not_found",
                format!("turn {turn_id} in session {session_id} not found"),
            );
        }
    };
    turn.cancel_with_reason("user_stop");
    (
        StatusCode::ACCEPTED,
        Json(json!({
            "turn_id": turn.turn_id,
            "status": "cancelling",
        })),
    )
        .into_response()
}

struct NativeStreamState {
    turn: Arc<TurnState>,
    rx: watch::Receiver<u64>,
    cursor: u64,
    done: bool,
}

fn native_event_stream(
    turn: Arc<TurnState>,
    last_event_id: u64,
) -> impl Stream<Item = Result<Event, Infallible>> {
    let rx = turn.subscribe();
    unfold(
        NativeStreamState {
            turn,
            rx,
            cursor: last_event_id,
            done: false,
        },
        |mut state| async move {
            loop {
                if state.done {
                    return None;
                }
                let next = state.turn.next_event_after(state.cursor);
                if let Some(live) = next {
                    state.cursor = live.id;
                    state.done = is_terminal(&live.event);
                    let event = native_sse_event(&state.turn, &live);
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

fn native_sse_event(turn: &TurnState, live: &LiveEvent) -> Event {
    Event::default()
        .id(live.id.to_string())
        .event(live.event.name())
        .data(native_event_data(turn, live).to_string())
}

fn native_event_data(turn: &TurnState, live: &LiveEvent) -> Value {
    match &live.event {
        TurnEvent::TurnStarted {
            session_id,
            turn_id,
        } => json!({
            "request_id": turn.request_id,
            "session_id": session_id,
            "turn_id": turn_id,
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
        TurnEvent::TurnCompleted {
            text,
            finish_reason,
            steps,
            usage,
        } => {
            let mut data = Map::new();
            data.insert("request_id".into(), json!(turn.request_id));
            data.insert("session_id".into(), json!(turn.session_id));
            data.insert("turn_id".into(), json!(turn.turn_id));
            data.insert("model".into(), json!(turn.model));
            data.insert("created_at".into(), json!(turn.created_at));
            data.insert("text".into(), json!(text));
            data.insert("finish_reason".into(), json!(finish_reason));
            data.insert("steps".into(), json!(steps));
            data.insert("delta_count".into(), json!(live.delta_count));
            if let Some(usage) = usage {
                let usage = ProtocolUsage::from_counts(usage.tokens_in, usage.tokens_out);
                if let Ok(value) = serde_json::to_value(usage) {
                    data.insert("usage".into(), value);
                }
            }
            Value::Object(data)
        }
        TurnEvent::TurnFailed { code, message } => json!({
            "code": code,
            "message": message,
            "retryable": default_retryable(code),
        }),
        TurnEvent::TurnCancelled { reason } => {
            let reason = turn.cancel_reason().unwrap_or_else(|| reason.clone());
            json!({ "reason": reason })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_buffer_overflow_drops_oldest_events_and_keeps_terminal() {
        let turn = TurnState::new(
            "request".into(),
            "session".into(),
            "turn".into(),
            "model".into(),
            Arc::new(AtomicBool::new(false)),
        );
        let overflow = 5usize;
        for index in 0..(MAX_REPLAY_EVENTS + overflow) {
            turn.push(TurnEvent::TextDelta {
                delta: format!("delta-{index}"),
            });
        }

        {
            let inner = turn.lock_inner();
            assert_eq!(inner.events.len(), MAX_REPLAY_EVENTS);
            assert_eq!(inner.events.first().unwrap().id, overflow as u64 + 1);
            assert_eq!(
                inner.events.last().unwrap().id,
                (MAX_REPLAY_EVENTS + overflow) as u64
            );
            assert_eq!(inner.next_id, (MAX_REPLAY_EVENTS + overflow) as u64 + 1);
            assert!(!inner.terminal);
        }

        turn.push(TurnEvent::TurnCompleted {
            text: "done".into(),
            finish_reason: "stop".into(),
            steps: 1,
            usage: None,
        });
        let inner = turn.lock_inner();
        assert!(inner.terminal);
        assert_eq!(inner.events.len(), MAX_REPLAY_EVENTS);
        assert_eq!(
            inner.events.last().unwrap().id,
            (MAX_REPLAY_EVENTS + overflow + 1) as u64
        );
        assert_eq!(inner.events.last().unwrap().event.name(), "turn.completed");
        assert_eq!(inner.events.last().unwrap().delta_count, 4101);
    }

    #[test]
    fn finished_turns_and_idempotency_entries_expire_after_retention() {
        let mut table = TurnTable::default();
        let turn = Arc::new(TurnState::new(
            "request".into(),
            "session".into(),
            "turn".into(),
            "model".into(),
            Arc::new(AtomicBool::new(false)),
        ));
        turn.push(TurnEvent::TurnCompleted {
            text: "done".into(),
            finish_reason: "stop".into(),
            steps: 1,
            usage: None,
        });
        table.insert(turn.clone());
        table.register_idempotency(IdempotencyEntry {
            request_id: "request".into(),
            key: Some("key".into()),
            body_hash: 42,
            turn_id: "turn".into(),
        });
        table.cleanup_and_clear_busy();
        assert!(table.turn_by_request("request").is_some());
        assert!(table.idempotency_by_key("key").is_some());
        assert!(table.idempotency_by_request("request").is_some());

        {
            let mut inner = turn.lock_inner();
            inner.finished_at = Some(Instant::now() - (REPLAY_RETENTION + Duration::from_secs(1)));
        }
        table.cleanup_and_clear_busy();
        assert!(table.turn_by_request("request").is_none());
        assert!(table.idempotency_by_key("key").is_none());
        assert!(table.idempotency_by_request("request").is_none());
        assert!(!table.request_exists("request"));
        assert!(!table.turn_id_exists("turn"));
    }

    #[test]
    fn replay_gap_detects_events_dropped_from_the_front() {
        let turn = TurnState::new(
            "request".into(),
            "session".into(),
            "turn".into(),
            "model".into(),
            Arc::new(AtomicBool::new(false)),
        );
        for index in 0..(MAX_REPLAY_EVENTS + 5) {
            turn.push(TurnEvent::TextDelta {
                delta: format!("delta-{index}"),
            });
        }
        // Events 1..=5 were dropped; the retained window starts at 6.
        assert!(has_replay_gap(&turn, 0) == false);
        assert!(has_replay_gap(&turn, 1));
        assert!(has_replay_gap(&turn, 4));
        assert!(!has_replay_gap(&turn, 5));
        assert!(!has_replay_gap(&turn, 6));
    }
}
