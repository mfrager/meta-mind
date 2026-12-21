//! OpenAI-compatible facade integration tests.

mod common;

use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use talkd::router;
use tower::ServiceExt;

use common::{sse_data_payloads, start_fake, test_state, FakeStep};

async fn post_json(app: &axum::Router, uri: &str, body: Value) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let value = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&bytes) }));
    (status, value)
}

async fn post_stream(app: &axum::Router, body: Value) -> (StatusCode, Vec<u8>) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/chat/completions")
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, bytes.to_vec())
}

#[tokio::test]
async fn models_lists_talk() {
    let fake = start_fake(vec![]).await;
    let (_dir, state) = test_state(&fake.url);
    let app = router(state);
    let response = app
        .oneshot(
            Request::builder()
                .uri("/v1/models")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["object"], "list");
    assert_eq!(body["data"][0]["id"], "talk");
    fake.shutdown();
}

#[tokio::test]
async fn facade_non_stream_imports_history_and_uses_config_model() {
    let fake = start_fake(vec![FakeStep::Text {
        parts: vec!["Hello from Talk.".into()],
    }])
    .await;
    let (_dir, state) = test_state(&fake.url);
    let app = router(state.clone());
    let (status, body) = post_json(
        &app,
        "/v1/chat/completions",
        json!({
            "model": "some-requested-alias",
            "stream": false,
            "messages": [
                {"role": "system", "content": "A system message to ignore."},
                {"role": "user", "content": "First user message."},
                {"role": "assistant", "content": "Earlier assistant reply."},
                {"role": "user", "content": "Second user message."}
            ]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["object"], "chat.completion");
    assert_eq!(body["model"], "talk");
    assert!(body["id"].as_str().unwrap().starts_with("chatcmpl-"));
    assert_eq!(body["choices"][0]["message"]["role"], "assistant");
    assert_eq!(body["choices"][0]["message"]["content"], "Hello from Talk.");
    assert_eq!(body["choices"][0]["finish_reason"], "stop");
    assert!(body["usage"]["total_tokens"].as_u64().unwrap() > 0);

    let seen = fake.requests();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].body["model"], "ternary-bonsai-2-4b-mlx");
    let messages = seen[0].body["messages"].as_array().unwrap();
    let joined = format!("{messages:?}");
    assert!(joined.contains("First user message."), "{joined}");
    assert!(joined.contains("Earlier assistant reply."), "{joined}");
    assert!(joined.contains("Second user message."), "{joined}");
    assert!(!joined.contains("A system message to ignore."), "{joined}");

    let sessions = state.runtime.history.list_sessions().unwrap();
    assert_eq!(sessions.len(), 1);
    let transcript = state
        .runtime
        .history
        .read_transcript_turtle(&sessions[0])
        .unwrap();
    assert!(transcript.contains("First user message."));
    assert!(transcript.contains("Earlier assistant reply."));
    assert!(transcript.contains("Second user message."));
    assert!(transcript.contains("Hello from Talk."));
    fake.shutdown();
}

