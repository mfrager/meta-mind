//! Native turns: session creation, turn table, SSE replay, and cancellation.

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
use futures::stream::{unfold, Stream};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use talk_pack::{TurnEvent, TurnEventFn};
use tokio::sync::watch;

use crate::{api_error, AppState};

pub(crate) const MAX_MESSAGE_BYTES: usize = 32 * 1024;
pub(crate) const REPLAY_RETENTION: Duration = Duration::from_secs(60);
const HEARTBEAT_SECONDS: u64 = 15;
const MAX_REPLAY_EVENTS: usize = 4096;

#[derive(Debug, Clone)]
pub(crate) struct LiveEvent {
    pub id: u64,
    pub event: TurnEvent,
}

#[derive(Default)]
struct TurnInner {
    events: Vec<LiveEvent>,
    next_id: u64,
    terminal: bool,
    finished_at: Option<Instant>,
}

/// One live or recently finished turn with its bounded replay buffer.
pub(crate) struct TurnState {
    pub session_id: String,
    pub turn_id: String,
    pub cancel: Arc<AtomicBool>,
    inner: Mutex<TurnInner>,
    watch: watch::Sender<u64>,
}

impl TurnState {
    fn new(session_id: String, turn_id: String, cancel: Arc<AtomicBool>) -> Self {
        let (watch, _) = watch::channel(0u64);
        Self {
            session_id,
            turn_id,
            cancel,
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
        if inner.events.len() >= MAX_REPLAY_EVENTS {
            inner.events.remove(0);
        }
        inner.events.push(LiveEvent { id, event });
        if terminal {
            inner.terminal = true;
            inner.finished_at = Some(Instant::now());
        }
        let version = id;
        drop(inner);
        let _ = self.watch.send(version);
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

#[derive(Default)]
pub(crate) struct TurnTable {
    turns: HashMap<String, Arc<TurnState>>,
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
    }

    fn busy_turn(&self, session_id: &str) -> Option<&str> {
        self.busy.get(session_id).map(String::as_str)
    }

    fn insert(&mut self, turn: Arc<TurnState>) {
        self.busy
            .insert(turn.session_id.clone(), turn.turn_id.clone());
        self.turns.insert(turn.turn_id.clone(), turn);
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
}

#[derive(Debug, Deserialize)]
pub(crate) struct TurnRequest {
    pub message: String,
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
    payload: Result<Json<TurnRequest>, JsonRejection>,
) -> Response {
    let started = Instant::now();
    talk_pack::timing::log_at(
        started,
        "request received",
        format!("path=/v1/sessions/{session_id}/turns"),
    );
    let Json(request) = match payload {
        Ok(value) => value,
        Err(rejection) => {
            return api_error(StatusCode::BAD_REQUEST, "bad_request", rejection.body_text());
        }
    };
    let message = request.message;
    if message.trim().is_empty() {
        return api_error(
            StatusCode::BAD_REQUEST,
            "bad_request",
            "message must not be empty",
        );
    }
    if message.len() > MAX_MESSAGE_BYTES {
        return api_error(
            StatusCode::BAD_REQUEST,
            "bad_request",
            format!("message exceeds {MAX_MESSAGE_BYTES} bytes"),
        );
    }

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

    let turn = {
        let mut table = state.lock_turns();
        table.cleanup_expired();
        table.clear_finished_busy();
        if let Some(busy) = table.busy_turn(&session_id) {
            return api_error(
                StatusCode::CONFLICT,
                "turn_in_progress",
                format!("session {session_id} already runs turn {busy}"),
            );
        }
        let turn_id = state.next_id();
        let turn = Arc::new(TurnState::new(
            session_id.clone(),
            turn_id,
            Arc::new(AtomicBool::new(false)),
        ));
        table.insert(turn.clone());
        turn
    };

    let turn_id = turn.turn_id.clone();
    let events_url = format!("/v1/sessions/{session_id}/turns/{turn_id}/events");

    let weak_state = Arc::downgrade(&state);
    let weak_for_emit = Arc::downgrade(&state);
    let runtime = state.runtime.clone();
    let turn_id_log = turn_id.clone();
    let session_for_task = session_id.clone();
    let session_for_emit = session_id.clone();
    let turn_for_emit = turn.clone();
    let turn_id_for_emit = turn_id.clone();
    let cancel = turn.cancel.clone();
    let turn_id_for_task = turn_id.clone();
    tokio::spawn(async move {
        let emit: TurnEventFn = Arc::new(move |event| {
            let terminal = is_terminal(&event);
            if terminal {
                if let Some(state) = weak_for_emit.upgrade() {
                    state.finish_turn(&session_for_emit, &turn_id_for_emit);
                }
            }
            turn_for_emit.push(event);
        });
        let _ = talk_pack::timing::scope_request_start(
            started,
            runtime.agent.run_turn_with_events(
                &session_for_task,
                &turn_id_for_task,
                &message,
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

    talk_pack::timing::log_at(
        started,
        "reply sent",
        format!("path=/v1/sessions/{session_id}/turns kind=accepted turn={turn_id_log}"),
    );
    (
        StatusCode::ACCEPTED,
        Json(json!({
            "turn_id": turn_id,
            "events_url": events_url,
        })),
    )
        .into_response()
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
    let stream = native_event_stream(turn, last_event_id);
    Sse::new(stream)
        .keep_alive(
            KeepAlive::new()
                .interval(Duration::from_secs(HEARTBEAT_SECONDS))
                .text("heartbeat"),
        )
        .into_response()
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
    turn.cancel.store(true, Ordering::SeqCst);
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
    let rx = turn.watch.subscribe();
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
                let next = {
                    let inner = state.turn.lock_inner();
                    inner
                        .events
                        .iter()
                        .find(|live| live.id > state.cursor)
                        .cloned()
                };
                if let Some(live) = next {
                    state.cursor = live.id;
                    state.done = is_terminal(&live.event);
                    let event = native_sse_event(live.id, &live.event);
                    return Some((Ok(event), state));
                }
                if state.turn.lock_inner().terminal {
                    return None;
                }
                if state.rx.changed().await.is_err() {
                    return None;
                }
            }
        },
    )
}

fn native_sse_event(id: u64, event: &TurnEvent) -> Event {
    Event::default()
        .id(id.to_string())
        .event(event.name())
        .data(event_data(event).to_string())
}

pub(crate) fn event_data(event: &TurnEvent) -> Value {
    match event {
        TurnEvent::TurnStarted {
            session_id,
            turn_id,
        } => json!({
            "session_id": session_id,
            "turn_id": turn_id,
        }),
        TurnEvent::TextDelta { delta } => json!({ "delta": delta }),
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
            steps,
            usage,
        } => {
            let mut data = Map::new();
            data.insert("text".into(), json!(text));
            data.insert("steps".into(), json!(steps));
            if let Some(usage) = usage {
                if let Ok(value) = serde_json::to_value(usage) {
                    data.insert("usage".into(), value);
                }
            }
            Value::Object(data)
        }
        TurnEvent::TurnFailed { code, message } => json!({
            "code": code,
            "message": message,
        }),
        TurnEvent::TurnCancelled { reason } => json!({ "reason": reason }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_buffer_overflow_drops_oldest_events_and_keeps_terminal() {
        let turn = TurnState::new(
            "session".into(),
            "turn".into(),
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
    }
}
