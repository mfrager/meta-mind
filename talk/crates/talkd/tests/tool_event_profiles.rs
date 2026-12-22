//! Phase 7: tool event shape, fixed tool list, and hidden frame control.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

async fn post_raw(
    app: &axum::Router,
    headers: &[(&str, &str)],
    body: Value,
) -> (StatusCode, String) {
    let mut builder = Request::builder()
        .method("POST")
        .uri("/v1/chat/completions")
        .header("content-type", "application/json");
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    let response = app
        .clone()
        .oneshot(builder.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).to_string())
}

#[tokio::test]
async fn data_tool_event_shape() {
    let fake = common::start_fake(vec![
        common::FakeStep::ToolCallNamed {
            id: "call-data".into(),
            name: "data".into(),
            arguments: json!({
                "items": [{"op": "set", "path": "user.name", "value": "Ada"}]
            })
            .to_string(),
        },
        common::FakeStep::Text {
            parts: vec!["Saved.".into()],
        },
    ])
    .await;
    let (_dir, state) = common::test_state(&fake.url);
    let app = talkd::router(state);
    let (status, raw) = post_raw(
        &app,
        &[("x-talk-protocol", "1")],
        json!({
            "request_id": talk_testkit::http::test_ulid(),
            "stream": true,
            "messages": [{"role": "user", "content": "Remember Ada."}]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let events = common::parse_native_sse(raw.as_bytes());
    let started = events
        .iter()
        .find(|event| event.name == "tool.started")
        .expect("tool.started");
    assert_eq!(started.data["call_id"], "call-data");
    assert_eq!(started.data["name"], "data");
    assert_eq!(started.data["command"], "data: 1 items");
    let finished = events
        .iter()
        .find(|event| event.name == "tool.finished")
        .expect("tool.finished");
    assert_eq!(finished.data["call_id"], "call-data");
    assert_eq!(finished.data["ok"], true);
    assert!(finished.data["output"].as_str().unwrap().contains("user.name"));
    assert!(finished.data.get("error").is_none());
    fake.shutdown();
}

#[tokio::test]
async fn tool_list_is_fixed() {
    let fake = common::start_fake(vec![common::FakeStep::Text {
        parts: vec!["Hi.".into()],
    }])
    .await;
    let (_dir, state) = common::test_state(&fake.url);
    let app = talkd::router(state);
    let (status, _) = post_raw(
        &app,
        &[("x-talk-protocol", "1")],
        json!({
            "request_id": talk_testkit::http::test_ulid(),
            "stream": false,
            "messages": [{"role": "user", "content": "Hi."}]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let requests = fake.requests();
    assert_eq!(requests.len(), 1);
    let tools: Vec<&str> = requests[0].body["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|tool| tool["function"]["name"].as_str())
        .collect();
    assert_eq!(tools, vec!["bash", "data", "request", "frame"]);
    // The hidden frame control is not part of the public tool order.
    assert_eq!(talk_pack::PUBLIC_TOOL_ORDER, &["bash", "data", "request"]);
    fake.shutdown();
}

#[tokio::test]
async fn hidden_frame_control_is_absent_from_all_public_streams() {
    let frame_args = json!({
        "mode": "new_frame",
        "goal": "Hidden goal",
        "status": "active",
        "known": [],
        "missing": [],
        "plan": []
    })
    .to_string();
    let fake = common::start_fake(vec![
        common::FakeStep::ToolCallNamed {
            id: "call-frame".into(),
            name: "frame".into(),
            arguments: frame_args.clone(),
        },
        common::FakeStep::Text {
            parts: vec!["Canonical.".into()],
        },
        common::FakeStep::ToolCallNamed {
            id: "call-frame-2".into(),
            name: "frame".into(),
            arguments: frame_args.clone(),
        },
        common::FakeStep::Text {
            parts: vec!["OpenAI.".into()],
        },
        common::FakeStep::ToolCallNamed {
            id: "call-frame-3".into(),
            name: "frame".into(),
            arguments: frame_args.clone(),
        },
        common::FakeStep::Text {
            parts: vec!["VCHP.".into()],
        },
    ])
    .await;
    let (_dir, state) = common::test_state(&fake.url);
    let app = talkd::router(state);
    let session_id = talk_testkit::http::test_ulid();

    let (status, canonical) = post_raw(
        &app,
        &[("x-talk-protocol", "1")],
        json!({
            "request_id": talk_testkit::http::test_ulid(),
            "stream": true,
            "messages": [{"role": "user", "content": "Canonical."}]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(!canonical.contains("call-frame"));
    assert!(!canonical.contains("Hidden goal"));

    let (status, openai) = post_raw(
        &app,
        &[],
        json!({
            "model": "talk",
            "stream": true,
            "messages": [{"role": "user", "content": "OpenAI."}]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(!openai.contains("call-frame"));
    assert!(!openai.contains("Hidden goal"));

    let (status, vchp) = post_raw(
        &app,
        &[("x-voice-protocol", "1")],
        json!({
            "protocol_version": "1",
            "request_id": talk_testkit::http::test_ulid(),
            "session_id": session_id,
            "turn_id": talk_testkit::http::test_ulid(),
            "model": "talk",
            "stream": true,
            "messages": [{"role": "user", "content": "VCHP."}]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(!vchp.contains("call-frame"));
    assert!(!vchp.contains("Hidden goal"));
    fake.shutdown();
}
