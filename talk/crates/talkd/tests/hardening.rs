//! Phase 3 protocol hardening tests: restart state, persistence failure,
//! cancellation races, and input limits.

mod common;

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use talk_pack::{
    boot, AgentService, BootedTalk, ConversationHistory, StoredMessage, TalkError, TalkRuntime,
};
use talkd::{router, AppState};
use tower::ServiceExt;

use common::{parse_native_sse, start_fake, test_config, test_state, FakeServer, FakeStep};

fn test_id() -> String {
    ulid::Ulid::from_datetime(std::time::SystemTime::now())
        .to_string()
        .to_ascii_lowercase()
}

async fn request_json(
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
        .unwrap_or_else(|_| json!({"raw": String::from_utf8_lossy(&bytes)}));
    (status, value)
}

async fn canonical_json(
    app: &axum::Router,
    body: Value,
    headers: &[(&str, &str)],
) -> (StatusCode, Value) {
    let mut all = vec![("x-talk-protocol", "1")];
    all.extend_from_slice(headers);
    request_json(app, "POST", "/v1/chat/completions", &all, Some(body)).await
}

async fn canonical_stream(
    app: &axum::Router,
    body: Value,
) -> (StatusCode, axum::body::Body) {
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
    (response.status(), response.into_body())
}

