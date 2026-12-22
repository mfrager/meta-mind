//! Phase 7: full turn integration with prompt, tool order, frame, and data.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

async fn canonical_stream(app: &axum::Router, body: Value) -> Vec<common::NativeEvent> {
    let response = app
        .clone()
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
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    common::parse_native_sse(&bytes)
}

#[tokio::test]
async fn full_turn_uses_prompt_tools_frame_data_and_one_terminal() {
    let fake = common::start_fake(vec![
        common::FakeStep::ToolCallNamed {
            id: "call-frame".into(),
            name: "frame".into(),
            arguments: json!({
                "mode": "new_frame",
                "goal": "Set the user's name",
                "status": "active",
                "known": [],
                "missing": [],
                "plan": []
            })
            .to_string(),
        },
        common::FakeStep::ToolCallNamed {
            id: "call-data".into(),
            name: "data".into(),
            arguments: json!({
                "items": [{"op": "set", "path": "user.name", "value": "Ada"}]
            })
            .to_string(),
        },
        common::FakeStep::Text {
            parts: vec!["Saved. ".into(), "Hello Ada.".into()],
        },
    ])
    .await;
    let (_dir, state) = common::test_state(&fake.url);
    let app = talkd::router(state.clone());
    let events = canonical_stream(
        &app,
        json!({
            "request_id": talk_testkit::http::test_ulid(),
            "turn_id": talk_testkit::http::test_ulid(),
            "stream": true,
            "messages": [{"role": "user", "content": "My name is Ada."}]
        }),
    )
    .await;

    let names: Vec<&str> = events.iter().map(|event| event.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "turn.started",
            "tool.started",
            "tool.finished",
            "text.delta",
            "text.delta",
            "turn.completed"
        ]
    );
    // The hidden frame control creates no public tool event.
    assert!(!events.iter().any(|event| event.name.contains("frame")));
    let text: String = events
        .iter()
        .filter(|event| event.name == "text.delta")
        .filter_map(|event| event.data["delta"].as_str())
        .collect();
    assert_eq!(text, "Saved. Hello Ada.");
    let done = events.last().unwrap();
    assert_eq!(done.data["text"], text);
    assert_eq!(done.data["steps"], 3);

    let requests = fake.requests();
    assert_eq!(requests.len(), 3);
    for request in &requests {
        let tools: Vec<&str> = request.body["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|tool| tool["function"]["name"].as_str())
            .collect();
        assert_eq!(tools, vec!["bash", "data", "request", "frame"]);
        let system = request.body["messages"][0]["content"]
            .as_str()
            .unwrap_or_default();
        assert!(!system.is_empty());
    }
    assert_eq!(
        state.runtime.data.get(&talk_pack::DataPath::new("user.name")).unwrap().unwrap().value,
        "Ada"
    );
    let frame = state.runtime.frames.active_frame(
        events[0].data["session_id"].as_str().unwrap(),
    )
    .unwrap()
    .expect("active frame");
    assert_eq!(frame["goal"], "Set the user's name");
    fake.shutdown();
}
