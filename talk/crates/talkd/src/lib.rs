//! `talkd` — the Talk HTTP surface: health, native turns, SSE, and OpenAI facade.

#![forbid(unsafe_code)]

pub mod canonical;
pub mod facade;
pub mod turns;
pub mod vchp;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::rejection::JsonRejection;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use talk_pack::{
    BootedTalk, SchedulerService, SchedulerStopHandle, ShutdownHooks, TalkConfig, TalkRuntime,
    TaskRegistry,
};
use ulid::Ulid;

use crate::turns::TurnTable;

/// State shared by the Talk HTTP routes.
pub struct AppState {
    pub config: TalkConfig,
    pub runtime: Arc<TalkRuntime>,
    pub active_bindings: Vec<String>,
    /// Shared task registry for turns, tool calls, requests, and schedules.
    pub task_registry: Arc<TaskRegistry>,
    scheduler: Option<Arc<SchedulerService>>,
    scheduler_stop: Mutex<Option<Arc<SchedulerStopHandle>>>,
    shutdown: ShutdownHooks,
    pub(crate) turns: Mutex<TurnTable>,
    ids: Mutex<ulid::Generator>,
}

impl Drop for AppState {
    fn drop(&mut self) {
        self.shutdown("server shutdown");
    }
}

impl AppState {
    #[must_use]
    pub fn from_booted(booted: BootedTalk) -> Self {
        let shutdown = ShutdownHooks::new(booted.task_registry.clone(), None);
        Self {
            config: booted.config,
            runtime: booted.runtime,
            active_bindings: booted.active_bindings,
            task_registry: booted.task_registry,
            scheduler: booted.scheduler,
            scheduler_stop: Mutex::new(None),
            shutdown,
            turns: Mutex::new(TurnTable::default()),
            ids: Mutex::new(ulid::Generator::new()),
        }
    }

    /// Start the scheduler driver when the scheduler is enabled. Schedules
    /// already loaded by boot recovery stay persisted across stop.
    pub fn start_scheduler(&self, interval: Duration) -> Result<(), talk_pack::TalkError> {
        let Some(service) = &self.scheduler else {
            return Ok(());
        };
        if !service.enabled() {
            return Ok(());
        }
        let handle = Arc::new(service.start_driver(interval)?);
        self.shutdown.set_scheduler_stop(handle.clone())?;
        let mut slot = self
            .scheduler_stop
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *slot = Some(handle);
        Ok(())
    }

    /// True when a started scheduler driver is stopped.
    #[must_use]
    pub fn scheduler_stopped(&self) -> bool {
        self.shutdown.scheduler_stopped()
    }

    /// Cancel active turns, cancel task children, and stop the scheduler.
    /// Persisted schedules stay in the graph for the next boot.
    pub fn shutdown(&self, reason: &str) {
        self.lock_turns().cancel_all();
        let _ = self.shutdown.shutdown(reason);
    }

    pub(crate) fn next_id(&self) -> String {
        let mut generator = self
            .ids
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let id: Ulid = generator
            .generate()
            .unwrap_or_else(|_| Ulid::from_datetime(std::time::SystemTime::now()));
        id.to_string().to_ascii_lowercase()
    }

    pub(crate) fn lock_turns(
        &self,
    ) -> std::sync::MutexGuard<'_, TurnTable> {
        self.turns
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(crate) fn finish_turn(&self, session_id: &str, turn_id: &str) {
        self.lock_turns().clear_busy(session_id, turn_id);
    }
}

/// Build the Talk router.
pub fn router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/healthz", get(healthz))
        .route("/v1/models", get(facade::models))
        .route("/v1/chat/completions", post(chat_completions))
        .route("/v1/sessions", post(turns::create_session))
        .route("/v1/sessions/{session_id}/turns", post(turns::start_turn))
        .route(
            "/v1/sessions/{session_id}/turns/{turn_id}/events",
            get(turns::turn_events),
        )
        .route(
            "/v1/sessions/{session_id}/turns/{turn_id}",
            delete(turns::cancel_turn),
        )
        .route(
            "/v1/requests/{request_id}/cancel",
            post(canonical::cancel_request),
        )
        .with_state(state)
}

