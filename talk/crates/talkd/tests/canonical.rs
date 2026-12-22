//! Canonical Talk protocol integration tests.

mod common;

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use talkd::router;
use talk_protocol::is_lowercase_ulid;
use tower::ServiceExt;

use common::{parse_native_sse, start_fake, test_state, FakeServer, FakeStep, NativeEvent};

fn test_id() -> String {
    static GENERATOR: OnceLock<Mutex<ulid::Generator>> = OnceLock::new();
    let mut generator = GENERATOR
        .get_or_init(|| Mutex::new(ulid::Generator::new()))
        .lock()
        .unwrap();
    generator
        .generate()
        .unwrap_or_else(|_| ulid::Ulid::from_datetime(SystemTime::now()))
        .to_string()
        .to_ascii_lowercase()
}

fn event_names(events: &[NativeEvent]) -> Vec<&str> {
    events.iter().map(|event| event.name.as_str()).collect()
}

fn delta_text(events: &[NativeEvent]) -> String {
    events
        .iter()
        .filter_map(|event| {
            (event.name == "text.delta").then(|| event.data["delta"].as_str().unwrap())
        })
        .collect()
}

async fn request_raw(
    app: &axum::Router,
    method: &str,
    uri: &str,
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> (StatusCode, Value, Vec<u8>) {
    let mut builder = Request::builder().method(method).uri(uri);
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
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
    (status, value, bytes.to_vec())
}

async fn post_canonical(
    app: &axum::Router,
    body: Value,
    headers: &[(&str, &str)],
) -> (StatusCode, Value) {
    let mut all = vec![("x-talk-protocol", "1")];
    all.extend_from_slice(headers);
    let (status, value, _) = request_raw(app, "POST", "/v1/chat/completions", &all, Some(body)).await;
    (status, value)
}

async fn post_canonical_stream(
    app: &axum::Router,
    body: Value,
    headers: &[(&str, &str)],
) -> (StatusCode, axum::body::Body) {
    let mut builder = Request::builder()
        .method("POST")
        .uri("/v1/chat/completions")
        .header("content-type", "application/json")
        .header("x-talk-protocol", "1");
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    let response = app
        .clone()
        .oneshot(builder.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    (response.status(), response.into_body())
}

async fn collect_events(body: axum::body::Body) -> Vec<NativeEvent> {
    let bytes = body.collect().await.unwrap().to_bytes();
    parse_native_sse(&bytes)
}

async fn collect_stream(
    app: &axum::Router,
    body: Value,
    headers: &[(&str, &str)],
) -> Vec<NativeEvent> {
    let (status, body) = post_canonical_stream(app, body, headers).await;
    assert_eq!(status, StatusCode::OK);
    collect_events(body).await
}

async fn cancel_request(
    app: &axum::Router,
    request_id: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let (status, value, _) = request_raw(
        app,
        "POST",
        &format!("/v1/requests/{request_id}/cancel"),
        &[],
        body,
    )
    .await;
    (status, value)
}

#[tokio::test]
async fn canonical_stream_has_tool_events_sequences_and_exact_text() {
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
    let request_id = test_id();
    let turn_id = test_id();

    let events = collect_stream(
        &app,
        json!({
            "request_id": request_id,
            "turn_id": turn_id,
            "stream": true,
            "messages": [{"role": "user", "content": "My name is Ada."}],
            "generation": {"temperature": 0.7, "max_tokens": 192},
            "metadata": {"client": "canonical-test"}
        }),
        &[],
    )
    .await;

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
    for (index, event) in events.iter().enumerate() {
        assert_eq!(event.id, index as u64 + 1);
    }
    assert_eq!(events[0].data["request_id"], request_id);
    assert_eq!(events[0].data["turn_id"], turn_id);
    let session_id = events[0].data["session_id"].as_str().unwrap().to_string();
    assert!(is_lowercase_ulid(&session_id));
    assert!(events[0].data["created_at"].as_str().is_some());
    assert_eq!(events[1].data["name"], "data");
    assert_eq!(events[1].data["command"], "data: 1 items");
    assert_eq!(events[2].data["ok"], true);
    assert_eq!(events[3].data["seq"], 0);
    assert_eq!(events[4].data["seq"], 1);
    assert_eq!(delta_text(&events), "Saved. Ada is set.");
    let done = events.last().unwrap();
    assert_eq!(done.data["text"], delta_text(&events));
    assert_eq!(done.data["delta_count"], 2);
    assert_eq!(done.data["finish_reason"], "stop");
    assert_eq!(done.data["steps"], 2);
    assert_eq!(
        done.data["usage"]["input_tokens"].as_u64().unwrap()
            + done.data["usage"]["output_tokens"].as_u64().unwrap(),
        done.data["usage"]["total_tokens"].as_u64().unwrap()
    );
    assert_eq!(state.runtime.identity.read_name().unwrap().as_deref(), Some("Ada"));
    fake.shutdown();
}

#[tokio::test]
async fn canonical_complete_response_includes_tools_and_creates_session() {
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
    let session_id = test_id();
    let request_id = test_id();

    let (status, body) = post_canonical(
        &app,
        json!({
            "request_id": request_id,
            "session_id": session_id,
            "stream": false,
            "messages": [{"role": "user", "content": "Save Ada."}]
        }),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["request_id"], request_id);
    assert_eq!(body["session_id"], session_id);
    assert_eq!(body["text"], "Saved. Ada is set.");
    assert_eq!(body["finish_reason"], "stop");
    assert_eq!(body["steps"], 2);
    assert!(body.get("delta_count").is_none());
    assert_eq!(body["tools"][0]["call_id"], "call-write");
    assert_eq!(body["tools"][0]["name"], "data");
    assert_eq!(body["tools"][0]["ok"], true);
    assert!(body["tools"][0].get("output").is_some());
    assert_eq!(body["usage"]["input_tokens"], 13);
    assert_eq!(body["usage"]["output_tokens"], 6);
    assert_eq!(body["usage"]["total_tokens"], 19);
    assert!(state.runtime.history.session_exists(&session_id).unwrap());
    assert_eq!(state.runtime.identity.read_name().unwrap().as_deref(), Some("Ada"));
    fake.shutdown();
}

#[tokio::test]
async fn canonical_message_input_uses_server_history_and_messages_input_is_client_owned() {
    let fake = start_fake(vec![
        FakeStep::Text {
            parts: vec!["First answer.".into()],
        },
        FakeStep::Text {
            parts: vec!["Second answer.".into()],
        },
    ])
    .await;
    let (_dir, state) = test_state(&fake.url);
    let app = router(state.clone());
    let session_id = test_id();

    let (status, first) = post_canonical(
        &app,
        json!({
            "session_id": session_id,
            "messages": [
                {"role": "user", "content": "First question."},
                {"role": "assistant", "content": "Earlier client reply."},
                {"role": "user", "content": "Second question."}
            ],
            "stream": false
        }),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(first["session_id"], session_id);

    let (status, second) = post_canonical(
        &app,
        json!({
            "session_id": session_id,
            "message": "Third question.",
            "stream": false
        }),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(second["text"], "Second answer.");

    let seen = fake.requests();
    assert_eq!(seen.len(), 2);
    let first_prompt = format!("{:?}", seen[0].body["messages"]);
    assert!(first_prompt.contains("First question."), "{first_prompt}");
    assert!(first_prompt.contains("Earlier client reply."), "{first_prompt}");
    assert!(first_prompt.contains("Second question."), "{first_prompt}");
    assert!(!first_prompt.contains("First answer."), "{first_prompt}");

    let second_prompt = format!("{:?}", seen[1].body["messages"]);
    assert!(second_prompt.contains("Second question."), "{second_prompt}");
    assert!(second_prompt.contains("First answer."), "{second_prompt}");
    assert!(second_prompt.contains("Third question."), "{second_prompt}");
    fake.shutdown();
}

#[tokio::test]
async fn canonical_messages_without_session_creates_one_and_unknown_message_session_is_404() {
    let fake = start_fake(vec![FakeStep::Text {
        parts: vec!["Hello.".into()],
    }])
    .await;
    let (_dir, state) = test_state(&fake.url);
    let app = router(state.clone());

    let (status, body) = post_canonical(
        &app,
        json!({
            "stream": false,
            "messages": [{"role": "user", "content": "Hello."}]
        }),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let created = body["session_id"].as_str().unwrap().to_string();
    assert!(is_lowercase_ulid(&created));
    assert!(state.runtime.history.session_exists(&created).unwrap());

    let missing = test_id();
    let (status, error) = post_canonical(
        &app,
        json!({
            "session_id": missing,
            "message": "Server history needs a session.",
            "stream": false
        }),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error["error"]["code"], "not_found");
    fake.shutdown();
}

#[tokio::test]
async fn canonical_validation_and_profile_errors_use_common_envelope() {
    let fake = start_fake(vec![]).await;
    let (_dir, state) = test_state(&fake.url);
    let app = router(state);

    let cases = [
        (
            json!({"messages": [{"role": "user", "content": "x"}], "message": "x"}),
            StatusCode::BAD_REQUEST,
            "invalid_request",
        ),
        (json!({}), StatusCode::BAD_REQUEST, "invalid_request"),
        (
            json!({"messages": [{"role": "user", "content": "   "}]}),
            StatusCode::BAD_REQUEST,
            "invalid_request",
        ),
        (
            json!({"messages": [{"role": "user", "content": "x".repeat(33 * 1024)}]}),
            StatusCode::PAYLOAD_TOO_LARGE,
            "context_too_large",
        ),
        (
            json!({"messages": [{"role": "user", "content": "x"}], "generation": {"temperature": 3.0}}),
            StatusCode::BAD_REQUEST,
            "invalid_request",
        ),
        (
            json!({"request_id": "NOT-A-ULID", "messages": [{"role": "user", "content": "x"}]}),
            StatusCode::BAD_REQUEST,
            "invalid_request",
        ),
        (
            json!({"message": "Needs a session"}),
            StatusCode::BAD_REQUEST,
            "invalid_request",
        ),
    ];
    for (body, expected_status, expected_code) in cases {
        let (status, value) = post_canonical(&app, body, &[]).await;
        assert_eq!(status, expected_status, "{value}");
        assert_eq!(value["error"]["code"], expected_code, "{value}");
        assert!(value["error"]["retryable"].is_boolean(), "{value}");
    }

    let (status, value, _) = request_raw(
        &app,
        "POST",
        "/v1/chat/completions",
        &[("x-talk-protocol", "2")],
        Some(json!({"messages": [{"role": "user", "content": "x"}]})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(value["error"]["code"], "invalid_request");

    let (status, value, _) = request_raw(
        &app,
        "POST",
        "/v1/chat/completions",
        &[("x-talk-protocol", "1"), ("x-voice-protocol", "1")],
        Some(json!({"messages": [{"role": "user", "content": "x"}]})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(value["error"]["code"], "invalid_request");

    let id_a = test_id();
    let id_b = test_id();
    let (status, value) = post_canonical(
        &app,
        json!({"request_id": id_a, "messages": [{"role": "user", "content": "x"}]}),
        &[("x-request-id", &id_b)],
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(value["error"]["code"], "invalid_request");
    fake.shutdown();
}

#[tokio::test]
async fn canonical_midstream_failure_ends_with_failed_event() {
    let fake = start_fake(vec![FakeStep::TextThenMalformed {
        text: "Partial".into(),
    }])
    .await;
    let (_dir, state) = test_state(&fake.url);
    let app = router(state);

    let events = collect_stream(
        &app,
        json!({
            "stream": true,
            "messages": [{"role": "user", "content": "Hello."}]
        }),
        &[],
    )
    .await;
    assert_eq!(
        event_names(&events),
        vec!["turn.started", "text.delta", "turn.failed"]
    );
    assert_eq!(delta_text(&events), "Partial");
    let failed = events.last().unwrap();
    assert_eq!(failed.data["code"], "upstream_error");
    assert_eq!(failed.data["retryable"], true);
    assert!(!events.iter().any(|event| event.name == "turn.completed"));
    fake.shutdown();
}

#[tokio::test]
async fn canonical_conflicts_second_turn_duplicate_turn_id_and_mismatched_cancel() {
    let fake = start_fake(vec![
        FakeStep::Delayed {
            delay: Duration::from_millis(600),
            text: "Too late.".into(),
        },
        FakeStep::Text {
            parts: vec!["Done.".into()],
        },
    ])
    .await;
    let (_dir, state) = test_state(&fake.url);
    let app = router(state.clone());
    let (status, created, _) = request_raw(&app, "POST", "/v1/sessions", &[], None).await;
    assert_eq!(status, StatusCode::CREATED);
    let session_id = created["session_id"].as_str().unwrap().to_string();
    let (status, _, _) = request_raw(
        &app,
        "POST",
        &format!("/v1/sessions/{session_id}/turns"),
        &[],
        Some(json!({"message": "Busy."})),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);

    let (status, conflict) = post_canonical(
        &app,
        json!({
            "session_id": session_id,
            "message": "Second turn.",
            "stream": false
        }),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(conflict["error"]["code"], "turn_in_progress");
    assert!(conflict["error"]["details"]["turn_id"].is_string());

    let turn_id = test_id();
    let request_id = test_id();
    let (status, _) = post_canonical(
        &app,
        json!({
            "request_id": request_id,
            "turn_id": turn_id,
            "stream": false,
            "messages": [{"role": "user", "content": "First."}]
        }),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, duplicate) = post_canonical(
        &app,
        json!({
            "request_id": test_id(),
            "turn_id": turn_id,
            "stream": false,
            "messages": [{"role": "user", "content": "Other."}]
        }),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(duplicate["error"]["code"], "request_conflict");

    let (status, mismatch) = cancel_request(
        &app,
        &request_id,
        Some(json!({"session_id": test_id(), "reason": "user_stop"})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(mismatch["error"]["code"], "request_conflict");
    fake.shutdown();
}

#[tokio::test]
async fn canonical_idempotency_returns_complete_result_and_rejects_conflicts() {
    let fake = start_fake(vec![FakeStep::Text {
        parts: vec!["Done.".into()],
    }])
    .await;
    let (_dir, state) = test_state(&fake.url);
    let app = router(state);
    let request_id = test_id();
    let key = test_id();
    let body = json!({
        "request_id": request_id,
        "stream": false,
        "messages": [{"role": "user", "content": "Hello."}]
    });
    let headers = [("idempotency-key", key.as_str())];

    let (status, first) = post_canonical(&app, body.clone(), &headers).await;
    assert_eq!(status, StatusCode::OK);
    let (status, second) = post_canonical(&app, body.clone(), &headers).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(second["text"], first["text"]);
    assert_eq!(fake.requests().len(), 1);

    let (status, conflict) = post_canonical(
        &app,
        json!({
            "request_id": request_id,
            "stream": false,
            "messages": [{"role": "user", "content": "Different body."}]
        }),
        &headers,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(conflict["error"]["code"], "request_conflict");
    fake.shutdown();
}

#[tokio::test]
async fn canonical_idempotency_conflicts_while_running_and_for_completed_stream() {
    let fake = start_fake(vec![
        FakeStep::Delayed {
            delay: Duration::from_millis(700),
            text: "Slow.".into(),
        },
        FakeStep::Text {
            parts: vec!["Fast.".into()],
        },
    ])
    .await;
    let (_dir, state) = test_state(&fake.url);
    let app = router(state);

    let running_id = test_id();
    let running_body = json!({
        "request_id": running_id,
        "stream": true,
        "messages": [{"role": "user", "content": "Slow."}]
    });
    let (status, running_body_stream) = post_canonical_stream(&app, running_body.clone(), &[]).await;
    assert_eq!(status, StatusCode::OK);
    let (status, conflict) = post_canonical(&app, running_body, &[]).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(conflict["error"]["code"], "request_conflict");
    assert_eq!(conflict["error"]["details"]["status"], "running");
    drop(running_body_stream);

    let completed_id = test_id();
    let completed_body = json!({
        "request_id": completed_id,
        "stream": true,
        "messages": [{"role": "user", "content": "Fast."}]
    });
    let events = collect_stream(&app, completed_body.clone(), &[]).await;
    assert_eq!(events.last().unwrap().name, "turn.completed");
    let (status, conflict) = post_canonical(&app, completed_body, &[]).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(conflict["error"]["details"]["status"], "completed");
    fake.shutdown();
}

#[tokio::test]
async fn canonical_cancel_by_request_id_covers_active_terminal_unknown_and_mismatch() {
    let fake = start_fake(vec![
        FakeStep::Delayed {
            delay: Duration::from_millis(1000),
            text: "Too late.".into(),
        },
        FakeStep::Text {
            parts: vec!["Finished.".into()],
        },
    ])
    .await;
    let (_dir, state) = test_state(&fake.url);
    let app = router(state);

    let active_id = test_id();
    let (status, active_stream) = post_canonical_stream(
        &app,
        json!({
            "request_id": active_id,
            "stream": true,
            "messages": [{"role": "user", "content": "Wait."}]
        }),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let _ = &active_stream;
    let (status, cancel) = cancel_request(
        &app,
        &active_id,
        Some(json!({"reason": "user_barge_in"})),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(cancel["request_id"], active_id);
    assert_eq!(cancel["status"], "cancellation_requested");
    let events = collect_events(active_stream).await;
    assert_eq!(
        event_names(&events),
        vec!["turn.started", "turn.cancelled"]
    );
    assert_eq!(events.last().unwrap().data["reason"], "user_barge_in");

    let (status, cancel_again) = cancel_request(&app, &active_id, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cancel_again["status"], "cancelled");

    let completed_id = test_id();
    let events = collect_stream(
        &app,
        json!({
            "request_id": completed_id,
            "stream": true,
            "messages": [{"role": "user", "content": "Quick."}]
        }),
        &[],
    )
    .await;
    let session_id = events[0].data["session_id"].as_str().unwrap().to_string();
    assert_eq!(events.last().unwrap().name, "turn.completed");
    let (status, cancel_done) = cancel_request(&app, &completed_id, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cancel_done["status"], "completed");

    let (status, mismatch) = cancel_request(
        &app,
        &completed_id,
        Some(json!({"session_id": test_id()})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(mismatch["error"]["code"], "request_conflict");
    assert_eq!(
        cancel_request(&app, &completed_id, Some(json!({"session_id": session_id})))
            .await
            .1["status"],
        "completed"
    );

    let unknown = cancel_request(&app, &test_id(), None).await;
    assert_eq!(unknown.0, StatusCode::OK);
    assert_eq!(unknown.1["status"], "not_found");
    fake.shutdown();
}

#[tokio::test]
async fn canonical_inline_disconnect_cancels_and_keeps_only_user_message() {
    let fake = start_fake(vec![FakeStep::Delayed {
        delay: Duration::from_millis(800),
        text: "Should not arrive.".into(),
    }])
    .await;
    let (_dir, state) = test_state(&fake.url);
    let app = router(state.clone());
    let (_, created, _) = request_raw(&app, "POST", "/v1/sessions", &[], None).await;
    let session_id = created["session_id"].as_str().unwrap().to_string();

    let (status, body) = post_canonical_stream(
        &app,
        json!({
            "session_id": session_id,
            "message": "Take your time.",
            "stream": true
        }),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    for _ in 0..100 {
        if !fake.requests().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(!fake.requests().is_empty(), "model call started");
    drop(body);

    tokio::time::sleep(Duration::from_millis(250)).await;
    let messages = state.runtime.history.recent_messages(&session_id, 10).unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].role, "user");
    assert!(!messages.iter().any(|message| message.content.contains("Should not arrive")));
    fake.shutdown();
}

#[allow(dead_code)]
fn _assert_fake_send(_: FakeServer) {}
