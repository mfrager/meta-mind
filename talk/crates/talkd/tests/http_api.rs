//! Native HTTP API integration tests: sessions, turns, SSE, cancel, VFS transcripts.

mod common;

use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use talkd::router;
use tower::ServiceExt;

use common::{
    parse_native_sse, start_fake, test_state, FakeServer, FakeStep, NativeEvent,
};

async fn request_json(
    app: &axum::Router,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    let body = match body {
        Some(value) => {
            builder = builder.header("content-type", "application/json");
            Body::from(value.to_string())
        }
        None => Body::empty(),
    };
    let response = app
        .clone()
        .oneshot(builder.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let value = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&bytes) }));
    (status, value)
}

async fn get_events(
    app: &axum::Router,
    url: &str,
    last_event_id: Option<u64>,
) -> (StatusCode, String, Vec<NativeEvent>) {
    let mut builder = Request::builder().method("GET").uri(url);
    if let Some(id) = last_event_id {
        builder = builder.header("last-event-id", id.to_string());
    }
    let response = app
        .clone()
        .oneshot(builder.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let cache = response
        .headers()
        .get("cache-control")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_string();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, cache, parse_native_sse(&bytes))
}

fn event_names(events: &[NativeEvent]) -> Vec<&str> {
    events.iter().map(|event| event.name.as_str()).collect()
}

fn assert_contiguous_ids(events: &[NativeEvent]) {
    for (index, event) in events.iter().enumerate() {
        assert_eq!(event.id, index as u64 + 1, "event ids must start at 1");
    }
}