async fn chat_completions(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    payload: Result<Json<Value>, JsonRejection>,
) -> Response {
    let talk_protocol = headers.get("x-talk-protocol").cloned();
    let voice_protocol = headers.get("x-voice-protocol").cloned();
    if talk_protocol.is_some() && voice_protocol.is_some() {
        return canonical::error_response(
            400,
            "invalid_request",
            "send only one protocol profile header",
            None,
        );
    }
    if let Some(version) = talk_protocol {
        return canonical::chat_completions(State(state), &version, headers, payload).await;
    }
    if let Some(version) = voice_protocol {
        return vchp::chat_completions(State(state), &version, headers, payload).await;
    }
    facade::chat_completions(State(state), payload).await
}

async fn healthz(State(state): State<Arc<AppState>>) -> Json<Value> {
    let health = state.runtime.health();
    Json(json!({
        "status": "ok",
        "model": health.model,
        "host": health.host,
        "graph_path": health.graph_path.display().to_string(),
        "graph_revision": health.graph_revision,
        "active_bindings": state.active_bindings,
    }))
}

pub(crate) fn api_error(status: StatusCode, code: &str, message: impl Into<String>) -> Response {
    let retryable = talk_protocol::default_retryable(code);
    (
        status,
        Json(json!({
            "error": {
                "code": code,
                "message": message.into(),
                "retryable": retryable,
            }
        })),
    )
        .into_response()
}

pub(crate) fn status_for_code(code: &str) -> StatusCode {
    match code {
        "bad_request" => StatusCode::BAD_REQUEST,
        "not_found" => StatusCode::NOT_FOUND,
        "turn_in_progress" => StatusCode::CONFLICT,
        "upstream_timeout" | "timeout" => StatusCode::GATEWAY_TIMEOUT,
        "upstream_unavailable" => StatusCode::SERVICE_UNAVAILABLE,
        "upstream_error" => StatusCode::BAD_GATEWAY,
        "context_too_large" => StatusCode::PAYLOAD_TOO_LARGE,
        "schedule_failed" | "request_failed" | "data_failed" | "tool_failed" => {
            StatusCode::UNPROCESSABLE_ENTITY
        }
        "persistence" => StatusCode::INTERNAL_SERVER_ERROR,
        "cancelled" => StatusCode::from_u16(499).unwrap_or(StatusCode::SERVICE_UNAVAILABLE),
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    fn state() -> (tempfile::TempDir, Arc<AppState>) {
        let dir = tempfile::tempdir().unwrap();
        let raw = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../config/talk.toml"),
        )
        .unwrap();
        let mut config: TalkConfig = toml::from_str(&raw).unwrap();
        config.storage.graph_path = dir.path().join("graph");
        config.context.ccr_path = dir.path().join("ccr.sqlite");
        config.prompt.path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../talk/prompts/system.md");
        config.llm.openai.cache_ip = false;
        let booted = talk_pack::boot(config).unwrap();
        (dir, Arc::new(AppState::from_booted(booted)))
    }

    #[tokio::test]
    async fn healthz_reports_runtime_fields_without_secrets() {
        let (_dir, state) = state();
        let response = router(state)
            .oneshot(
                Request::builder()
                    .uri("/healthz")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["status"], "ok");
        assert_eq!(body["model"], "ternary-bonsai-2-4b-mlx");
        assert_eq!(body["host"], "http://zincbook.local:8000");
        assert!(body["graph_path"]
            .as_str()
            .unwrap()
            .ends_with("graph"));
        assert!(body["graph_revision"].as_u64().unwrap() > 0);
        let bindings = body["active_bindings"].as_array().unwrap();
        for required in talk_pack::required_bindings() {
            assert!(bindings.iter().any(|value| value == required), "{required}");
        }
        assert!(body.get("api_key").is_none());
        assert!(body.get("api_key_env").is_none());
    }
}