async fn wait_for_requests(fake: &FakeServer, count: usize) {
    for _ in 0..200 {
        if fake.requests().len() >= count {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("fake server did not see {count} requests");
}

#[tokio::test]
async fn restart_drops_idempotency_state_and_accepts_same_request_again() {
    let fake = start_fake(vec![
        FakeStep::Text {
            parts: vec!["First answer.".into()],
        },
        FakeStep::Text {
            parts: vec!["Second answer.".into()],
        },
    ])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let booted = boot(test_config(dir.path(), &fake.url)).unwrap();
    let state = Arc::new(AppState::from_booted(booted));
    let app = router(state.clone());
    let request_id = test_id();
    let key = test_id();
    let body = json!({
        "request_id": request_id,
        "stream": false,
        "messages": [{"role": "user", "content": "Hello."}]
    });
    let headers = [("idempotency-key", key.as_str())];

    let (status, first) = canonical_json(&app, body.clone(), &headers).await;
    assert_eq!(status, StatusCode::OK);
    let first_turn = first["turn_id"].as_str().unwrap().to_string();
    assert_eq!(first["text"], "First answer.");

    drop(app);
    drop(state);
    let mut restarted = None;
    for _ in 0..100 {
        match boot(test_config(dir.path(), &fake.url)) {
            Ok(booted) => {
                restarted = Some(booted);
                break;
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
        }
    }
    let restarted = restarted.expect("restart should reopen the graph");
    let state_again = Arc::new(AppState::from_booted(restarted));
    let app_again = router(state_again.clone());

    // The old idempotency mapping and turn IDs are gone with live state.
    let (status, second) = canonical_json(&app_again, body, &headers).await;
    assert_eq!(status, StatusCode::OK, "{second}");
    assert_eq!(second["text"], "Second answer.");
    assert_ne!(second["turn_id"].as_str().unwrap(), first_turn);
    assert_eq!(state_again.runtime.history.list_sessions().unwrap().len(), 2);
    fake.shutdown();
}

struct FailingHistory {
    inner: Arc<dyn ConversationHistory>,
}

impl ConversationHistory for FailingHistory {
    fn create_session(&self) -> Result<String, TalkError> {
        self.inner.create_session()
    }

    fn ensure_session(&self, session_id: &str) -> Result<(), TalkError> {
        self.inner.ensure_session(session_id)
    }

    fn append_message(
        &self,
        _session_id: &str,
        _role: &str,
        _content: &str,
        _tool_call_id: Option<&str>,
        _tool_name: Option<&str>,
    ) -> Result<StoredMessage, TalkError> {
        Err(TalkError::Rdf("simulated disk full".into()))
    }

    fn session_exists(&self, session_id: &str) -> Result<bool, TalkError> {
        self.inner.session_exists(session_id)
    }

    fn recent_messages(
        &self,
        session_id: &str,
        limit: usize,
    ) -> Result<Vec<StoredMessage>, TalkError> {
        self.inner.recent_messages(session_id, limit)
    }

    fn list_sessions(&self) -> Result<Vec<String>, TalkError> {
        self.inner.list_sessions()
    }

    fn read_transcript_turtle(&self, session_id: &str) -> Result<String, TalkError> {
        self.inner.read_transcript_turtle(session_id)
    }
}

#[tokio::test]
async fn rdf_write_failure_during_turn_returns_an_error_envelope() {
    let fake = start_fake(vec![]).await;
    let dir = tempfile::tempdir().unwrap();
    let booted = boot(test_config(dir.path(), &fake.url)).unwrap();
    let runtime = booted.runtime.clone();
    let failing_history: Arc<dyn ConversationHistory> = Arc::new(FailingHistory {
        inner: runtime.history.clone(),
    });
    let failing_agent = Arc::new(AgentService::new(
        runtime.prompt.clone(),
        failing_history.clone(),
        runtime.llm.clone(),
        runtime.tools.clone(),
        booted.config.llm.model.clone(),
        booted.config.agent.max_steps,
        booted.config.agent.max_tool_calls,
        Duration::from_secs(booted.config.agent.turn_timeout_seconds),
        booted.config.llm.max_tokens,
        booted.config.llm.temperature,
    ));
    let failing = TalkRuntime {
        identity: runtime.identity.clone(),
        history: failing_history,
        files: runtime.files.clone(),
        exec: runtime.exec.clone(),
        prompt: runtime.prompt.clone(),
        llm: runtime.llm.clone(),
        tools: runtime.tools.clone(),
        agent: failing_agent,
        data: runtime.data.clone(),
        context: runtime.context.clone(),
        frames: runtime.frames.clone(),
        tasks: runtime.tasks.clone(),
        schedules: runtime.schedules.clone(),
        model: runtime.model.clone(),
        host: runtime.host.clone(),
        graph_path: runtime.graph_path.clone(),
    };
    let booted = BootedTalk {
        config: booted.config.clone(),
        runtime: Arc::new(failing),
        active_bindings: booted.active_bindings.clone(),
        manager: booted.manager,
        task_registry: booted.task_registry,
        scheduler: booted.scheduler,
    };
    let state = Arc::new(AppState::from_booted(booted));
    let app = router(state);

    let (status, error) = canonical_json(
        &app,
        json!({
            "stream": false,
            "messages": [{"role": "user", "content": "Hello."}]
        }),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{error}");
    assert_eq!(error["error"]["code"], "internal_error");
    assert_eq!(error["error"]["retryable"], false);
    fake.shutdown();
}

#[test]
fn unreadable_graph_fails_boot() {
    let dir = tempfile::tempdir().unwrap();
    let graph = dir.path().join("graph");
    std::fs::create_dir_all(&graph).unwrap();
    std::fs::write(graph.join("CURRENT"), b"not a rocksdb manifest").unwrap();
    let config = test_config(dir.path(), "http://127.0.0.1:1");
    let error = match boot(config) {
        Ok(_) => panic!("boot must fail for an unreadable graph"),
        Err(error) => error,
    };
    assert!(!error.to_string().is_empty());
}

#[tokio::test]
async fn cancel_during_stream_race_yields_one_terminal_and_no_late_text() {
    let fake = start_fake(vec![
        FakeStep::TextAndToolCall {
            text: "Checking.".into(),
            id: "call-check".into(),
            command: "cat /user/name.txt".into(),
        },
        FakeStep::Delayed {
            delay: Duration::from_millis(800),
            text: "Late answer should not appear.".into(),
        },
    ])
    .await;
    let (_dir, state) = test_state(&fake.url);
    let app = router(state.clone());
    let request_id = test_id();
    let (status, body) = canonical_stream(
        &app,
        json!({
            "request_id": request_id,
            "stream": true,
            "messages": [{"role": "user", "content": "Check my name."}]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    wait_for_requests(&fake, 1).await;
    let (status, cancel) = request_json(
        &app,
        "POST",
        &format!("/v1/requests/{request_id}/cancel"),
        &[],
        Some(json!({"reason": "user_stop"})),
    )
    .await;
    assert!(matches!(status, StatusCode::OK | StatusCode::ACCEPTED));
    assert!(
        matches!(
            cancel["status"].as_str(),
            Some("cancellation_requested") | Some("cancelled")
        ),
        "{cancel}"
    );
    let bytes = body.collect().await.unwrap().to_bytes();
    let events = parse_native_sse(&bytes);
    let terminal_count = events
        .iter()
        .filter(|event| {
            matches!(
                event.name.as_str(),
                "turn.completed" | "turn.failed" | "turn.cancelled"
            )
        })
        .count();
    assert_eq!(terminal_count, 1, "{events:?}");
    assert_eq!(events.last().unwrap().name, "turn.cancelled");
    assert!(!bytes
        .windows(b"Late answer".len())
        .any(|window| window == b"Late answer"));

    let sessions = state.runtime.history.list_sessions().unwrap();
    assert_eq!(sessions.len(), 1);
    let messages = state.runtime.history.recent_messages(&sessions[0], 20).unwrap();
    assert!(messages
        .iter()
        .all(|message| !message.content.contains("Late answer")));
    let roles: Vec<&str> = messages.iter().map(|message| message.role.as_str()).collect();
    assert!(roles.contains(&"user"));
    assert!(roles.contains(&"assistant"));
    fake.shutdown();
}

#[tokio::test]
async fn cancel_immediately_after_detached_start_has_one_terminal() {
    let fake = start_fake(vec![FakeStep::Delayed {
        delay: Duration::from_millis(800),
        text: "Should not arrive.".into(),
    }])
    .await;
    let (_dir, state) = test_state(&fake.url);
    let app = router(state);
    let (_, created) = request_json(&app, "POST", "/v1/sessions", &[], None).await;
    let session_id = created["session_id"].as_str().unwrap().to_string();
    let request_id = test_id();
    let (status, started) = request_json(
        &app,
        "POST",
        &format!("/v1/sessions/{session_id}/turns"),
        &[],
        Some(json!({"message": "Take your time.", "request_id": request_id})),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let (status, cancel) = request_json(
        &app,
        "POST",
        &format!("/v1/requests/{request_id}/cancel"),
        &[],
        Some(json!({"reason": "user_barge_in"})),
    )
    .await;
    assert!(matches!(status, StatusCode::OK | StatusCode::ACCEPTED));
    assert!(
        matches!(
            cancel["status"].as_str(),
            Some("cancellation_requested") | Some("cancelled")
        ),
        "{cancel}"
    );
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(started["events_url"].as_str().unwrap())
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let events = parse_native_sse(&bytes);
    let terminal_count = events
        .iter()
        .filter(|event| {
            matches!(
                event.name.as_str(),
                "turn.completed" | "turn.failed" | "turn.cancelled"
            )
        })
        .count();
    assert_eq!(terminal_count, 1, "{events:?}");
    assert_eq!(events.last().unwrap().name, "turn.cancelled");
    fake.shutdown();
}

#[tokio::test]
async fn canonical_history_limit_rejects_oversized_messages() {
    let fake = start_fake(vec![]).await;
    let (_dir, state) = test_state(&fake.url);
    let app = router(state);
    let big = "x".repeat(30 * 1024);
    let messages: Vec<Value> = (0..10)
        .map(|_| json!({"role": "user", "content": big}))
        .collect();
    let (status, error) = canonical_json(
        &app,
        json!({"stream": false, "messages": messages}),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE, "{error}");
    assert_eq!(error["error"]["code"], "context_too_large");
    fake.shutdown();
}