#[tokio::test]
async fn facade_error_before_stream_returns_typed_http_error() {
    let fake = start_fake(vec![]).await;
    let (_dir, state) = test_state(&fake.url);
    let app = router(state);
    let body = json!({
        "model": "talk",
        "stream": true,
        "messages": [{"role": "user", "content": "Hello."}]
    });
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/chat/completions")
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(response
        .headers()
        .get("content-type")
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("application/json"));
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let value: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["error"]["code"], "upstream_unavailable");

    let (status, value) = post_json(
        &app,
        "/v1/chat/completions",
        json!({
            "model": "talk",
            "stream": false,
            "messages": [{"role": "user", "content": "Hello."}]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(value["error"]["code"], "upstream_unavailable");
    fake.shutdown();
}

#[tokio::test]
async fn facade_failure_after_first_delta_sends_error_frame_and_closes() {
    let fake = start_fake(vec![FakeStep::TextThenMalformed {
        text: "Partial".into(),
    }])
    .await;
    let (_dir, state) = test_state(&fake.url);
    let app = router(state);
    let body = json!({
        "model": "talk",
        "stream": true,
        "messages": [{"role": "user", "content": "Hello."}]
    });
    let (status, bytes) = post_stream(&app, body).await;
    assert_eq!(status, StatusCode::OK);
    let payloads = sse_data_payloads(&bytes);
    assert_eq!(payloads.len(), 2, "{payloads:?}");
    let first: Value = serde_json::from_str(&payloads[0]).unwrap();
    assert_eq!(first["object"], "chat.completion.chunk");
    assert_eq!(first["choices"][0]["delta"]["content"], "Partial");
    let second: Value = serde_json::from_str(&payloads[1]).unwrap();
    assert_eq!(second["error"]["code"], "upstream_error");
    assert!(!payloads.iter().any(|payload| payload == "[DONE]"));
    fake.shutdown();
}

#[tokio::test]
async fn facade_maps_finish_reasons_and_usage() {
    let fake = start_fake(vec![
        FakeStep::TextFinish {
            parts: vec!["Cut short.".into()],
            finish_reason: "length".into(),
        },
        FakeStep::TextFinish {
            parts: vec!["Cut short.".into()],
            finish_reason: "length".into(),
        },
    ])
    .await;
    let (_dir, state) = test_state(&fake.url);
    let app = router(state);
    let (status, body) = post_json(
        &app,
        "/v1/chat/completions",
        json!({
            "model": "talk",
            "stream": false,
            "messages": [{"role": "user", "content": "Hello."}]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["choices"][0]["finish_reason"], "length");
    assert_eq!(body["choices"][0]["message"]["content"], "Cut short.");
    assert_eq!(body["usage"]["prompt_tokens"], 13);
    assert_eq!(body["usage"]["completion_tokens"], 6);
    assert_eq!(body["usage"]["total_tokens"], 19);

    let (status, bytes) = post_stream(
        &app,
        json!({
            "model": "talk",
            "stream": true,
            "messages": [{"role": "user", "content": "Hello."}]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let payloads = sse_data_payloads(&bytes);
    assert_eq!(payloads.last().unwrap(), "[DONE]");
    let stop: Value = serde_json::from_str(&payloads[payloads.len() - 2]).unwrap();
    assert_eq!(stop["choices"][0]["finish_reason"], "length");
    assert!(stop["choices"][0]["delta"]["role"].is_null());
    assert_eq!(stop["usage"]["prompt_tokens"], 13);
    assert_eq!(stop["usage"]["completion_tokens"], 6);
    assert_eq!(stop["usage"]["total_tokens"], 19);
    fake.shutdown();
}

#[tokio::test]
async fn facade_validation_rejects_bad_messages() {
    let fake = start_fake(vec![]).await;
    let (_dir, state) = test_state(&fake.url);
    let app = router(state);
    for body in [
        json!({"model": "talk", "stream": true, "messages": []}),
        json!({
            "model": "talk",
            "stream": true,
            "messages": [{"role": "assistant", "content": "Not a user tail."}]
        }),
        json!({
            "model": "talk",
            "stream": true,
            "messages": [{"role": "user", "content": "   "}]
        }),
        json!({
            "model": "talk",
            "stream": true,
            "messages": [{"role": "user", "content": "x".repeat(40 * 1024)}]
        }),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/chat/completions")
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["error"]["code"], "bad_request");
    }
    fake.shutdown();
}

#[tokio::test]
async fn facade_client_disconnect_after_first_delta_cancels_turn() {
    let fake = start_fake(vec![
        FakeStep::TextAndToolCall {
            text: "Checking.".into(),
            id: "call-check".into(),
            command: "cat /user/name.txt".into(),
        },
        FakeStep::Delayed {
            delay: Duration::from_secs(2),
            text: "Final answer should not appear.".into(),
        },
    ])
    .await;
    let (_dir, state) = test_state(&fake.url);
    let app = router(state.clone());
    let body = json!({
        "model": "talk",
        "stream": true,
        "messages": [{"role": "user", "content": "Check my name."}]
    });
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/chat/completions")
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let mut body = response.into_body();
    let first = body
        .frame()
        .await
        .expect("first frame")
        .unwrap()
        .into_data()
        .unwrap();
    let first_text = String::from_utf8_lossy(&first);
    assert!(first_text.contains("Checking."), "{first_text}");
    drop(body);

    tokio::time::sleep(Duration::from_millis(300)).await;
    let sessions = state.runtime.history.list_sessions().unwrap();
    assert_eq!(sessions.len(), 1);
    let messages = state.runtime.history.recent_messages(&sessions[0], 20).unwrap();
    let roles: Vec<&str> = messages.iter().map(|message| message.role.as_str()).collect();
    assert_eq!(roles, vec!["user", "assistant", "tool"]);
    assert!(messages
        .iter()
        .all(|message| !message.content.contains("Final answer should not appear.")));
    fake.shutdown();
}
