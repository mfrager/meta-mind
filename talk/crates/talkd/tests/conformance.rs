//! Raw-HTTP conformance tests that act like external clients.

mod common;

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use talkd::router;
use tower::ServiceExt;

use common::{
    parse_native_sse, sse_data_payloads, start_fake, test_state, FakeServer, FakeStep, NativeEvent,
};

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

async fn raw_request(
    app: &axum::Router,
    method: &str,
    uri: &str,
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> (StatusCode, Vec<u8>) {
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
    (status, bytes.to_vec())
}

async fn json_request(
    app: &axum::Router,
    method: &str,
    uri: &str,
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> (StatusCode, Value) {
    let (status, bytes) = raw_request(app, method, uri, headers, body).await;
    let value = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&bytes) }));
    (status, value)
}

async fn wait_requests(fake: &FakeServer, count: usize) {
    for _ in 0..400 {
        if fake.requests().len() >= count {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!(
        "expected {count} model requests, saw {}",
        fake.requests().len()
    );
}

fn names(events: &[NativeEvent]) -> Vec<&str> {
    events.iter().map(|event| event.name.as_str()).collect()
}

fn assert_error(
    status: StatusCode,
    value: &Value,
    expected_status: StatusCode,
    expected_code: &str,
    retryable: bool,
) {
    assert_eq!(status, expected_status, "{value}");
    assert_eq!(value["error"]["code"], expected_code, "{value}");
    assert_eq!(value["error"]["message"].as_str().is_some(), true, "{value}");
    assert_eq!(value["error"]["retryable"], retryable, "{value}");
}

#[tokio::test]
async fn profiles_run_in_parallel_without_mixing_events_or_transcripts() {
    let fake = start_fake(vec![
        FakeStep::Delayed {
            delay: Duration::from_millis(350),
            text: "Canonical reply.".into(),
        },
        FakeStep::Delayed {
            delay: Duration::from_millis(250),
            text: "Native reply.".into(),
        },
        FakeStep::Delayed {
            delay: Duration::from_millis(150),
            text: "OpenAI reply.".into(),
        },
        FakeStep::Delayed {
            delay: Duration::from_millis(50),
            text: "VCHP reply.".into(),
        },
    ])
    .await;
    let (_dir, state) = test_state(&fake.url);
    let app = router(state.clone());

    let (status, created) = json_request(&app, "POST", "/v1/sessions", &[], None).await;
    assert_eq!(status, StatusCode::CREATED);
    let native_session = created["session_id"].as_str().unwrap().to_string();

    let canonical_app = app.clone();
    let canonical_task = tokio::spawn(async move {
        raw_request(
            &canonical_app,
            "POST",
            "/v1/chat/completions",
            &[("x-talk-protocol", "1")],
            Some(json!({
                "protocol_version": "1",
                "stream": true,
                "messages": [{"role": "user", "content": "Hello canonical."}]
            })),
        )
        .await
    });
    wait_requests(&fake, 1).await;

    let (status, native_started) = json_request(
        &app,
        "POST",
        &format!("/v1/sessions/{native_session}/turns"),
        &[],
        Some(json!({"message": "Hello native."})),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{native_started}");
    wait_requests(&fake, 2).await;

    let openai_app = app.clone();
    let openai_task = tokio::spawn(async move {
        raw_request(
            &openai_app,
            "POST",
            "/v1/chat/completions",
            &[],
            Some(json!({
                "model": "talk",
                "stream": true,
                "messages": [{"role": "user", "content": "Hello OpenAI."}]
            })),
        )
        .await
    });
    wait_requests(&fake, 3).await;

    let vchp_request_id = test_id();
    let vchp_session = test_id();
    let vchp_turn_id = test_id();
    let vchp_app = app.clone();
    let vchp_body = json!({
        "protocol_version": "1",
        "request_id": vchp_request_id,
        "session_id": vchp_session,
        "turn_id": vchp_turn_id,
        "model": "ternary-bonsai-2-4b-mlx",
        "stream": true,
        "messages": [{"role": "user", "content": "Hello VCHP."}]
    });
    let vchp_task = tokio::spawn(async move {
        raw_request(
            &vchp_app,
            "POST",
            "/v1/chat/completions",
            &[("x-voice-protocol", "1")],
            Some(vchp_body),
        )
        .await
    });
    wait_requests(&fake, 4).await;

    let (status, canonical_bytes) = canonical_task.await.unwrap();
    assert_eq!(status, StatusCode::OK);
    let canonical_events = parse_native_sse(&canonical_bytes);
    let canonical_session = canonical_events[0].data["session_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(canonical_events.last().unwrap().name, "turn.completed");
    assert_eq!(
        canonical_events.last().unwrap().data["text"],
        "Canonical reply."
    );

    let (status, native_events_bytes) = raw_request(
        &app,
        "GET",
        native_started["events_url"].as_str().unwrap(),
        &[],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let native_events = parse_native_sse(&native_events_bytes);
    assert_eq!(native_events.last().unwrap().name, "turn.completed");
    assert_eq!(native_events.last().unwrap().data["text"], "Native reply.");

    let (status, openai_bytes) = openai_task.await.unwrap();
    assert_eq!(status, StatusCode::OK);
    let payloads = sse_data_payloads(&openai_bytes);
    assert_eq!(payloads.last().unwrap(), "[DONE]");
    let mut openai_text = String::new();
    for payload in &payloads[..payloads.len() - 1] {
        let chunk: Value = serde_json::from_str(payload).unwrap();
        if let Some(text) = chunk["choices"][0]["delta"]["content"].as_str() {
            openai_text.push_str(text);
        }
    }
    assert_eq!(openai_text, "OpenAI reply.");

    let (status, vchp_bytes) = vchp_task.await.unwrap();
    assert_eq!(status, StatusCode::OK);
    let vchp_events = parse_native_sse(&vchp_bytes);
    assert_eq!(
        names(&vchp_events),
        vec!["response.started", "response.text.delta", "response.completed"]
    );
    assert_eq!(vchp_events.last().unwrap().data["response_id"], vchp_turn_id);
    let mut vchp_text = String::new();
    for event in &vchp_events {
        if event.name == "response.text.delta" {
            vchp_text.push_str(event.data["text"].as_str().unwrap());
        }
    }
    assert_eq!(vchp_text, "VCHP reply.");

    let sessions = state.runtime.history.list_sessions().unwrap();
    assert_eq!(sessions.len(), 4, "{sessions:?}");
    let markers = [
        "Canonical reply.",
        "Native reply.",
        "OpenAI reply.",
        "VCHP reply.",
    ];
    let mut seen = Vec::new();
    for session in &sessions {
        let transcript = state
            .runtime
            .history
            .read_transcript_turtle(session)
            .unwrap();
        let present: Vec<&str> = markers
            .iter()
            .copied()
            .filter(|marker| transcript.contains(marker))
            .collect();
        assert_eq!(present.len(), 1, "session {session}: {present:?}\n{transcript}");
        seen.push(present[0]);
    }
    seen.sort_unstable();
    let mut expected = markers.to_vec();
    expected.sort_unstable();
    assert_eq!(seen, expected);
    assert!(sessions.contains(&canonical_session));
    assert!(sessions.contains(&native_session));
    assert!(sessions.contains(&vchp_session));
    fake.shutdown();
}

#[tokio::test]
async fn error_envelopes_and_retryability_cover_shared_codes() {
    let fake = start_fake(vec![]).await;
    let (_dir, state) = test_state(&fake.url);
    let app = router(state.clone());
    let (_, created) = json_request(&app, "POST", "/v1/sessions", &[], None).await;
    let session_id = created["session_id"].as_str().unwrap().to_string();

    let (status, value) = json_request(
        &app,
        "POST",
        &format!("/v1/sessions/{session_id}/turns"),
        &[],
        Some(json!({"message": "   "})),
    )
    .await;
    assert_error(
        status,
        &value,
        StatusCode::BAD_REQUEST,
        "bad_request",
        false,
    );

    let (status, value) = json_request(
        &app,
        "POST",
        "/v1/chat/completions",
        &[],
        Some(json!({"model": "talk", "stream": false, "messages": []})),
    )
    .await;
    assert_error(
        status,
        &value,
        StatusCode::BAD_REQUEST,
        "bad_request",
        false,
    );

    let canonical_rid = test_id();
    let (status, value) = json_request(
        &app,
        "POST",
        "/v1/chat/completions",
        &[("x-talk-protocol", "1")],
        Some(json!({
            "protocol_version": "1",
            "request_id": canonical_rid,
            "stream": false,
            "messages": []
        })),
    )
    .await;
    assert_error(
        status,
        &value,
        StatusCode::BAD_REQUEST,
        "invalid_request",
        false,
    );
    assert_eq!(value["request_id"], canonical_rid);

    let vchp_rid = test_id();
    let (status, value) = json_request(
        &app,
        "POST",
        "/v1/chat/completions",
        &[("x-voice-protocol", "1")],
        Some(json!({
            "protocol_version": "1",
            "request_id": vchp_rid,
            "stream": false,
            "messages": [{"role": "user", "content": "Hello."}]
        })),
    )
    .await;
    assert_error(
        status,
        &value,
        StatusCode::BAD_REQUEST,
        "invalid_request",
        false,
    );
    assert_eq!(value["request_id"], vchp_rid);

    let (status, value) = json_request(
        &app,
        "POST",
        "/v1/sessions/missing/turns",
        &[],
        Some(json!({"message": "Hello."})),
    )
    .await;
    assert_error(status, &value, StatusCode::NOT_FOUND, "not_found", false);

    let canonical_rid = test_id();
    let missing_session = test_id();
    let (status, value) = json_request(
        &app,
        "POST",
        "/v1/chat/completions",
        &[("x-talk-protocol", "1")],
        Some(json!({
            "protocol_version": "1",
            "request_id": canonical_rid,
            "session_id": missing_session,
            "stream": false,
            "message": "Hello."
        })),
    )
    .await;
    assert_error(status, &value, StatusCode::NOT_FOUND, "not_found", false);
    assert_eq!(value["request_id"], canonical_rid);

    let big = "x".repeat(33 * 1024);
    let canonical_rid = test_id();
    let (status, value) = json_request(
        &app,
        "POST",
        "/v1/chat/completions",
        &[("x-talk-protocol", "1")],
        Some(json!({
            "protocol_version": "1",
            "request_id": canonical_rid,
            "stream": false,
            "messages": [{"role": "user", "content": big}]
        })),
    )
    .await;
    assert_error(
        status,
        &value,
        StatusCode::PAYLOAD_TOO_LARGE,
        "context_too_large",
        false,
    );
    assert_eq!(value["request_id"], canonical_rid);

    let vchp_rid = test_id();
    let (status, value) = json_request(
        &app,
        "POST",
        "/v1/chat/completions",
        &[("x-voice-protocol", "1")],
        Some(json!({
            "protocol_version": "1",
            "request_id": vchp_rid,
            "session_id": test_id(),
            "turn_id": test_id(),
            "model": "ternary-bonsai-2-4b-mlx",
            "stream": false,
            "messages": [{"role": "user", "content": big}]
        })),
    )
    .await;
    assert_error(
        status,
        &value,
        StatusCode::PAYLOAD_TOO_LARGE,
        "context_too_large",
        false,
    );
    assert_eq!(value["request_id"], vchp_rid);

    // Upstream failure in each profile. The fake script is empty.
    let (status, started) = json_request(
        &app,
        "POST",
        &format!("/v1/sessions/{session_id}/turns"),
        &[],
        Some(json!({"message": "Hello native."})),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let (status, events_bytes) = raw_request(
        &app,
        "GET",
        started["events_url"].as_str().unwrap(),
        &[],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let events = parse_native_sse(&events_bytes);
    let failed = events.last().unwrap();
    assert_eq!(failed.name, "turn.failed");
    assert_eq!(failed.data["code"], "upstream_unavailable");
    assert_eq!(failed.data["retryable"], true);

    let canonical_rid = test_id();
    let (status, value) = json_request(
        &app,
        "POST",
        "/v1/chat/completions",
        &[("x-talk-protocol", "1")],
        Some(json!({
            "protocol_version": "1",
            "request_id": canonical_rid,
            "stream": false,
            "messages": [{"role": "user", "content": "Hello canonical."}]
        })),
    )
    .await;
    assert_error(
        status,
        &value,
        StatusCode::SERVICE_UNAVAILABLE,
        "unavailable",
        true,
    );
    assert_eq!(value["request_id"], canonical_rid);

    let (status, value) = json_request(
        &app,
        "POST",
        "/v1/chat/completions",
        &[],
        Some(json!({
            "model": "talk",
            "stream": false,
            "messages": [{"role": "user", "content": "Hello OpenAI."}]
        })),
    )
    .await;
    assert_error(
        status,
        &value,
        StatusCode::SERVICE_UNAVAILABLE,
        "upstream_unavailable",
        true,
    );

    let vchp_rid = test_id();
    let vchp_sid = test_id();
    let vchp_tid = test_id();
    let (status, value) = json_request(
        &app,
        "POST",
        "/v1/chat/completions",
        &[("x-voice-protocol", "1")],
        Some(json!({
            "protocol_version": "1",
            "request_id": vchp_rid,
            "session_id": vchp_sid,
            "turn_id": vchp_tid,
            "model": "ternary-bonsai-2-4b-mlx",
            "stream": false,
            "messages": [{"role": "user", "content": "Hello VCHP."}]
        })),
    )
    .await;
    assert_error(
        status,
        &value,
        StatusCode::SERVICE_UNAVAILABLE,
        "unavailable",
        true,
    );
    assert_eq!(value["request_id"], vchp_rid);
    fake.shutdown();

    // Active session conflict for native, canonical, and VCHP.
    let fake = start_fake(vec![FakeStep::Delayed {
        delay: Duration::from_millis(1000),
        text: "Slow.".into(),
    }])
    .await;
    let (_dir, state) = test_state(&fake.url);
    let app = router(state);
    let (_, created) = json_request(&app, "POST", "/v1/sessions", &[], None).await;
    let session_id = created["session_id"].as_str().unwrap().to_string();
    let (status, started) = json_request(
        &app,
        "POST",
        &format!("/v1/sessions/{session_id}/turns"),
        &[],
        Some(json!({"message": "First."})),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{started}");
    wait_requests(&fake, 1).await;

    let (status, value) = json_request(
        &app,
        "POST",
        &format!("/v1/sessions/{session_id}/turns"),
        &[],
        Some(json!({"message": "Second."})),
    )
    .await;
    assert_error(
        status,
        &value,
        StatusCode::CONFLICT,
        "turn_in_progress",
        false,
    );

    let canonical_rid = test_id();
    let canonical_tid = test_id();
    let (status, value) = json_request(
        &app,
        "POST",
        "/v1/chat/completions",
        &[("x-talk-protocol", "1")],
        Some(json!({
            "protocol_version": "1",
            "request_id": canonical_rid,
            "session_id": session_id,
            "turn_id": canonical_tid,
            "stream": false,
            "message": "Second canonical."
        })),
    )
    .await;
    assert_error(
        status,
        &value,
        StatusCode::CONFLICT,
        "turn_in_progress",
        false,
    );
    assert_eq!(value["request_id"], canonical_rid);

    let vchp_rid = test_id();
    let vchp_tid = test_id();
    let (status, value) = json_request(
        &app,
        "POST",
        "/v1/chat/completions",
        &[("x-voice-protocol", "1")],
        Some(json!({
            "protocol_version": "1",
            "request_id": vchp_rid,
            "session_id": session_id,
            "turn_id": vchp_tid,
            "model": "ternary-bonsai-2-4b-mlx",
            "stream": false,
            "messages": [{"role": "user", "content": "Second VCHP."}]
        })),
    )
    .await;
    assert_error(
        status,
        &value,
        StatusCode::CONFLICT,
        "turn_in_progress",
        false,
    );
    assert_eq!(value["request_id"], vchp_rid);
    fake.shutdown();
}
