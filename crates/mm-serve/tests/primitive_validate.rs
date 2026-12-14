//! Phase 3 publishing path: `POST /api/primitive/candidates` proposes via
//! ultra, validates independently, and publishes only on a full pass.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use mm_core::Config;
use mm_llm::ScriptedResponse;
use mm_serve::router;
use mm_serve::state::AppState;
use serde_json::{json, Value};
use tower::ServiceExt;

fn propose_ok() -> ScriptedResponse {
    ScriptedResponse::text(
        r#"{"name": "dedupe", "family": "tool", "capability": "dedupes contact lists",
            "applies_when": ["duplicate contacts"], "not_when": ["no contacts"],
            "inputs": "{\"contacts\": \"array\"}", "outputs": "{\"deduped\": \"array\"}",
            "cost_class": "cheap", "dependencies": ["resolve"], "license": "mit",
            "donor": "operator", "tests": ["two dupes collapse to one"],
            "version": "1.0.0", "rationale": "reused across campaigns"}"#,
    )
}

fn judge(pass: bool) -> ScriptedResponse {
    ScriptedResponse::text(format!(
        "{{\"pass\": {pass}, \"rationale\": \"judge fixture\"}}"
    ))
}

fn app(dir: &std::path::Path, enabled: bool, script: Vec<ScriptedResponse>) -> axum::Router {
    let mut cfg = Config::for_data_dir(dir);
    cfg.being.being_name = "Test Being".into();
    cfg.being.user_name = "Test User".into();
    cfg.primitive.enabled = enabled;
    let state = Arc::new(AppState::for_test(cfg, script).unwrap());
    router(state)
}

async fn post(app: &axum::Router, artifacts: &str) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::post("/api/primitive/candidates")
                .header("content-type", "application/json")
                .body(Body::from(json!({ "artifacts": artifacts }).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap())
}

#[tokio::test]
async fn full_pass_publishes_and_reports_checks() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(dir.path(), true, vec![propose_ok(), judge(true)]);
    let (status, body) = post(&app, "deduped contact lists from the campaign").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["published"], json!(true));
    assert_eq!(body["verdict"], json!("pass"));
    assert_eq!(body["candidate_id"], json!("dedupe"));
    assert_eq!(body["published_version"], json!("dedupe@1.0.0"));
    let checks = body["checks"].as_array().unwrap();
    assert!(checks.len() >= 5, "{checks:?}");
    assert!(checks.iter().all(|check| check["passed"] == json!(true)));
    assert!(!body["provenance"].as_str().unwrap().is_empty());
}

#[tokio::test]
async fn judge_rejection_publishes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(dir.path(), true, vec![propose_ok(), judge(false)]);
    let (status, body) = post(&app, "deduped contact lists").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["published"], json!(false));
    assert_eq!(body["verdict"], json!("fail"));
    assert!(body.get("published_version").is_none());
}

#[tokio::test]
async fn deterministic_failure_returns_fail_without_judge() {
    let dir = tempfile::tempdir().unwrap();
    // Unresolvable dependency: deterministic gate fails, no judge call is
    // consumed (only the propose script is needed).
    let app = app(
        dir.path(),
        true,
        vec![ScriptedResponse::text(
            r#"{"name": "dedupe", "family": "tool", "capability": "dedupes",
                "applies_when": ["x"], "not_when": [], "inputs": "{}", "outputs": "{}",
                "cost_class": "cheap", "dependencies": ["no-such-primitive"],
                "license": "mit", "donor": "op", "tests": [], "version": "1.0.0",
                "rationale": "r"}"#,
        )],
    );
    let (status, body) = post(&app, "artifacts").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["published"], json!(false));
    let failed: Vec<&Value> = body["checks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|check| check["passed"] == json!(false))
        .collect();
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0]["name"], json!("dependency-closure"));
}

#[tokio::test]
async fn empty_artifacts_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(dir.path(), true, vec![]);
    let (status, _) = post(&app, "   ").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn disabled_primitive_refuses_to_validate() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(dir.path(), false, vec![]);
    let (status, _) = post(&app, "artifacts").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
}

/// Phase 3 exit criteria: zero non-test banned decider refs in the new
/// publishing path, and no model→registry write from the route layer (only
/// the gated publish inside the validate module may register).
#[test]
fn phase3_banned_deciders_absent_from_publishing_path() {
    let validate = include_str!("../src/primitive_validate.rs");
    let route = include_str!("../src/routes/primitive.rs");
    for banned in [
        concat!("Echo", "Executor"),
        concat!("split", "_steps"),
        concat!("did ", "{request}"),
        concat!("need", ":stub"),
        concat!("assessment", "Cost"),
        concat!("STEP", "_VERBS"),
        concat!("failed", "_primitives"),
        concat!("auto", "-replan"),
        concat!("re-arm", " failed"),
        concat!("prompt", "_fragment"),
        concat!("avoid ", "filler"),
    ] {
        assert!(
            !validate.contains(banned),
            "banned deterministic decider in the validate module"
        );
        assert!(
            !route.contains(banned),
            "banned deterministic decider in the route"
        );
    }
    assert!(
        !route.contains(concat!("regis", "ter(")),
        "the route never writes to the registry; only gated publish does"
    );
}
