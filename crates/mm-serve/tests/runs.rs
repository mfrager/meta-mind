//! Phase 6 single-path suite: one execution path, one vocabulary.
//!
//! The legacy three-pass pipeline is deleted, so there is no old-vs-new
//! parity to assert. These tests pin the coordinated run: the `202` contract,
//! the normalized `run.*` lifecycle, supervisor cancel, and a source gate
//! proving no retired machinery survives in `mm-serve` outside the loud
//! migration pointer.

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

fn script() -> Vec<ScriptedResponse> {
    // Unflagged turns run the regular loop directly: the first call serves
    // the loop, and the model itself decides whether the playbook fits.
    vec![ScriptedResponse::text("The deploy finished at 14:02.")]
}

fn app(dir: &std::path::Path) -> axum::Router {
    let mut cfg = Config::for_data_dir(dir);
    cfg.being.being_name = "Test Being".into();
    cfg.being.user_name = "Test User".into();
    let state = Arc::new(AppState::for_test(cfg, script()).unwrap());
    router(state)
}

async fn body_json(response: axum::response::Response) -> Value {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

async fn start_turn(app: &axum::Router, text: &str) -> (String, String) {
    let response = app
        .clone()
        .oneshot(
            Request::post("/api/turns")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({ "text": text, "userId": "operator" }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    let accepted = body_json(response).await;
    (
        accepted["sessionId"].as_str().unwrap().to_owned(),
        accepted["turnId"].as_str().unwrap().to_owned(),
    )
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

#[tokio::test]
async fn a_run_completes_with_the_normalized_lifecycle_only() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(dir.path());
    let (session_id, _) = start_turn(&app, "answer the question").await;
    let list = wait_for(&app, &session_id, "run.completed").await;
    let names = types(&list);

    // No retired lifecycle anywhere in the trace.
    assert!(
        !names.iter().any(|name| name.starts_with("pass.")),
        "no pass machinery"
    );
    // The boundary row is the one deliberate exception: `turn.started`
    // carries the turn id and user text so the transcript opens the turn
    // before the run trace lands. No other turn lifecycle exists.
    assert!(
        !names
            .iter()
            .any(|name| name.starts_with("turn.") && name != "turn.started"),
        "no turn lifecycle beyond the boundary row"
    );
    assert!(
        !names.iter().any(|name| name.starts_with("metamind.")),
        "no control tools"
    );
    assert!(
        !names.contains("agent.message"),
        "reply travels in run.completed"
    );
    assert!(
        !names.contains("user.message"),
        "request travels in run.started"
    );

    // The normalized lifecycle is present and correlated.
    assert!(names.contains("run.started"));
    let started = list
        .iter()
        .find(|event| event["type"] == "run.started")
        .unwrap();
    assert_eq!(started["data"]["loop"], json!("yoagent"));
    assert_eq!(started["data"]["backend"], json!("bashkit"));
    assert_eq!(started["data"]["text"], json!("answer the question"));
    let completed = list
        .iter()
        .find(|event| event["type"] == "run.completed")
        .unwrap();
    assert_eq!(completed["data"]["termination"], json!("model_stop"));
    assert_eq!(
        completed["data"]["reply"],
        json!("The deploy finished at 14:02.")
    );
    assert_eq!(completed["turnId"].as_str().unwrap().len(), 26);
}

#[tokio::test]
async fn cancel_kills_the_loop_and_env() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = Config::for_data_dir(dir.path());
    cfg.being.being_name = "Test Being".into();
    cfg.being.user_name = "Test User".into();
    // A real 20 s sleep in the virtual shell: cancellable at the boundary.
    // The loop answers, dispatches the sleep, then reports done.
    let script = vec![
        ScriptedResponse::text("sleeping").with_tool_calls(vec![mm_llm::ProviderToolCall {
            id: "c1".into(),
            name: "bash".into(),
            arguments: r#"{"command":"sleep 20"}"#.into(),
        }]),
        ScriptedResponse::text("done"),
    ];
    let state = Arc::new(AppState::for_test(cfg, script).unwrap());
    let app = router(state);

    let (session_id, turn_id) = start_turn(&app, "sleep a while").await;
    // Liveness comes from the loop's own tool verdict: run.tool_call means
    // the loop dispatched the sleep and is blocked in the environment.
    wait_for(&app, &session_id, "run.tool_call").await;

    // Supervisor cancel.
    let response = app
        .clone()
        .oneshot(
            Request::delete(format!("/api/turns/{turn_id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::ACCEPTED);

    let list = wait_for(&app, &session_id, "run.cancelled").await;
    let names = types(&list);
    assert!(names.contains("run.started"));
    let cancelled = list
        .iter()
        .find(|event| event["type"] == "run.cancelled")
        .unwrap();
    assert_eq!(cancelled["data"]["termination"], json!("cancelled"));

    // Second cancel is gone: the registry entry was reaped.
    let response = app
        .clone()
        .oneshot(
            Request::delete(format!("/api/turns/{turn_id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

/// No retired machinery survives in the serve path.
///
/// The single documented exception is the loud migration pointer itself:
/// lines that name `MM_THREE_PASS_CONFIG` (the old env override) or the
/// migration map exist to fail loudly, not to run the retired pipeline.
#[test]
fn no_retired_machinery_in_serve() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut violations = Vec::new();
    // Case-sensitive on purpose: the only allowed mention of the retired
    // override is its exact env-var name (plus the migration-map pointer).
    let forbidden = [
        "PassScope",
        "ThreePassConfig",
        "TurnPipeline",
        "CmeError",
        "mm_cme::",
        "ThreePass",
        "three_pass::",
        "pass_scope",
        "legacy",
        "Legacy",
    ];
    let mut files = vec![root.clone()];
    while let Some(path) = files.pop() {
        if path.is_dir() {
            for entry in std::fs::read_dir(&path).unwrap() {
                files.push(entry.unwrap().path());
            }
            continue;
        }
        if path.extension().map(|ext| ext != "rs").unwrap_or(true) {
            continue;
        }
        let source = std::fs::read_to_string(&path).unwrap();
        let name = path.strip_prefix(&root).unwrap().display().to_string();
        for (lineno, line) in source.lines().enumerate() {
            // The migration pointer names the retired world to reject it,
            // and the archive path points at history. Neither runs anything.
            if line.contains("MM_THREE_PASS_CONFIG")
                || line.contains("migration-map")
                || line.contains("archive/legacy")
            {
                continue;
            }
            for token in forbidden {
                if line.contains(token) {
                    violations.push(format!("{name}:{}: {token}", lineno + 1));
                }
            }
        }
    }
    assert!(
        violations.is_empty(),
        "retired machinery:\n{}",
        violations.join("\n")
    );
}
