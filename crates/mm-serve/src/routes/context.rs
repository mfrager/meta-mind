//! Operator context reads (Phase 6): assemble a fragment, read the topic.
//!
//! Same assembler the loop uses, invoked directly by the operator (used by
//! the CLI and by operators inspecting what the model would see). Mounted
//! behind the management gate.

use std::sync::Arc;

use axum::extract::State;
use axum::Json;
use serde::Deserialize;

use crate::error::AppError;
use crate::state::AppState;

/// `POST /api/context/assemble` body.
#[derive(Debug, Deserialize)]
pub struct AssembleBody {
    /// Subsystem area (`memory`, `goals`, `cognition`, `agent`, …).
    pub area: String,
    /// Operation within the area (`store`, `recall`, `create`, …).
    pub operation: String,
    /// Caller-supplied fields (purpose/query/text/goal, or raw JSON).
    #[serde(default)]
    pub input: serde_json::Value,
    /// Memory type label for memory operations.
    pub memory_type: Option<String>,
    /// Related-memory hints for `memory.store`.
    #[serde(default)]
    pub related: Vec<String>,
    /// Goal label for `goals.complete`.
    pub goal: Option<String>,
}

/// `POST /api/context/assemble`: run the assembler over the live graph.
pub async fn assemble(
    State(state): State<Arc<AppState>>,
    Json(body): Json<AssembleBody>,
) -> Result<Json<serde_json::Value>, AppError> {
    // Phase 3: operator reads resolve faces first. Fail loud, never stale.
    let _ = state.turn_faces().map_err(|error| {
        AppError::Internal(format!("turn faces missing: {error}"))
    })?;
    let mut request = mm_context::AssembleRequest::new(
        body.area.clone(),
        body.operation.clone(),
        input_text(&body.input),
    );
    request.memory_type = body.memory_type.clone();
    request.related = body.related.clone();
    request.goal = body.goal.clone();
    let assembler = mm_context::ContextAssembler::new(
        Arc::clone(&state.graph),
        state.cfg.being.being_name.clone(),
        state.cfg.being.user_name.clone(),
        state.cfg.graph.max_fragment_bytes,
    );
    let xml = assembler.assemble(&request)?;
    Ok(Json(serde_json::json!({
        "area": body.area,
        "operation": body.operation,
        "rdf_xml": xml,
    })))
}

/// `GET /api/topic`: the current topic label, read-only (`null` when the
/// `<None>` sentinel is set).
pub async fn topic(
    State(state): State<Arc<AppState>>,
) -> Result<Json<serde_json::Value>, AppError> {
    let _ = state.turn_faces().map_err(|error| {
        AppError::Internal(format!("turn faces missing: {error}"))
    })?;
    Ok(Json(serde_json::json!({
        "topic": state.graph.topic_label()?,
    })))
}

/// Mirrors the router's purpose extraction: named fields win, otherwise the
/// raw JSON renders.
fn input_text(input: &serde_json::Value) -> String {
    if let Some(text) = input.as_str() {
        return text.to_owned();
    }
    for key in ["purpose", "query", "text", "goal"] {
        if let Some(text) = input.get(key).and_then(serde_json::Value::as_str) {
            return text.to_owned();
        }
    }
    input.to_string()
}
