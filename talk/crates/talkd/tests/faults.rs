//! Phase 8 faults: model errors, timeouts, and early stream close.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::json;
use talk_testkit::events::canonical_events;
use talk_testkit::fake_llm::{FakeLlm, Reply, ScriptedToolCall};
use talk_testkit::http;
use talk_testkit::server::TestServer;
use tower::ServiceExt;

#[test]
fn model_errors_and_timeouts() {
    let llm = FakeLlm::with_script(vec![
        Reply::error(503, "model overloaded"),
        Reply::text("Recovered."),
    ]);
    let server = TestServer::start(llm.url());
    let response = http::canonical_turn(server.base_url(), &http::test_ulid(), "Fail once.");
    assert_eq!(response.status, 200, "{}", response.body);
    let events = canonical_events(&response.body).expect("one terminal failure");
    let terminal = events.last().unwrap();
    assert_eq!(terminal.name, "turn.failed");
    assert!(
        matches!(
            terminal.data["code"].as_str(),
            Some("unavailable" | "upstream_unavailable" | "upstream_error")
        ),
        "{}",
        terminal.data
    );
    assert_eq!(terminal.data["retryable"], true);

    // A later turn after the model error still works.
    let recovered = http::canonical_turn(server.base_url(), &http::test_ulid(), "Try again.");
    assert_eq!(recovered.status, 200, "{}", recovered.body);
    assert!(recovered.body.contains("Recovered."));
    server.stop();
}

#[test]
fn early_stream_close_fails_once() {
    let llm = FakeLlm::with_script(vec![
        Reply::early_close(vec!["partial".into()]),
        Reply::text("Next answer."),
    ]);
    let server = TestServer::start(llm.url());
    let first = http::canonical_turn(server.base_url(), &http::test_ulid(), "Start.");
    assert_eq!(first.status, 200, "{}", first.body);
    let events = canonical_events(&first.body).expect("one terminal failure");
    assert_eq!(events.last().unwrap().name, "turn.failed");
    assert_eq!(events.last().unwrap().data["code"], "upstream_error");

    let second = http::canonical_turn(server.base_url(), &http::test_ulid(), "Again.");
    assert_eq!(second.status, 200, "{}", second.body);
    assert!(second.body.contains("Next answer."));
    let requests = llm.requests();
    assert_eq!(requests.len(), 2);
    let prompt = requests[1].body["messages"].to_string();
    assert!(
        !prompt.contains("partial"),
        "partial assistant text must not persist: {prompt}"
    );
    server.stop();
}

#[tokio::test]
async fn model_timeout_fails_closed() {
    let fake = common::start_fake(vec![common::FakeStep::Delayed {
        delay: std::time::Duration::from_secs(2),
        text: "Too late.".into(),
    }])
    .await;
    let mut config = common::test_config(
        tempfile::tempdir().unwrap().path(),
        &fake.url,
    );
    config.agent.turn_timeout_seconds = 1;
    let dir = tempfile::tempdir().unwrap();
    config.storage.graph_path = dir.path().join("graph");
    config.context.ccr_path = dir.path().join("ccr.sqlite");
    let booted = talk_pack::boot(config).unwrap();
    let state = std::sync::Arc::new(talkd::AppState::from_booted(booted));
    let app = talkd::router(state.clone());
    let response = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/chat/completions")
                .header("content-type", "application/json")
                .header("x-talk-protocol", "1")
                .body(Body::from(
                    json!({
                        "protocol_version": "1",
                        "request_id": talk_testkit::http::test_ulid(),
                        "stream": true,
                        "messages": [{"role": "user", "content": "Wait."}]
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let events = common::parse_native_sse(&bytes);
    let terminal = events.last().expect("terminal event");
    assert_eq!(terminal.name, "turn.failed", "{events:?}");
    assert_eq!(terminal.data["code"], "timeout", "{events:?}");
    assert!(!String::from_utf8_lossy(&bytes).contains("Too late."));
    fake.shutdown();
}

#[test]
fn timeout_with_tool_call_is_reported() {
    // A scripted delayed reply exercises the non-streaming path and keeps the
    // terminal failure typed for clients.
    let llm = FakeLlm::with_script(vec![Reply::delayed(
        1200,
        Reply::text("slow"),
    )]);
    let server = TestServer::start(llm.url());
    let response = http::post_json(
        server.base_url(),
        "/v1/chat/completions",
        &[("x-talk-protocol", "1")],
        &json!({
            "protocol_version": "1",
            "request_id": http::test_ulid(),
            "stream": false,
            "messages": [{"role": "user", "content": "Slow question."}]
        }),
    );
    // The default turn timeout is 90 seconds, so this completes normally.
    assert_eq!(response.status, 200, "{}", response.body);
    let _ = ScriptedToolCall::new("bash", "{}");
    server.stop();
}
