//! The retained router: turns, agentstream, sessions, health, and the
//! Phase 6 management surface (plugins, graph, context, system).
//!
//! The management routes carry two extra layers — [`management_gate`]
//! (API switch + bearer auth) and [`management_rate_limit`] (global fixed
//! window) — so the turn/agentstream posture is unchanged.

use std::sync::Arc;

use axum::middleware::from_fn_with_state;
use axum::routing::{delete, get, post};
use axum::Router;

use crate::error::AppError;
use crate::state::AppState;

pub mod agentstream;
pub mod being;
pub mod bindings;
pub mod context;
pub mod graph;
pub mod graph_export;
pub mod health;
pub mod plugins;
pub mod primitive;
pub mod sessions;
pub mod system;
pub mod turns;

/// Build the server router.
pub fn router(state: Arc<AppState>) -> Router {
    let management = Router::new()
        .route("/api/plugins", get(plugins::list).post(plugins::install))
        .route("/api/plugins/install", post(plugins::install))
        .route("/api/plugins/openapi.json", get(plugins::openapi))
        .route(
            "/api/plugins/{id}",
            get(plugins::status).delete(plugins::uninstall),
        )
        .route("/api/plugins/{id}/enable", post(plugins::enable))
        .route("/api/plugins/{id}/disable", post(plugins::disable))
        .route("/api/plugins/{id}/reload", post(plugins::reload))
        .route("/api/graph/query", post(graph::query))
        .route("/api/graph/export", get(graph_export::export))
        .route("/api/graph/list", get(graph_export::list))
        .route("/api/graph/stream", get(graph_export::stream))
        .route("/api/being/status", get(being::status))
        .route("/api/being/status/stream", get(being::stream))
        .route("/api/context/assemble", post(context::assemble))
        .route("/api/topic", get(context::topic))
        .route("/api/system/status", get(system::status))
        .route("/api/system/capabilities", get(system::capabilities))
        .route_layer(from_fn_with_state(
            Arc::clone(&state),
            crate::middleware::management_rate_limit,
        ))
        .route_layer(from_fn_with_state(
            Arc::clone(&state),
            crate::middleware::management_gate,
        ))
        .with_state(state.clone());
    Router::new()
        .route("/api/health", get(health::get))
        .route("/api/turns", post(turns::start))
        .route("/api/turns/{turn_id}", delete(turns::cancel))
        .route("/api/bindings", get(bindings::get))
        .route(
            "/api/primitive/candidates",
            post(primitive::propose_candidate),
        )
        .route("/api/sessions", get(sessions::list))
        .route("/api/agentstream/sessions", get(agentstream::sessions))
        .route(
            "/api/agentstream/sessions/{session_id}/events",
            get(agentstream::events),
        )
        .route(
            "/api/agentstream/sessions/{session_id}/stream",
            get(agentstream::stream),
        )
        .merge(management)
        .fallback(not_found)
        .with_state(state)
}

async fn not_found() -> AppError {
    AppError::NotFound("route not found".into())
}
