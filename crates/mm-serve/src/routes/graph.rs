//! Operator graph reads (Phase 6).
//!
//! Scoped reads only — the same shape as the LLM `graph{read}` tool, minus
//! the tool envelope. Raw SPARQL stays out (internal callers only, same
//! policy as the LLM tools). Mounted behind the management gate.

use std::sync::Arc;

use axum::extract::State;
use axum::Json;
use serde::Deserialize;

use crate::error::AppError;
use crate::state::AppState;

/// `POST /api/graph/query` body: one known graph, triple strings back.
#[derive(Debug, Deserialize)]
pub struct GraphQueryBody {
    /// Graph IRI (`urn:mm:graph:*`).
    pub graph: String,
    /// Maximum triples returned (default 50, like the tool read).
    pub limit: Option<usize>,
}

/// `POST /api/graph/query`: scoped operator read of one known graph.
pub async fn query(
    State(state): State<Arc<AppState>>,
    Json(body): Json<GraphQueryBody>,
) -> Result<Json<serde_json::Value>, AppError> {
    // Phase 3: operator reads resolve faces first. A bad face set fails
    // loud here instead of serving stale graph bytes.
    let _ = state.turn_faces().map_err(|error| {
        AppError::Internal(format!("turn faces missing: {error}"))
    })?;
    if !mm_graph::names::is_known_graph(&body.graph) {
        return Err(AppError::BadRequest(format!(
            "unknown graph `{}`",
            body.graph
        )));
    }
    let limit = body.limit.unwrap_or(50).min(1000);
    let quads = state.graph.read_graph(&body.graph)?;
    let total = quads.len();
    let triples = quads
        .iter()
        .take(limit)
        .map(|quad| {
            format!(
                "{} {} {} {}",
                quad.subject, quad.predicate, quad.object, quad.graph
            )
        })
        .collect::<Vec<_>>();
    Ok(Json(serde_json::json!({
        "graph": body.graph,
        "quads": total,
        "triples": triples,
        "truncated": total > triples.len(),
    })))
}