#[tokio::test]
async fn native_turn_streams_events_replays_and_transcript_is_in_vfs() {
    let fake = start_fake(vec![
        FakeStep::ToolCallNamed {
            id: "call-write".into(),
            name: "data".into(),
            arguments: json!({"items": [{"op": "set", "path": "user.name", "value": "Ada"}]})
                .to_string(),
        },
        FakeStep::Text {
            parts: vec!["Saved. ".into(), "Ada is set.".into()],
        },
    ])
    .await;
    let (_dir, state) = test_state(&fake.url);
    let app = router(state.clone());

    let (status, created) = request_json(&app, "POST", "/v1/sessions", None).await;
    assert_eq!(status, StatusCode::CREATED);
    let session_id = created["session_id"].as_str().unwrap().to_string();

    let (status, started) = request_json(
        &app,
        "POST",
        &format!("/v1/sessions/{session_id}/turns"),
        Some(json!({"message": "My name is Ada. Save it to /user/name.txt."})),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let turn_id = started["turn_id"].as_str().unwrap().to_string();
    let events_url = started["events_url"].as_str().unwrap().to_string();
    assert_eq!(events_url, format!("/v1/sessions/{session_id}/turns/{turn_id}/events"));

    let (status, cache, events) = get_events(&app, &events_url, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cache, "no-cache");
    assert_eq!(
        event_names(&events),
        vec![
            "turn.started",
            "tool.started",
            "tool.finished",
            "text.delta",
            "text.delta",
            "turn.completed"
        ]
    );
    assert_contiguous_ids(&events);
    assert_eq!(events[0].data["session_id"], session_id);
    assert_eq!(events[0].data["turn_id"], turn_id);
    assert!(events[0].data["request_id"].as_str().is_some());
    assert_eq!(events[0].data["model"], "ternary-bonsai-2-4b-mlx");
    assert!(events[0].data["created_at"].as_str().is_some());
    assert_eq!(events[1].data["command"], "data: 1 items");
    assert_eq!(events[2].data["ok"], true);
    assert_eq!(events[3].data["seq"], 0);
    assert_eq!(events[3].data["delta"], "Saved. ");
    assert_eq!(events[4].data["seq"], 1);
    assert_eq!(events[4].data["delta"], "Ada is set.");
    assert_eq!(events[5].data["request_id"], events[0].data["request_id"]);
    assert_eq!(events[5].data["session_id"], session_id);
    assert_eq!(events[5].data["turn_id"], turn_id);
    assert_eq!(events[5].data["model"], "ternary-bonsai-2-4b-mlx");
    assert_eq!(events[5].data["text"], "Saved. Ada is set.");
    assert_eq!(events[5].data["finish_reason"], "stop");
    assert_eq!(events[5].data["delta_count"], 2);
    assert_eq!(events[5].data["steps"], 2);
    assert_eq!(events[5].data["usage"]["input_tokens"], 13);
    assert_eq!(events[5].data["usage"]["output_tokens"], 6);
    assert_eq!(events[5].data["usage"]["total_tokens"], 19);

    assert_eq!(
        state.runtime.identity.read_name().unwrap().as_deref(),
        Some("Ada")
    );
    assert!(state.runtime.files.list("/sessions").unwrap().contains(&session_id));
    let transcript_path = format!("/sessions/{session_id}/transcript.ttl");
    let transcript =
        String::from_utf8(state.runtime.files.read(&transcript_path).unwrap()).unwrap();
    assert!(transcript.contains("My name is Ada"), "{transcript}");
    assert!(transcript.contains("Saved. Ada is set."), "{transcript}");
    assert_eq!(
        transcript,
        state.runtime.history.read_transcript_turtle(&session_id).unwrap()
    );

    // Reconnect after completion with Last-Event-ID resumes at event 2.
    let (status, _, replay) = get_events(&app, &events_url, Some(1)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        event_names(&replay),
        vec![
            "tool.started",
            "tool.finished",
            "text.delta",
            "text.delta",
            "turn.completed"
        ]
    );
    assert_eq!(replay.first().unwrap().id, 2);
    assert_eq!(replay.last().unwrap().id, 6);

    let seen = fake.requests();
    assert!(!seen.is_empty());
    assert!(seen.iter().all(|request| request.auth.is_none()));
    assert_eq!(seen[0].body["model"], "ternary-bonsai-2-4b-mlx");
    assert_eq!(seen[0].body["tools"][0]["function"]["name"], "bash");
    fake.shutdown();
}

#[tokio::test]
async fn native_messages_input_uses_client_history_and_generation() {
    let fake = start_fake(vec![FakeStep::Text {
        parts: vec!["Ada.".into()],
    }])
    .await;
    let (_dir, state) = test_state(&fake.url);
    let app = router(state.clone());
    let (_, created) = request_json(&app, "POST", "/v1/sessions", None).await;
    let session_id = created["session_id"].as_str().unwrap().to_string();

    let (status, started) = request_json(
        &app,
        "POST",
        &format!("/v1/sessions/{session_id}/turns"),
        Some(json!({
            "messages": [
                {"role": "system", "content": "Be brief."},
                {"role": "user", "content": "My name is Ada."},
                {"role": "assistant", "content": "Noted."},
                {"role": "user", "content": "What is my name?"}
            ],
            "generation": {"max_tokens": 900, "temperature": 1.0}
        })),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{started}");
    let events_url = started["events_url"].as_str().unwrap().to_string();
    let (_, _, events) = get_events(&app, &events_url, None).await;
    assert_eq!(events.last().unwrap().name, "turn.completed");
    assert_eq!(events.last().unwrap().data["text"], "Ada.");
    let seen = fake.requests();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].body["max_tokens"], 192);
    assert_eq!(seen[0].body["temperature"], 1.0);
    let prompt = seen[0].body.to_string();
    assert!(prompt.contains("My name is Ada."), "{prompt}");
    assert!(prompt.contains("What is my name?"), "{prompt}");
    let messages = state.runtime.history.recent_messages(&session_id, 10).unwrap();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0].content, "What is my name?");
    assert_eq!(messages[1].content, "Ada.");

    let (status, error) = request_json(
        &app,
        "POST",
        &format!("/v1/sessions/{session_id}/turns"),
        Some(json!({"message": "x", "messages": [{"role": "user", "content": "y"}]})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["error"]["code"], "bad_request");
    fake.shutdown();
}

