//! Operator system surface (Phase 6): status and capabilities.
//!
//! Read-only reflections of the live substrate for the operator and the
//! CLI. Mounted behind the management gate.

use std::sync::Arc;

use axum::extract::State;
use axum::Json;

use crate::error::AppError;
use crate::state::AppState;

/// `GET /api/system/status`: graph path, plugin counts, ABI, counters.
pub async fn status(
    State(state): State<Arc<AppState>>,
) -> Result<Json<serde_json::Value>, AppError> {
    let plugins = state.plugins.read().await;
    let modules = plugins.list();
    drop(plugins);
    let active_count = modules
        .iter()
        .filter(|module| module.state == "active")
        .count();
    let sessions = state.store.sessions().map(|list| list.len()).unwrap_or(0);
    let bindings = state.active_bindings().await;
    Ok(Json(serde_json::json!({
        "status": "ok",
        "version": env!("CARGO_PKG_VERSION"),
        "data_dir": state.cfg.data_dir.display().to_string(),
        "graph_path": state.cfg.graph.storage_path(&state.cfg.data_dir).display().to_string(),
        "graph_seeded": state.graph.is_seeded(),
        "sessions": sessions,
        "plugins": {
            "active": active_count,
            "known": modules.len(),
            "abi_version": mm_plugin_abi::ABI_VERSION,
        },
        "plugin_ops": state.metrics.plugin_ops_count(),
        "active_bindings": bindings.bindings,
        "turns": {
            "started": state.metrics.started(),
            "completed": state.metrics.completed(),
            "failed": state.metrics.failed(),
        },
    })))
}

/// `GET /api/system/capabilities`: every registered `(capability, owner)`
/// pair — the same reflection the loop's `system{capabilities}` serves.
pub async fn capabilities(
    State(state): State<Arc<AppState>>,
) -> Result<Json<serde_json::Value>, AppError> {
    let plugins = state.plugins.read().await;
    let mut pairs = plugins
        .list()
        .iter()
        .flat_map(|module| {
            module
                .capabilities
                .iter()
                .map(|capability| (capability.clone(), module.id.clone()))
        })
        .collect::<Vec<_>>();
    drop(plugins);
    pairs.sort();
    let capabilities = pairs
        .into_iter()
        .map(|(capability, owner)| serde_json::json!({"capability": capability, "owner": owner}))
        .collect::<Vec<_>>();
    Ok(Json(serde_json::json!({ "capabilities": capabilities })))
}
