//! Live binding set for the frontend.
//!
//! `GET /api/bindings`: the active plugin bindings, linked components,
//! and events. The frontend mounts parts from this set.

#![forbid(unsafe_code)]

use std::sync::Arc;

use axum::extract::State;
use axum::Json;

use crate::error::AppError;
use crate::state::AppState;

/// `GET /api/bindings`.
pub async fn get(
    State(state): State<Arc<AppState>>,
) -> Result<Json<serde_json::Value>, AppError> {
    let bindings = state.active_bindings().await;
    Ok(Json(serde_json::json!({
        "bindings": bindings.bindings,
        "components": bindings.components,
        "events": bindings.events,
        "has_primitive": bindings.has_primitive(),
        "heelo_live": state.heelo_on,
        "harness_rev": state.harness_rev,
        "vfs_bindings": state.vfs_bindings,
    })))
}