#[tokio::test]
async fn native_second_turn_conflict_and_delete_cancel() {
    let fake = start_fake(vec![
        FakeStep::Delayed {
            delay: Duration::from_millis(1000),
            text: "Too late.".into(),
        },
        FakeStep::Text {
            parts: vec!["Fresh answer.".into()],
        },
    ])
    .await;
    let (_dir, state) = test_state(&fake.url);
    let app = router(state.clone());
    let (_, created) = request_json(&app, "POST", "/v1/sessions", None).await;
    let session_id = created["session_id"].as_str().unwrap().to_string();

    let turn_uri = format!("/v1/sessions/{session_id}/turns");
    let (status, started) = request_json(
        &app,
        "POST",
        &turn_uri,
        Some(json!({"message": "Take your time."})),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let turn_id = started["turn_id"].as_str().unwrap().to_string();

    let (status, conflict) = request_json(
        &app,
        "POST",
        &turn_uri,
        Some(json!({"message": "Second turn."})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(conflict["error"]["code"], "turn_in_progress");

    for _ in 0..100 {
        if !fake.requests().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(!fake.requests().is_empty(), "model call started");

    let (status, _) = request_json(
        &app,
        "DELETE",
        &format!("/v1/sessions/{session_id}/turns/{turn_id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);

    let (_, _, events) = get_events(
        &app,
        &format!("/v1/sessions/{session_id}/turns/{turn_id}/events"),
        None,
    )
    .await;
    assert_eq!(events.last().unwrap().name, "turn.cancelled");
    assert!(!events.iter().any(|event| event.name == "turn.completed"));
    let messages = state.runtime.history.recent_messages(&session_id, 10).unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].role, "user");

    // A cancelled turn frees the session for another turn.
    let (status, next) = request_json(
        &app,
        "POST",
        &turn_uri,
        Some(json!({"message": "Try again."})),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let next_id = next["turn_id"].as_str().unwrap().to_string();
    let (_, _, next_events) = get_events(
        &app,
        &format!("/v1/sessions/{session_id}/turns/{next_id}/events"),
        None,
    )
    .await;
    assert_eq!(next_events.last().unwrap().name, "turn.completed");
    assert_eq!(next_events.last().unwrap().data["text"], "Fresh answer.");
    fake.shutdown();
}

#[tokio::test]
async fn native_disconnect_keeps_turn_and_last_event_id_resumes() {
    let fake = start_fake(vec![FakeStep::Delayed {
        delay: Duration::from_millis(350),
        text: "Eventually.".into(),
    }])
    .await;
    let (_dir, state) = test_state(&fake.url);
    let app = router(state.clone());
    let (_, created) = request_json(&app, "POST", "/v1/sessions", None).await;
    let session_id = created["session_id"].as_str().unwrap().to_string();
    let (_, started) = request_json(
        &app,
        "POST",
        &format!("/v1/sessions/{session_id}/turns"),
        Some(json!({"message": "Wait for it."})),
    )
    .await;
    let events_url = started["events_url"].as_str().unwrap().to_string();

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(&events_url)
                .body(Body::empty())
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
    assert!(first_text.contains("event: turn.started"), "{first_text}");
    drop(body);

    tokio::time::sleep(Duration::from_millis(600)).await;
    let (status, _, replay) = get_events(&app, &events_url, Some(1)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        event_names(&replay),
        vec!["text.delta", "turn.completed"]
    );
    assert_eq!(replay.last().unwrap().data["text"], "Eventually.");
    let messages = state.runtime.history.recent_messages(&session_id, 10).unwrap();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[1].role, "assistant");
    assert_eq!(messages[1].content, "Eventually.");
    fake.shutdown();
}

#[tokio::test]
async fn native_validation_and_unknown_resources_are_typed() {
    let fake = start_fake(vec![]).await;
    let (_dir, state) = test_state(&fake.url);
    let app = router(state.clone());
    let (_, created) = request_json(&app, "POST", "/v1/sessions", None).await;
    let session_id = created["session_id"].as_str().unwrap().to_string();

    let (status, error) = request_json(
        &app,
        "POST",
        &format!("/v1/sessions/{session_id}/turns"),
        Some(json!({"message": "   "})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["error"]["code"], "bad_request");

    let (status, error) = request_json(
        &app,
        "POST",
        &format!("/v1/sessions/{session_id}/turns"),
        Some(json!({"message": "x".repeat(40 * 1024)})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["error"]["code"], "bad_request");

    let (status, error) = request_json(
        &app,
        "POST",
        "/v1/sessions/missing/turns",
        Some(json!({"message": "Hello."})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error["error"]["code"], "not_found");

    let (status, error) = request_json(
        &app,
        "GET",
        &format!("/v1/sessions/{session_id}/turns/missing/events"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error["error"]["code"], "not_found");

    let (status, error) = request_json(
        &app,
        "DELETE",
        &format!("/v1/sessions/{session_id}/turns/missing"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error["error"]["code"], "not_found");
    fake.shutdown();
}

#[tokio::test]
async fn two_sessions_run_at_once_without_mixing_events_or_messages() {
    let fake = start_fake(vec![
        FakeStep::Delayed {
            delay: Duration::from_millis(300),
            text: "Reply alpha.".into(),
        },
        FakeStep::Delayed {
            delay: Duration::from_millis(50),
            text: "Reply beta.".into(),
        },
    ])
    .await;
    let (_dir, state) = test_state(&fake.url);
    let app = router(state.clone());
    let (_, alpha) = request_json(&app, "POST", "/v1/sessions", None).await;
    let (_, beta) = request_json(&app, "POST", "/v1/sessions", None).await;
    let alpha_session = alpha["session_id"].as_str().unwrap().to_string();
    let beta_session = beta["session_id"].as_str().unwrap().to_string();

    let (_, alpha_turn) = request_json(
        &app,
        "POST",
        &format!("/v1/sessions/{alpha_session}/turns"),
        Some(json!({"message": "Hello alpha."})),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(80)).await;
    let (_, beta_turn) = request_json(
        &app,
        "POST",
        &format!("/v1/sessions/{beta_session}/turns"),
        Some(json!({"message": "Hello beta."})),
    )
    .await;

    let alpha_url = alpha_turn["events_url"].as_str().unwrap().to_string();
    let beta_url = beta_turn["events_url"].as_str().unwrap().to_string();
    let (_, _, alpha_events) = get_events(&app, &alpha_url, None).await;
    let (_, _, beta_events) = get_events(&app, &beta_url, None).await;

    assert_contiguous_ids(&alpha_events);
    assert_contiguous_ids(&beta_events);
    assert_eq!(alpha_events[0].data["session_id"], alpha_session);
    assert_eq!(beta_events[0].data["session_id"], beta_session);
    assert_eq!(alpha_events.last().unwrap().data["text"], "Reply alpha.");
    assert_eq!(beta_events.last().unwrap().data["text"], "Reply beta.");
    assert!(!alpha_events
        .iter()
        .any(|event| event.data.to_string().contains("beta")));
    assert!(!beta_events
        .iter()
        .any(|event| event.data.to_string().contains("alpha")));

    let alpha_transcript = String::from_utf8(
        state
            .runtime
            .files
            .read(&format!("/sessions/{alpha_session}/transcript.ttl"))
            .unwrap(),
    )
    .unwrap();
    let beta_transcript = String::from_utf8(
        state
            .runtime
            .files
            .read(&format!("/sessions/{beta_session}/transcript.ttl"))
            .unwrap(),
    )
    .unwrap();
    assert!(alpha_transcript.contains("Hello alpha."));
    assert!(alpha_transcript.contains("Reply alpha."));
    assert!(!alpha_transcript.contains("beta"));
    assert!(beta_transcript.contains("Hello beta."));
    assert!(beta_transcript.contains("Reply beta."));
    assert!(!beta_transcript.contains("alpha"));
    fake.shutdown();
}

#[allow(dead_code)]
fn _assert_fake_send(_: FakeServer) {}
