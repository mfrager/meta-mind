//! Main-graph RDF/XML export snapshot + SSE (Phase 2).
//!
//! `GET /api/graph/export?format=rdf-xml` serves the union snapshot;
//! `GET /api/graph/stream?from=<rev>` emits `graph.updated` frames. Like the
//! being stream, the tail polls the engine revision (~4 Hz) so substrate
//! tool writes surface without cross-crate broadcast plumbing.

use std::convert::Infallible;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::{Query, State};
use axum::response::sse::{KeepAlive, Sse};
use axum::Json;
use futures::stream::{self, StreamExt};
use serde::Deserialize;

use crate::dto::GraphExport;
use crate::error::AppError;
use crate::state::AppState;

/// `GET /api/graph/export` query.
#[derive(Debug, Deserialize)]
pub struct ExportQuery {
    /// Must be `rdf-xml` (the only inspector format).
    #[serde(default = "default_format")]
    pub format: String,
    /// Optional graph IRI for a per-graph triple export. Omitted = default union.
    #[serde(default)]
    pub graph: Option<String>,
}

fn default_format() -> String {
    "rdf-xml".to_owned()
}

/// `GET /api/graph/stream` query.
#[derive(Debug, Deserialize)]
pub struct StreamQuery {
    /// Revision cursor (exclusive).
    #[serde(default)]
    pub from: Option<u64>,
    /// Optional graph IRI for a per-graph triple stream.
    #[serde(default)]
    pub graph: Option<String>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

/// Builds the export snapshot at the current graph revision.
/// `graph = Some(iri)` renders that graph only as plain triples;
/// `None` renders the default union (reified `mm:Statement` blocks).
pub fn project_export(state: &Arc<AppState>, graph: Option<&str>) -> Result<GraphExport, AppError> {
    // Phase 3: export resolves faces first. Fail loud, never stale.
    let _ = state.turn_faces().map_err(|error| {
        AppError::Internal(format!("turn faces missing: {error}"))
    })?;
    let rev = state.graph.graph_revision();
    let at = now_ms();
    if let Some(iri) = graph.filter(|iri| !iri.trim().is_empty()) {
        if !mm_graph::names::is_known_graph(iri) {
            return Err(AppError::BadRequest(format!("unknown graph `{iri}`")));
        }
        let exported = mm_graph::export::export_single(
            state.graph.store(),
            iri,
            state.cfg.graph.inspector_max_bytes,
            rev,
            at,
        );
        return Ok(GraphExport {
            rev: exported.rev,
            at: exported.at,
            xml: exported.xml,
            truncated: exported.truncated,
            bytes: exported.bytes,
            graph: exported.graph,
        });
    }
    let topic = state.graph.topic_label().ok().flatten();
    let exported = mm_graph::export::export_union(
        state.graph.store(),
        &state.cfg.being.being_name,
        &state.cfg.being.user_name,
        topic.as_deref(),
        state.cfg.graph.inspector_max_bytes,
        rev,
        at,
    );
    Ok(GraphExport {
        rev: exported.rev,
        at: exported.at,
        xml: exported.xml,
        truncated: exported.truncated,
        bytes: exported.bytes,
        graph: exported.graph,
    })
}

/// `GET /api/graph/list`: named-graph inventory for the inspector picker.
pub async fn list(
    State(state): State<Arc<AppState>>,
) -> Result<Json<crate::dto::GraphList>, AppError> {
    let _ = state.turn_faces().map_err(|error| {
        AppError::Internal(format!("turn faces missing: {error}"))
    })?;
    let entries = mm_graph::export::list_graphs(state.graph.store())
        .into_iter()
        .map(|(graph, quads)| crate::dto::GraphListEntry { graph, quads })
        .collect();
    Ok(Json(crate::dto::GraphList {
        rev: state.graph.graph_revision(),
        graphs: entries,
    }))
}

/// `GET /api/graph/export?format=rdf-xml[&graph=<iri>]`.
pub async fn export(
    State(state): State<Arc<AppState>>,
    Query(query): Query<ExportQuery>,
) -> Result<Json<GraphExport>, AppError> {
    if query.format != "rdf-xml" {
        return Err(AppError::BadRequest(format!(
            "unknown graph export format `{}`: v1 serves `rdf-xml` only",
            query.format
        )));
    }
    Ok(Json(project_export(&state, query.graph.as_deref())?))
}

/// `GET /api/graph/stream?from=<rev>`.
///
/// Sends the current snapshot when newer than `from`, then polls for revision
/// bumps. Payloads under the SSE threshold carry the full `xml`; oversized
/// snapshots send a `{ rev, at, truncated }` notice and the client refetches
/// `export` (same rule as §2.1).
pub async fn stream(
    State(state): State<Arc<AppState>>,
    Query(query): Query<StreamQuery>,
) -> Result<
    Sse<impl futures::Stream<Item = Result<axum::response::sse::Event, Infallible>>>,
    AppError,
> {
    const SSE_INLINE_THRESHOLD: usize = 64 * 1024;
    let from = query.from.unwrap_or(0);
    let selected = query.graph.clone().filter(|iri| !iri.trim().is_empty());
    let first = project_export(&state, selected.as_deref())?;
    let mut frames = Vec::new();
    if first.rev > from {
        frames.push(frame(&first, SSE_INLINE_THRESHOLD));
    }
    let tail = futures::stream::unfold(
        (state, first.rev, selected),
        |(state, last, selected)| async move {
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            let next = match project_export(&state, selected.as_deref()) {
                Ok(next) => next,
                Err(_) => {
                    return Some((
                        Ok::<_, Infallible>(
                            axum::response::sse::Event::default().comment("heartbeat"),
                        ),
                        (state, last, selected),
                    ));
                }
            };
            if next.rev != last {
                let event = frame(&next, SSE_INLINE_THRESHOLD);
                Some((Ok::<_, Infallible>(event), (state, next.rev, selected)))
            } else {
                Some((
                    Ok::<_, Infallible>(axum::response::sse::Event::default().comment("heartbeat")),
                    (state, last, selected),
                ))
            }
        },
    );
    let stream = stream::iter(frames.into_iter().map(Ok::<_, Infallible>)).chain(tail);
    Ok(Sse::new(stream.boxed()).keep_alive(KeepAlive::default()))
}

fn frame(export: &GraphExport, inline_threshold: usize) -> axum::response::sse::Event {
    if export.bytes <= inline_threshold {
        return crate::sse::graph_updated(export);
    }
    // Oversized: notice only; the client refetches `export`.
    axum::response::sse::Event::default()
        .event("graph.updated")
        .id(export.rev.to_string())
        .json_data(serde_json::json!({
            "rev": export.rev,
            "at": export.at,
            "truncated": export.truncated,
            "graph": export.graph,
        }))
        .unwrap_or_else(|_| axum::response::sse::Event::default().data("{}"))
}
