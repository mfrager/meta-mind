//! Phase 7: client-supplied history is not written to the stored transcript.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

#[tokio::test]
async fn client_history_not_rewritten() {
    let fake = common::start_fake(vec![
        common::FakeStep::Text {
            parts: vec!["First answer.".into()],
        },
        common::FakeStep::Text {
            parts: vec!["Second answer.".into()],
        },
    ])
    .await;
    let (_dir, state) = common::test_state(&fake.url);
    let app = talkd::router(state.clone());
    let session_id = talk_testkit::http::test_ulid();

    let post = |body: Value| {
        let app = app.clone();
        async move {
            let response = app
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/v1/chat/completions")
                        .header("content-type", "application/json")
                        .header("x-talk-protocol", "1")
                        .body(Body::from(body.to_string()))
                        .unwrap(),
                )
                .await
                .unwrap();
            let status = response.status();
            let bytes = response.into_body().collect().await.unwrap().to_bytes();
            let value: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            (status, value)
        }
    };

    let (status, first) = post(json!({
        "session_id": session_id,
        "stream": false,
        "messages": [
            {"role": "user", "content": "Client question."},
            {"role": "assistant", "content": "Client-owned reply."},
            {"role": "user", "content": "Current question."}
        ]
    }))
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(first["text"], "First answer.");

    // The stored transcript holds only the current user message and answer.
    let stored = state
        .runtime
        .history
        .recent_messages(&session_id, 10)
        .unwrap();
    let contents: Vec<&str> = stored.iter().map(|message| message.content.as_str()).collect();
    assert!(contents.contains(&"Current question."), "{contents:?}");
    assert!(contents.contains(&"First answer."), "{contents:?}");
    assert!(!contents.contains(&"Client question."), "{contents:?}");
    assert!(!contents.contains(&"Client-owned reply."), "{contents:?}");

    let (status, second) = post(json!({
        "session_id": session_id,
        "message": "Next question.",
        "stream": false
    }))
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(second["text"], "Second answer.");
    let last_request = fake.requests().pop().unwrap();
    let prompt = last_request.body["messages"].to_string();
    assert!(prompt.contains("Current question."), "{prompt}");
    assert!(prompt.contains("First answer."), "{prompt}");
    assert!(!prompt.contains("Client-owned reply."), "{prompt}");
    fake.shutdown();
}
