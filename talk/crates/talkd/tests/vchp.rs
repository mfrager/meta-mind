//! VCHP v1 profile integration tests.

mod common;

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use talkd::router;
use tower::ServiceExt;

use common::{parse_native_sse, start_fake, test_state, FakeStep, NativeEvent};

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

fn valid_body(
    request_id: &str,
    session_id: &str,
    turn_id: &str,
    stream: bool,
    content: &str,
) -> Value {
    json!({
        "protocol_version": "1",
        "request_id": request_id,
        "session_id": session_id,
        "turn_id": turn_id,
        "model": "ternary-bonsai-2-4b-mlx",
        "stream": stream,
        "messages": [{"role": "user", "content": content}],
        "generation": {"temperature": 0.7, "max_tokens": 1024},
        "metadata": {"client": "voice-cli", "client_version": "0.1.0", "input_modality": "speech"}
    })
}

async fn request_raw(
    app: &axum::Router,
    method: &str,
    uri: &str,
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> (StatusCode, Value) {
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
    (status, value)
}

async fn post_vchp(
    app: &axum::Router,
    body: Value,
    headers: &[(&str, &str)],
) -> (StatusCode, Value) {
    let mut all = vec![("x-voice-protocol", "1")];
    all.extend_from_slice(headers);
    request_raw(app, "POST", "/v1/chat/completions", &all, Some(body)).await
}

async fn post_stream(
    app: &axum::Router,
    body: Value,
    headers: &[(&str, &str)],
) -> (StatusCode, axum::body::Body) {
    let mut builder = Request::builder()
        .method("POST")
        .uri("/v1/chat/completions")
        .header("content-type", "application/json")
        .header("x-voice-protocol", "1");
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

async fn collect_stream(
    app: &axum::Router,
    body: Value,
    headers: &[(&str, &str)],
) -> Vec<NativeEvent> {
    let (status, body) = post_stream(app, body, headers).await;
    assert_eq!(status, StatusCode::OK);
    let bytes = body.collect().await.unwrap().to_bytes();
    parse_native_sse(&bytes)
}

async fn collect_body(body: axum::body::Body) -> Vec<NativeEvent> {
    let bytes = body.collect().await.unwrap().to_bytes();
    parse_native_sse(&bytes)
}

fn names(events: &[NativeEvent]) -> Vec<&str> {
    events.iter().map(|event| event.name.as_str()).collect()
}

async fn cancel(app: &axum::Router, request_id: &str, body: Option<Value>) -> (StatusCode, Value) {
    request_raw(
        app,
        "POST",
        &format!("/v1/requests/{request_id}/cancel"),
        &[],
        body,
    )
    .await
}

#[tokio::test]
async fn vchp_validation_requires_fields_and_messages() {
    let fake = start_fake(vec![]).await;
    let (_dir, state) = test_state(&fake.url);
    let app = router(state);
    let rid = test_id();
    let sid = test_id();
    let tid = test_id();

    let mut cases = vec![
        valid_body(&rid, &sid, &tid, false, "x"),
    ];
    let mut missing = cases.pop().unwrap();
    missing.as_object_mut().unwrap().remove("protocol_version");
    cases.push(missing);

    let mut missing = valid_body(&rid, &sid, &tid, false, "x");
    missing.as_object_mut().unwrap().remove("request_id");
    cases.push(missing);

    let mut uppercase = valid_body(&rid, &sid, &tid, false, "x");
    uppercase["request_id"] = json!(rid.to_ascii_uppercase());
    cases.push(uppercase);

    let mut missing = valid_body(&rid, &sid, &tid, false, "x");
    missing.as_object_mut().unwrap().remove("session_id");
    cases.push(missing);

    let mut missing = valid_body(&rid, &sid, &tid, false, "x");
    missing.as_object_mut().unwrap().remove("turn_id");
    cases.push(missing);

    let mut missing = valid_body(&rid, &sid, &tid, false, "x");
    missing.as_object_mut().unwrap().remove("model");
    cases.push(missing);

    let mut missing = valid_body(&rid, &sid, &tid, false, "x");
    missing.as_object_mut().unwrap().remove("stream");
    cases.push(missing);

    let mut with_message = valid_body(&rid, &sid, &tid, false, "x");
    with_message.as_object_mut().unwrap().remove("messages");
    with_message["message"] = json!("x");
    cases.push(with_message);

    let mut with_both = valid_body(&rid, &sid, &tid, false, "x");
    with_both["message"] = json!("x");
    cases.push(with_both);

    let mut empty = valid_body(&rid, &sid, &tid, false, "x");
    empty["messages"] = json!([]);
    cases.push(empty);

    let mut wrong_tail = valid_body(&rid, &sid, &tid, false, "x");
    wrong_tail["messages"] = json!([{"role": "assistant", "content": "x"}]);
    cases.push(wrong_tail);

    for body in cases {
        let (status, value) = post_vchp(&app, body, &[]).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{value}");
        assert_eq!(value["error"]["code"], "invalid_request", "{value}");
    }

    let mut missing_session = valid_body(&rid, &sid, &tid, false, "x");
    missing_session.as_object_mut().unwrap().remove("session_id");
    let (status, value) = post_vchp(&app, missing_session, &[]).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(value["request_id"], rid);
    assert_eq!(value["error"]["code"], "invalid_request");

    let (status, value) = request_raw(
        &app,
        "POST",
        "/v1/chat/completions",
        &[("x-voice-protocol", "2")],
        Some(valid_body(&rid, &sid, &tid, false, "x")),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(value["error"]["code"], "invalid_request");

    let big = "x".repeat(33 * 1024);
    let (status, value) = post_vchp(
        &app,
        valid_body(&rid, &sid, &tid, false, &big),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(value["error"]["code"], "context_too_large");
    fake.shutdown();
}

#[tokio::test]
async fn vchp_stream_maps_events_suppresses_tools_and_uses_contiguous_ids() {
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
    let rid = test_id();
    let sid = test_id();
    let tid = test_id();

    let events = collect_stream(
        &app,
        valid_body(&rid, &sid, &tid, true, "Save Ada."),
        &[("x-request-id", &rid)],
    )
    .await;

    assert_eq!(
        names(&events),
        vec![
            "response.started",
            "response.text.delta",
            "response.text.delta",
            "response.completed"
        ]
    );
    for (index, event) in events.iter().enumerate() {
        assert_eq!(event.id, index as u64, "VCHP ids start at zero");
    }
    let started = &events[0].data;
    assert_eq!(started["response_id"], tid);
    assert_eq!(started["request_id"], rid);
    assert_eq!(started["session_id"], sid);
    assert_eq!(started["turn_id"], tid);
    assert_eq!(started["model"], "ternary-bonsai-2-4b-mlx");
    assert!(started["created_at"].as_str().is_some());
    assert_eq!(events[1].data["response_id"], tid);
    assert_eq!(events[1].data["seq"], 0);
    assert_eq!(events[1].data["text"], "Saved. ");
    assert_eq!(events[2].data["seq"], 1);
    assert_eq!(events[2].data["text"], "Ada is set.");
    let done = &events[3].data;
    assert_eq!(done["response_id"], tid);
    assert_eq!(done["delta_count"], 2);
    assert_eq!(done["finish_reason"], "stop");
    assert_eq!(done["usage"]["input_tokens"], 13);
    assert_eq!(done["usage"]["output_tokens"], 6);
    assert_eq!(done["usage"]["total_tokens"], 19);
    assert!(state.runtime.history.session_exists(&sid).unwrap());
    assert_eq!(state.runtime.identity.read_name().unwrap().as_deref(), Some("Ada"));
    fake.shutdown();
}

#[tokio::test]
async fn vchp_complete_response_has_vchp_object_without_tools() {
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
    let rid = test_id();
    let sid = test_id();
    let tid = test_id();

    let (status, body) = post_vchp(
        &app,
        valid_body(&rid, &sid, &tid, false, "Save Ada."),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["id"], tid);
    assert_eq!(body["object"], "chat.completion");
    assert_eq!(body["protocol_version"], "1");
    assert_eq!(body["request_id"], rid);
    assert_eq!(body["session_id"], sid);
    assert_eq!(body["turn_id"], tid);
    assert_eq!(body["model"], "ternary-bonsai-2-4b-mlx");
    assert!(body["created_at"].as_str().is_some());
    assert_eq!(body["choices"][0]["message"]["role"], "assistant");
    assert_eq!(body["choices"][0]["message"]["content"], "Saved. Ada is set.");
    assert_eq!(body["choices"][0]["finish_reason"], "stop");
    assert!(body.get("tools").is_none());
    assert_eq!(body["usage"]["input_tokens"], 13);
    assert_eq!(body["usage"]["total_tokens"], 19);
    assert_eq!(state.runtime.identity.read_name().unwrap().as_deref(), Some("Ada"));
    fake.shutdown();
}

#[tokio::test]
async fn vchp_idempotency_replays_complete_and_rejects_conflicts() {
    let fake = start_fake(vec![
        FakeStep::Text {
            parts: vec!["Complete.".into()],
        },
        FakeStep::Text {
            parts: vec!["Streamed.".into()],
        },
        FakeStep::Delayed {
            delay: Duration::from_millis(700),
            text: "Slow.".into(),
        },
    ])
    .await;
    let (_dir, state) = test_state(&fake.url);
    let app = router(state);
    let rid = test_id();
    let sid = test_id();
    let tid = test_id();
    let key = test_id();
    let body = valid_body(&rid, &sid, &tid, false, "Hello.");
    let headers = [("idempotency-key", key.as_str())];

    let (status, first) = post_vchp(&app, body.clone(), &headers).await;
    assert_eq!(status, StatusCode::OK);
    let (status, second) = post_vchp(&app, body, &headers).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(second, first);
    assert_eq!(fake.requests().len(), 1);

    let conflict_body = valid_body(&rid, &sid, &tid, false, "Different.");
    let (status, conflict) = post_vchp(&app, conflict_body, &headers).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(conflict["error"]["code"], "request_conflict");
    assert_eq!(conflict["error"]["retryable"], false);
    assert_eq!(conflict["request_id"], rid);

    let stream_rid = test_id();
    let stream_tid = test_id();
    let stream_body = valid_body(&stream_rid, &sid, &stream_tid, true, "Stream.");
    let events = collect_stream(&app, stream_body.clone(), &[]).await;
    assert_eq!(events.last().unwrap().name, "response.completed");
    let (status, conflict) = post_vchp(&app, stream_body, &[]).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(conflict["error"]["details"]["status"], "completed");

    let running_rid = test_id();
    let running_tid = test_id();
    let running_body = valid_body(&running_rid, &sid, &running_tid, true, "Slow.");
    let (status, running_stream) = post_stream(&app, running_body.clone(), &[]).await;
    assert_eq!(status, StatusCode::OK);
    let (status, conflict) = post_vchp(&app, running_body, &[]).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(conflict["error"]["details"]["status"], "running");
    drop(running_stream);
    fake.shutdown();
}

#[tokio::test]
async fn vchp_cancel_maps_stream_to_failed_and_complete_to_cancelled_finish() {
    let fake = start_fake(vec![
        FakeStep::Delayed {
            delay: Duration::from_millis(1000),
            text: "Too late.".into(),
        },
        FakeStep::TextAndToolCall {
            text: "Checking. ".into(),
            id: "call-check".into(),
            command: "cat /user/name.txt".into(),
        },
        FakeStep::Delayed {
            delay: Duration::from_millis(1000),
            text: "Too late again.".into(),
        },
    ])
    .await;
    let (_dir, state) = test_state(&fake.url);
    let app = router(state);
    let rid = test_id();
    let sid = test_id();
    let tid = test_id();

    let (status, stream) = post_stream(
        &app,
        valid_body(&rid, &sid, &tid, true, "Wait."),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    for _ in 0..200 {
        if !fake.requests().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(fake.requests().len(), 1, "first model call started");
    let (status, cancel_body) = cancel(
        &app,
        &rid,
        Some(json!({
            "session_id": sid,
            "turn_id": tid,
            "reason": "user_barge_in"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(cancel_body["status"], "cancellation_requested");
    let events = collect_body(stream).await;
    assert_eq!(names(&events), vec!["response.started", "response.failed"]);
    assert_eq!(events[1].data["response_id"], tid);
    assert_eq!(events[1].data["error"]["code"], "cancelled");
    assert_eq!(events[1].data["error"]["message"], "user_barge_in");
    assert_eq!(events[1].data["error"]["retryable"], false);

    let baseline = fake.requests().len();
    let complete_rid = test_id();
    let complete_tid = test_id();
    let app_for_request = app.clone();
    let body = valid_body(&complete_rid, &sid, &complete_tid, false, "Take your time.");
    let handle = tokio::spawn(async move {
        post_vchp(&app_for_request, body, &[]).await
    });
    for _ in 0..200 {
        if fake.requests().len() >= baseline + 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        fake.requests().len() >= baseline + 2,
        "second model call started"
    );
    let (status, cancel_body) = cancel(&app, &complete_rid, None).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(cancel_body["status"], "cancellation_requested");
    let (status, body) = handle.await.unwrap();
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["choices"][0]["finish_reason"], "cancelled");
    assert_eq!(body["choices"][0]["message"]["content"], "Checking. ");
    fake.shutdown();
}

#[tokio::test]
async fn vchp_errors_use_common_envelope_and_failed_event() {
    let fake = start_fake(vec![FakeStep::TextThenMalformed {
        text: "Partial".into(),
    }])
    .await;
    let (_dir, state) = test_state(&fake.url);
    let app = router(state);
    let rid = test_id();
    let sid = test_id();
    let tid = test_id();

    let stream_rid = test_id();
    let stream_tid = test_id();
    let events = collect_stream(
        &app,
        valid_body(&stream_rid, &sid, &stream_tid, true, "Hello."),
        &[],
    )
    .await;
    assert_eq!(
        names(&events),
        vec![
            "response.started",
            "response.text.delta",
            "response.failed"
        ]
    );
    let failed = &events[2].data;
    assert_eq!(failed["response_id"], stream_tid);
    assert_eq!(failed["error"]["code"], "upstream_error");
    assert_eq!(failed["error"]["retryable"], true);

    let (status, body) = post_vchp(
        &app,
        valid_body(&rid, &sid, &tid, false, "Hello."),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["error"]["code"], "unavailable");
    assert_eq!(body["error"]["retryable"], true);
    assert_eq!(body["request_id"], rid);
    fake.shutdown();
}
