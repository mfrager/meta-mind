//! Bash-only turn-path tests (Phase 2 cutover).
//!
//! Every turn runs the regular loop with a `bash`-only model spec, no
//! matter what the legacy `mode` field or the text says. There is no
//! graph-runner turn path: no `primitive.*` rows are ever emitted for new
//! turns (old rows in existing logs render as read-only history).

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use mm_core::Config;
use mm_llm::ScriptedResponse;
use mm_serve::router;
use mm_serve::state::AppState;
use serde_json::{json, Value};
use tower::ServiceExt;

fn app(dir: &std::path::Path, script: Vec<ScriptedResponse>) -> axum::Router {
    let mut cfg = Config::for_data_dir(dir);
    cfg.being.being_name = "Test Being".into();
    cfg.being.user_name = "Test User".into();
    let state = Arc::new(AppState::for_test(cfg, script).unwrap());
    router(state)
}

async fn body_json(response: axum::response::Response) -> Value {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

async fn start_turn(app: &axum::Router, text: &str, mode: Option<&str>) -> (StatusCode, Value) {
    let mut payload = json!({ "text": text, "userId": "operator" });
    if let Some(mode) = mode {
        payload["mode"] = json!(mode);
    }
    let response = app
        .clone()
        .oneshot(
            Request::post("/api/turns")
                .header("content-type", "application/json")
                .body(Body::from(payload.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    (status, body_json(response).await)
}

async fn events(app: &axum::Router, session_id: &str) -> Vec<Value> {
    let response = app
        .clone()
        .oneshot(
            Request::get(format!(
                "/api/agentstream/sessions/{session_id}/events?from=1"
            ))
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    body_json(response).await["events"]
        .as_array()
        .unwrap()
        .clone()
}

async fn wait_for(app: &axum::Router, session_id: &str, needle: &str) -> Vec<Value> {
    for _ in 0..300 {
        let list = events(app, session_id).await;
        if list.iter().any(|event| event["type"] == needle) {
            return list;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out waiting for {needle}");
}

fn types(list: &[Value]) -> HashSet<String> {
    list.iter()
        .filter_map(|event| event["type"].as_str().map(str::to_owned))
        .collect()
}

fn has_primitive_rows(list: &[Value]) -> bool {
    types(list)
        .iter()
        .any(|name| name.starts_with("primitive."))
}

#[tokio::test]
async fn legacy_primitive_mode_is_ignored_and_runs_the_loop() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(dir.path(), vec![]);
    let (status, accepted) = start_turn(
        &app,
        "plan the incident review then summarize the incident timeline",
        Some("primitive"),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let session_id = accepted["sessionId"].as_str().unwrap().to_owned();
    // The loop runs (and fails loudly on the empty script) with no graph
    // rows: the legacy mode override selects nothing.
    let list = wait_for(&app, &session_id, "run.failed").await;
    assert!(types(&list).contains("turn.started"));
    assert!(types(&list).contains("run.started"));
    assert!(
        !has_primitive_rows(&list),
        "bash-only cutover: mode=primitive emits no primitive rows"
    );
}

#[tokio::test]
async fn explicit_primitive_prefix_is_plain_text_for_the_loop() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(dir.path(), vec![]);
    let (status, accepted) = start_turn(&app, "/primitive render the page", Some("direct")).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let session_id = accepted["sessionId"].as_str().unwrap().to_owned();
    let list = wait_for(&app, &session_id, "run.failed").await;
    assert!(!has_primitive_rows(&list));
    // The prefix is not stripped: it stays in the user text.
    let started = list
        .iter()
        .find(|event| event["type"] == "turn.started")
        .unwrap();
    assert!(
        started["data"]["text"]
            .as_str()
            .unwrap()
            .contains("/primitive"),
        "the prefix is loop text now, not a trigger"
    );
}

#[tokio::test]
async fn unknown_mode_is_ignored_not_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(dir.path(), vec![]);
    // Phase 2: the host decides nothing about strategy, so unknown mode
    // values are ignored (the loop runs) rather than rejected.
    let (status, _) = start_turn(&app, "hello", Some("sometimes")).await;
    assert_eq!(status, StatusCode::ACCEPTED);
}
