//! Per-session Being status snapshot + SSE (Phase 2).
//!
//! `BeingStatus` joins data the server already has (config, topic, graph
//! counts, plugins, agentstream cursor). `revision` is per-session monotonic:
//! `graph_rev` mixed with `lastSeq` so any turn/graph write advances it.

use std::convert::Infallible;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::{Query, State};
use axum::response::sse::{KeepAlive, Sse};
use axum::Json;
use futures::stream::{self, StreamExt};
use serde::Deserialize;

use crate::dto::being::{
    BeingName, BeingStatus, Counted, GraphStatus, PluginStatus, RunState, TurnState,
};
use crate::error::AppError;
use crate::state::AppState;

/// `GET /api/being/status?sessionId=<ulid>` query.
#[derive(Debug, Deserialize)]
pub struct StatusQuery {
    /// Owning session (`sessionId` camelCase to match the wire).
    #[serde(rename = "sessionId")]
    pub session_id: String,
    /// Revision cursor for the stream (`from`).
    #[serde(default)]
    pub from: Option<u64>,
}

/// Builds the current `BeingStatus` snapshot for one session.
pub async fn project_status(
    state: &Arc<AppState>,
    session_id: &str,
) -> Result<BeingStatus, AppError> {
    if !state.store.session_exists(session_id)? {
        return Err(AppError::NotFound(format!(
            "session not found: {session_id}"
        )));
    }
    // Phase 3: status resolves faces first. Fail loud, never stale.
    let _ = state.turn_faces().map_err(|error| {
        AppError::Internal(format!("turn faces missing: {error}"))
    })?;
    let graph_rev = state.graph.graph_revision();
    let topic = state.graph.topic_label().ok().flatten();
    let last_seq = state.store.last_seq(session_id).unwrap_or(0);
    let events = state.store.events(session_id, 1, None).unwrap_or_default();
    let (turn_state, turn_id, run_state) = derive_lifecycle(&events);
    let mut per_graph = std::collections::HashMap::new();
    let mut total = 0usize;
    for graph in mm_graph::names::all_graphs() {
        let count = state
            .graph
            .read_graph(graph)
            .map(|quads| quads.len())
            .unwrap_or(0);
        per_graph.insert((*graph).to_owned(), count);
        total += count;
    }
    let memory = per_graph
        .get(mm_graph::names::graphs::MEMORY)
        .copied()
        .unwrap_or(0);
    let goals = per_graph
        .get(mm_graph::names::graphs::GOALS)
        .copied()
        .unwrap_or(0);
    let plugins = state.plugins.read().await;
    let modules = plugins.list();
    drop(plugins);
    let active = modules
        .iter()
        .filter(|module| module.state == "active")
        .count();
    // Per-session monotonic revision: graph writes and new log rows both advance it.
    let revision = graph_rev
        .wrapping_mul(1_000_000)
        .wrapping_add(last_seq.saturating_add(events.len() as u64).max(last_seq));
    Ok(BeingStatus {
        session_id: session_id.to_owned(),
        revision,
        at: now_ms(),
        being: BeingName {
            name: state.cfg.being.being_name.clone(),
        },
        topic,
        turn: TurnState {
            state: turn_state.into(),
            turn_id,
        },
        run: RunState {
            state: run_state.into(),
        },
        graph: GraphStatus {
            seeded: state.graph.is_seeded(),
            quads: total,
            per_graph,
        },
        memory: Counted { quads: memory },
        goals: Counted { quads: goals },
        plugins: PluginStatus {
            active,
            known: modules.len(),
            abi_version: mm_plugin_abi::ABI_VERSION,
        },
        last_seq,
        graph_rev,
    })
}

fn derive_lifecycle(
    events: &[mm_agentstream::Event],
) -> (&'static str, Option<String>, &'static str) {
    let mut turn: (&'static str, Option<String>) = ("idle", None);
    let mut run: &'static str = "idle";
    for event in events.iter().rev().take(50) {
        use mm_agentstream::EventType as T;
        match event.event_type {
            T::RunStarted => {
                run = "running";
                if turn.0 == "idle" {
                    turn = ("running", event.turn_id.clone());
                }
                break;
            }
            T::RunCompleted | T::RunFailed | T::RunCancelled => {
                run = "idle";
                turn = ("idle", None);
                break;
            }
            _ => {}
        }
    }
    (turn.0, turn.1, run)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

/// `GET /api/being/status?sessionId=<ulid>`.
pub async fn status(
    State(state): State<Arc<AppState>>,
    Query(query): Query<StatusQuery>,
) -> Result<Json<BeingStatus>, AppError> {
    Ok(Json(project_status(&state, &query.session_id).await?))
}

/// `GET /api/being/status/stream?sessionId=<ulid>&from=<rev>`.
///
/// Sends the current snapshot, then polls the projector (~4 Hz) and emits a
/// new `being.status` frame whenever `revision` advances. Polling keeps the
/// push working for graph writes that arrive through the substrate router
/// (no cross-crate broadcast plumbing); `rev` equality short-circuits renders.
pub async fn stream(
    State(state): State<Arc<AppState>>,
    Query(query): Query<StatusQuery>,
) -> Result<
    Sse<impl futures::Stream<Item = Result<axum::response::sse::Event, Infallible>>>,
    AppError,
> {
    if !state.store.session_exists(&query.session_id)? {
        return Err(AppError::NotFound(format!(
            "session not found: {}",
            query.session_id
        )));
    }
    let from = query.from.unwrap_or(0);
    let first = project_status(&state, &query.session_id).await?;
    let mut frames = Vec::new();
    if first.revision > from {
        frames.push(frame(&first));
    }
    let session_id = query.session_id.clone();
    let tail = futures::stream::unfold(
        (state, session_id, first.revision),
        |(state, session_id, last)| async move {
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            match project_status(&state, &session_id).await {
                Ok(next) if next.revision != last => {
                    let event = frame(&next);
                    Some((
                        Ok::<_, Infallible>(event),
                        (state, session_id, next.revision),
                    ))
                }
                _ => Some((
                    Ok::<_, Infallible>(axum::response::sse::Event::default().comment("heartbeat")),
                    (state, session_id, last),
                )),
            }
        },
    );
    let stream = stream::iter(frames.into_iter().map(Ok::<_, Infallible>)).chain(tail);
    Ok(Sse::new(stream.boxed()).keep_alive(KeepAlive::default()))
}

fn frame(status: &BeingStatus) -> axum::response::sse::Event {
    axum::response::sse::Event::default()
        .event("being.status")
        .id(status.revision.to_string())
        .json_data(status)
        .unwrap_or_else(|_| axum::response::sse::Event::default().data("{}"))
}
