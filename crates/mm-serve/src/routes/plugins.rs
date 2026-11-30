//! Live plugin API (Phase 6): the operator side of the substrate.
//!
//! The LLM can never reach these routes (its `system{lifecycle}`
//! operation is refused); they are the operator role. Every mutation
//! returns the affected module plus the new registry snapshot and emits
//! `internal.action` on the journal. Mounted behind the management gate
//! (API switch + bearer auth) and the fixed-window rate limiter.

use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::{Path, State};
use axum::Json;
use serde::Deserialize;

use crate::error::AppError;
use crate::state::AppState;

/// Checked-in OpenAPI snapshot for the management surface. The
/// `openapi_snapshot_lists_every_route` test serves this exact document at
/// `GET /api/plugins/openapi.json` and asserts every management route is
/// described: update this file when adding routes.
const OPENAPI_SNAPSHOT: &str = include_str!("plugins_openapi.json");

/// `{confirm: true}` gate for destructive lifecycle calls.
#[derive(Debug, Default, Deserialize)]
pub struct ConfirmBody {
    /// Explicit operator confirmation.
    #[serde(default)]
    pub confirm: bool,
}

/// `POST /api/plugins/{id}/reload` body.
#[derive(Debug, Default, Deserialize)]
pub struct ReloadBody {
    /// Rebuild via `scripts/mm-plugin.sh` before reloading.
    #[serde(default)]
    pub rebuild: bool,
}

/// `POST /api/plugins` / `POST /api/plugins/install` body.
#[derive(Debug, Deserialize)]
pub struct InstallBody {
    /// Install source: a directory holding `manifest.json` (+ library) or
    /// a lone `.so` file (then `manifest` is required). Exactly one of
    /// `path` / `url` is required; `url` installs are reserved for the
    /// Phase 7 CLI flow and rejected with a typed 400 in this build.
    pub path: Option<PathBuf>,
    /// Remote package URL (reserved; rejected with a typed error in v1).
    #[serde(default)]
    pub url: Option<String>,
    /// Manifest JSON for lone-file installs.
    pub manifest: Option<serde_json::Value>,
    /// Load the module live after staging (default true).
    #[serde(default = "default_enable")]
    pub enable: bool,
}

fn default_enable() -> bool {
    true
}

/// `GET /api/plugins`: every known module, sorted by id.
pub async fn list(State(state): State<Arc<AppState>>) -> Result<Json<serde_json::Value>, AppError> {
    let plugins = state.plugins.read().await;
    Ok(Json(serde_json::json!({ "plugins": plugins.list() })))
}

/// `GET /api/plugins/{id}`: full status for one module.
pub async fn status(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<mm_substrate::ModuleDetail>, AppError> {
    let plugins = state.plugins.read().await;
    Ok(Json(plugins.status(&id)?))
}

/// `POST /api/plugins/{id}/enable`: load one module live.
pub async fn enable(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<mm_substrate::MutationOutcome>, AppError> {
    state.metrics.plugin_op();
    let plugins = state.plugins.read().await;
    Ok(Json(plugins.enable(&id)?))
}

/// `POST /api/plugins/{id}/disable`: quiesce and unload one module.
/// Core modules (`capabilities`, `conversation`) need `confirm: true`.
/// An empty body means `confirm: false`.
pub async fn disable(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    body: Option<Json<ConfirmBody>>,
) -> Result<Json<mm_substrate::MutationOutcome>, AppError> {
    state.metrics.plugin_op();
    let confirm = body.map(|b| b.confirm).unwrap_or(false);
    let plugins = state.plugins.read().await;
    Ok(Json(plugins.disable(&id, confirm)?))
}

/// `POST /api/plugins/{id}/reload`: unload + load, optionally rebuilding
/// first (rebuilds need `[plugins] allow_rebuild_via_api = true`).
/// An empty body means `rebuild: false`.
pub async fn reload(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    body: Option<Json<ReloadBody>>,
) -> Result<Json<mm_substrate::MutationOutcome>, AppError> {
    state.metrics.plugin_op();
    let rebuild = body.map(|b| b.rebuild).unwrap_or(false);
    let plugins = state.plugins.read().await;
    Ok(Json(plugins.reload(&id, rebuild).await?))
}

/// `POST /api/plugins` (alias `POST /api/plugins/install`): stage an
/// install, validate it, optionally enable.
pub async fn install(
    State(state): State<Arc<AppState>>,
    body: Option<Json<InstallBody>>,
) -> Result<Json<mm_substrate::MutationOutcome>, AppError> {
    state.metrics.plugin_op();
    let body = body.ok_or_else(|| {
        AppError::BadRequest("install requires a JSON body with `path` (or `url`)".into())
    })?;
    if let Some(url) = body.url.as_ref().filter(|u| !u.trim().is_empty()) {
        return Err(AppError::BadRequest(format!(
            "url installs (`{url}`) are not supported in this build; use a local `path` \
             (Phase 7 `mm plugin install --url` downloads client-side)"
        )));
    }
    let path = body.path.as_ref().ok_or_else(|| {
        AppError::BadRequest("install requires `path` (a directory or lone .so file)".into())
    })?;
    let plugins = state.plugins.read().await;
    Ok(Json(plugins.install(
        path,
        body.manifest.clone(),
        body.enable,
    )?))
}

/// `DELETE /api/plugins/{id}`: unload + remove staged files. Requires
/// `confirm: true`. Source-tree files are retained, never deleted.
/// An empty body means `confirm: false` (→ 403).
pub async fn uninstall(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    body: Option<Json<ConfirmBody>>,
) -> Result<Json<mm_substrate::UninstallOutcome>, AppError> {
    state.metrics.plugin_op();
    let confirm = body.map(|b| b.confirm).unwrap_or(false);
    let plugins = state.plugins.read().await;
    Ok(Json(plugins.uninstall(&id, confirm)?))
}

/// `GET /api/plugins/openapi.json`: the checked-in management snapshot.
pub async fn openapi() -> Json<serde_json::Value> {
    // The snapshot is valid JSON by construction (the test parses this
    // same file); unwrap cannot fail unless the file is edited badly.
    Json(serde_json::from_str(OPENAPI_SNAPSHOT).expect("plugins_openapi.json is JSON"))
}
