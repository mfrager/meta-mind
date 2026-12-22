//! Loopback adapter translation tests against a fake canonical server.

use std::collections::VecDeque;
use std::convert::Infallible;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::sse::{Event, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use futures::stream::StreamExt;
use serde_json::{json, Value};
use talk_cli::adapter::Adapter;
use talk_cli::client::{new_ulid, CanonicalClient};
use talk_protocol::result::{TurnResult, Usage};

#[derive(Debug, Clone)]
enum Scenario {
    StreamText {
        parts: Vec<String>,
        finish_reason: String,
        usage: Option<Usage>,
        with_tool: bool,
    },
    StreamFailBeforeDelta {
        code: String,
        message: String,
        retryable: bool,
    },
    StreamFailAfterDelta {
        text: String,
        code: String,
        message: String,
    },
    StreamIncomplete {
        text: String,
    },
    StreamCancelAware {
        text: String,
    },
    Complete {
        text: String,
        finish_reason: String,
        usage: Option<Usage>,
    },
    HttpError {
        status: u16,
        code: String,
        message: String,
        retryable: bool,
    },
}

#[derive(Debug, Clone)]
struct SeenRequest {
    protocol: Option<String>,
    request_id_header: Option<String>,
    body: Value,
}

#[derive(Clone)]
struct FakeState {
    script: Arc<Mutex<VecDeque<Scenario>>>,
    seen: Arc<Mutex<Vec<SeenRequest>>>,
    cancels: Arc<Mutex<Vec<String>>>,
    cancel_notify: Arc<tokio::sync::Notify>,
}

struct FakeCanonical {
    url: String,
    state: FakeState,
    task: tokio::task::JoinHandle<()>,
}

impl FakeCanonical {
    async fn start(script: Vec<Scenario>) -> Self {
        let state = FakeState {
            script: Arc::new(Mutex::new(script.into())),
            seen: Arc::new(Mutex::new(Vec::new())),
            cancels: Arc::new(Mutex::new(Vec::new())),
            cancel_notify: Arc::new(tokio::sync::Notify::new()),
        };
        let app = Router::new()
            .route("/v1/chat/completions", post(fake_chat))
            .route("/v1/requests/{request_id}/cancel", post(fake_cancel))
            .with_state(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        Self {
            url: format!("http://{addr}"),
            state,
            task,
        }
    }

    fn seen(&self) -> Vec<SeenRequest> {
        self.state.seen.lock().unwrap().clone()
    }

    fn cancels(&self) -> Vec<String> {
        self.state.cancels.lock().unwrap().clone()
    }

    fn shutdown(self) {
        self.task.abort();
    }
}

fn sse_event(id: u64, name: &str, data: Value) -> Event {
    Event::default()
        .id(id.to_string())
        .event(name)
        .data(data.to_string())
}

fn started_event(id: u64, request_id: &str, session_id: &str, turn_id: &str) -> Event {
    sse_event(
        id,
        "turn.started",
        json!({
            "request_id": request_id,
            "session_id": session_id,
            "turn_id": turn_id,
            "model": "fake-model",
            "created_at": "2026-12-20T16:00:00Z"
        }),
    )
}

fn completed_event(
    id: u64,
    request_id: &str,
    session_id: &str,
    turn_id: &str,
    text: &str,
    finish_reason: &str,
    usage: Option<Usage>,
    delta_count: u64,
) -> Event {
    let mut data = json!({
        "request_id": request_id,
        "session_id": session_id,
        "turn_id": turn_id,
        "model": "fake-model",
        "created_at": "2026-12-20T16:00:00Z",
        "text": text,
        "finish_reason": finish_reason,
        "steps": 1,
        "delta_count": delta_count
    });
    if let Some(usage) = usage {
        data["usage"] = serde_json::to_value(usage).unwrap();
    }
    sse_event(id, "turn.completed", data)
}

fn failed_event(
    id: u64,
    request_id: &str,
    session_id: &str,
    turn_id: &str,
    code: &str,
    message: &str,
    retryable: bool,
) -> Event {
    sse_event(
        id,
        "turn.failed",
        json!({
            "request_id": request_id,
            "session_id": session_id,
            "turn_id": turn_id,
            "code": code,
            "message": message,
            "retryable": retryable
        }),
    )
}

fn simple_sse(events: Vec<Event>) -> Response {
    Sse::new(futures::stream::iter(
        events.into_iter().map(Ok::<Event, Infallible>),
    ))
    .into_response()
}

async fn fake_chat(
    State(state): State<FakeState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let protocol = headers
        .get("x-talk-protocol")
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    let request_id_header = headers
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    state.seen.lock().unwrap().push(SeenRequest {
        protocol,
        request_id_header,
        body: body.clone(),
    });

    let scenario = state
        .script
        .lock()
        .unwrap()
        .pop_front()
        .expect("fake script is empty");
    let request_id = body["request_id"].as_str().unwrap_or_default().to_string();
    let turn_id = body["turn_id"].as_str().unwrap_or_default().to_string();
    let session_id = new_ulid();

    match scenario {
        Scenario::HttpError {
            status,
            code,
            message,
            retryable,
        } => {
            let status = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
            (
                status,
                Json(json!({
                    "error": {
                        "code": code,
                        "message": message,
                        "retryable": retryable
                    },
                    "request_id": request_id
                })),
            )
                .into_response()
        }
        Scenario::Complete {
            text,
            finish_reason,
            usage,
        } => {
            let result = TurnResult {
                request_id,
                session_id,
                turn_id,
                model: "fake-model".into(),
                created_at: "2026-12-20T16:00:00Z".into(),
                text,
                finish_reason,
                steps: 1,
                usage,
                delta_count: None,
                tools: None,
            };
            Json(result).into_response()
        }
        Scenario::StreamText {
            parts,
            finish_reason,
            usage,
            with_tool,
        } => {
            let mut events = vec![started_event(1, &request_id, &session_id, &turn_id)];
            let mut next_id = 2u64;
            if with_tool {
                events.push(sse_event(
                    next_id,
                    "tool.started",
                    json!({
                        "call_id": "call_test",
                        "name": "bash",
                        "command": "cat /user/name.txt"
                    }),
                ));
                next_id += 1;
                events.push(sse_event(
                    next_id,
                    "tool.finished",
                    json!({
                        "call_id": "call_test",
                        "ok": true,
                        "output": "The user's name is: Ada"
                    }),
                ));
                next_id += 1;
            }
            let mut text = String::new();
            for (seq, part) in parts.iter().enumerate() {
                events.push(sse_event(
                    next_id,
                    "text.delta",
                    json!({"seq": seq, "delta": part}),
                ));
                text.push_str(part);
                next_id += 1;
            }
            events.push(completed_event(
                next_id,
                &request_id,
                &session_id,
                &turn_id,
                &text,
                &finish_reason,
                usage,
                parts.len() as u64,
            ));
            simple_sse(events)
        }
        Scenario::StreamFailBeforeDelta {
            code,
            message,
            retryable,
        } => simple_sse(vec![
            started_event(1, &request_id, &session_id, &turn_id),
            failed_event(
                2,
                &request_id,
                &session_id,
                &turn_id,
                &code,
                &message,
                retryable,
            ),
        ]),
        Scenario::StreamFailAfterDelta { text, code, message } => simple_sse(vec![
            started_event(1, &request_id, &session_id, &turn_id),
            sse_event(2, "text.delta", json!({"seq": 0, "delta": text})),
            failed_event(3, &request_id, &session_id, &turn_id, &code, &message, true),
        ]),
        Scenario::StreamIncomplete { text } => simple_sse(vec![
            started_event(1, &request_id, &session_id, &turn_id),
            sse_event(2, "text.delta", json!({"seq": 0, "delta": text})),
        ]),
        Scenario::StreamCancelAware { text } => {
            let initial = futures::stream::iter(vec![
                Ok::<Event, Infallible>(started_event(1, &request_id, &session_id, &turn_id)),
                Ok::<Event, Infallible>(sse_event(
                    2,
                    "text.delta",
                    json!({"seq": 0, "delta": text}),
                )),
            ]);
            let tail_state = state.clone();
            let rid = request_id.clone();
            let tail = futures::stream::unfold(0u8, move |phase| {
                let state = tail_state.clone();
                let rid = rid.clone();
                async move {
                    if phase == 1 {
                        return None;
                    }
                    loop {
                        if state.cancels.lock().unwrap().iter().any(|id| id == &rid) {
                            break;
                        }
                        if tokio::time::timeout(
                            Duration::from_secs(5),
                            state.cancel_notify.notified(),
                        )
                        .await
                        .is_err()
                        {
                            break;
                        }
                    }
                    Some((
                        Ok::<Event, Infallible>(sse_event(
                            3,
                            "turn.cancelled",
                            json!({"reason": "disconnected"}),
                        )),
                        1u8,
                    ))
                }
            });
            Sse::new(initial.chain(tail)).into_response()
        }
    }
}

async fn fake_cancel(
    State(state): State<FakeState>,
    Path(request_id): Path<String>,
) -> Json<Value> {
    state.cancels.lock().unwrap().push(request_id.clone());
    state.cancel_notify.notify_waiters();
    Json(json!({
        "request_id": request_id,
        "status": "cancellation_requested"
    }))
}

async fn start_adapter(fake: &FakeCanonical) -> talk_cli::adapter::AdapterHandle {
    let client = CanonicalClient::new(&fake.url).unwrap();
    Adapter::new(client).bind().await.unwrap()
}

fn sse_payloads(text: &str) -> Vec<String> {
    let mut payloads = Vec::new();
    for frame in text.split("\n\n") {
        let lines: Vec<&str> = frame
            .lines()
            .filter_map(|line| line.strip_prefix("data:"))
            .map(|value| value.strip_prefix(' ').unwrap_or(value))
            .collect();
        if !lines.is_empty() {
            payloads.push(lines.join("\n"));
        }
    }
    payloads
}

async fn chat_request(
    url: &str,
    stream: bool,
    messages: Value,
) -> reqwest::Response {
    reqwest::Client::new()
        .post(format!("{url}/v1/chat/completions"))
        .json(&json!({
            "model": "talk",
            "stream": stream,
            "messages": messages
        }))
        .send()
        .await
        .unwrap()
}

#[tokio::test]
async fn adapter_streams_openai_chunks_and_suppresses_tool_events() {
    let fake = FakeCanonical::start(vec![Scenario::StreamText {
        parts: vec!["Hel".into(), "lo".into()],
        finish_reason: "stop".into(),
        usage: Some(Usage::from_counts(3, 2)),
        with_tool: true,
    }])
    .await;
    let adapter = start_adapter(&fake).await;

    let response = chat_request(
        &adapter.url,
        true,
        json!([
            {"role": "system", "content": "ignore"},
            {"role": "user", "content": "Earlier question."},
            {"role": "assistant", "content": "Earlier answer."},
            {"role": "user", "content": "Now."}
        ]),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let text = response.text().await.unwrap();
    let payloads = sse_payloads(&text);
    assert_eq!(payloads.last().map(String::as_str), Some("[DONE]"));
    assert_eq!(payloads.len(), 4, "{payloads:?}");

    let first: Value = serde_json::from_str(&payloads[0]).unwrap();
    assert_eq!(first["object"], "chat.completion.chunk");
    assert_eq!(first["model"], "talk");
    assert_eq!(first["choices"][0]["delta"]["role"], "assistant");
    assert_eq!(first["choices"][0]["delta"]["content"], "Hel");
    let second: Value = serde_json::from_str(&payloads[1]).unwrap();
    assert_eq!(second["choices"][0]["delta"]["content"], "lo");
    assert!(second["choices"][0]["delta"].get("role").is_none());
    let stop: Value = serde_json::from_str(&payloads[2]).unwrap();
    assert_eq!(stop["choices"][0]["finish_reason"], "stop");
    assert_eq!(stop["usage"]["prompt_tokens"], 3);
    assert_eq!(stop["usage"]["completion_tokens"], 2);
    assert_eq!(stop["usage"]["total_tokens"], 5);
    assert!(!text.contains("call_test"), "{text}");
    assert!(!text.contains("bash"), "{text}");
    assert!(!text.contains("The user's name"), "{text}");

    let seen = fake.seen();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].protocol.as_deref(), Some("1"));
    let body = &seen[0].body;
    assert!(talk_protocol::is_lowercase_ulid(
        body["request_id"].as_str().unwrap()
    ));
    assert_eq!(
        seen[0].request_id_header.as_deref(),
        body["request_id"].as_str()
    );
    assert!(talk_protocol::is_lowercase_ulid(
        body["turn_id"].as_str().unwrap()
    ));
    assert_eq!(body["stream"], true);
    assert_eq!(body["messages"].as_array().unwrap().len(), 3);
    assert_eq!(body["messages"][2]["content"], "Now.");
    assert!(body.get("message").is_none());

    let models = reqwest::get(format!("{}/v1/models", adapter.url))
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(models["data"][0]["id"], "talk");

    adapter.shutdown().await;
    fake.shutdown();
}

#[tokio::test]
async fn adapter_non_stream_returns_openai_completion() {
    let fake = FakeCanonical::start(vec![Scenario::Complete {
        text: "Hello complete.".into(),
        finish_reason: "stop".into(),
        usage: Some(Usage::from_counts(7, 4)),
    }])
    .await;
    let adapter = start_adapter(&fake).await;
    let response = chat_request(
        &adapter.url,
        false,
        json!([{"role": "user", "content": "Hello."}]),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["object"], "chat.completion");
    assert_eq!(body["model"], "talk");
    assert!(body["id"].as_str().unwrap().starts_with("chatcmpl-"));
    assert_eq!(body["choices"][0]["message"]["role"], "assistant");
    assert_eq!(body["choices"][0]["message"]["content"], "Hello complete.");
    assert_eq!(body["choices"][0]["finish_reason"], "stop");
    assert_eq!(body["usage"]["prompt_tokens"], 7);
    assert_eq!(body["usage"]["completion_tokens"], 4);
    assert_eq!(body["usage"]["total_tokens"], 11);
    assert_eq!(fake.seen()[0].body["stream"], false);
    adapter.shutdown().await;
    fake.shutdown();
}

#[tokio::test]
async fn adapter_maps_errors_before_stream_to_http_errors() {
    let fake = FakeCanonical::start(vec![
        Scenario::HttpError {
            status: 503,
            code: "unavailable".into(),
            message: "backend is down".into(),
            retryable: true,
        },
        Scenario::StreamFailBeforeDelta {
            code: "upstream_error".into(),
            message: "model host failed".into(),
            retryable: true,
        },
    ])
    .await;
    let adapter = start_adapter(&fake).await;

    let response = chat_request(
        &adapter.url,
        true,
        json!([{"role": "user", "content": "Hello."}]),
    )
    .await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "unavailable");
    assert_eq!(body["error"]["retryable"], true);
    assert!(talk_protocol::is_lowercase_ulid(
        body["request_id"].as_str().unwrap()
    ));

    let response = chat_request(
        &adapter.url,
        true,
        json!([{"role": "user", "content": "Hello again."}]),
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "upstream_error");
    assert_eq!(body["error"]["retryable"], true);

    adapter.shutdown().await;
    fake.shutdown();
}

#[tokio::test]
async fn adapter_maps_error_after_first_delta_to_error_frame_without_done() {
    let fake = FakeCanonical::start(vec![Scenario::StreamFailAfterDelta {
        text: "Partial".into(),
        code: "upstream_error".into(),
        message: "model host failed".into(),
    }])
    .await;
    let adapter = start_adapter(&fake).await;
    let response = chat_request(
        &adapter.url,
        true,
        json!([{"role": "user", "content": "Hello."}]),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let text = response.text().await.unwrap();
    let payloads = sse_payloads(&text);
    assert_eq!(payloads.len(), 2, "{payloads:?}");
    assert_ne!(payloads.last().map(String::as_str), Some("[DONE]"));
    let chunk: Value = serde_json::from_str(&payloads[0]).unwrap();
    assert_eq!(chunk["choices"][0]["delta"]["content"], "Partial");
    let error: Value = serde_json::from_str(&payloads[1]).unwrap();
    assert_eq!(error["error"]["code"], "upstream_error");
    assert_eq!(error["error"]["retryable"], true);
    assert!(!text.contains("finish_reason\":\"stop"), "{text}");
    adapter.shutdown().await;
    fake.shutdown();
}

#[tokio::test]
async fn adapter_treats_incomplete_canonical_stream_as_error() {
    let fake = FakeCanonical::start(vec![Scenario::StreamIncomplete {
        text: "Partial".into(),
    }])
    .await;
    let adapter = start_adapter(&fake).await;
    let response = chat_request(
        &adapter.url,
        true,
        json!([{"role": "user", "content": "Hello."}]),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let text = response.text().await.unwrap();
    let payloads = sse_payloads(&text);
    assert_eq!(payloads.len(), 2, "{payloads:?}");
    assert_ne!(payloads.last().map(String::as_str), Some("[DONE]"));
    let error: Value = serde_json::from_str(&payloads[1]).unwrap();
    assert_eq!(error["error"]["code"], "incomplete_stream");
    assert_eq!(error["error"]["retryable"], false);
    assert!(text.contains("Partial"));
    adapter.shutdown().await;
    fake.shutdown();
}

#[tokio::test]
async fn adapter_cancels_canonical_turn_when_client_disconnects() {
    let fake = FakeCanonical::start(vec![Scenario::StreamCancelAware {
        text: "Wait".into(),
    }])
    .await;
    let adapter = start_adapter(&fake).await;
    let response = chat_request(
        &adapter.url,
        true,
        json!([{"role": "user", "content": "Take your time."}]),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let mut chunks = response.bytes_stream();
    let first = tokio::time::timeout(Duration::from_secs(3), chunks.next())
        .await
        .expect("first chunk arrives")
        .expect("stream has a chunk")
        .unwrap();
    assert!(String::from_utf8_lossy(&first).contains("Wait"));
    drop(chunks);

    let request_id = fake.seen()[0].body["request_id"]
        .as_str()
        .unwrap()
        .to_string();
    let mut cancelled = false;
    for _ in 0..100 {
        if fake.cancels().iter().any(|id| id == &request_id) {
            cancelled = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    assert!(cancelled, "adapter must cancel the canonical turn on disconnect");
    adapter.shutdown().await;
    fake.shutdown();
}

#[tokio::test]
async fn adapter_shutdown_cancels_active_turns() {
    let fake = FakeCanonical::start(vec![Scenario::StreamCancelAware {
        text: "Wait".into(),
    }])
    .await;
    let adapter = start_adapter(&fake).await;
    let response = chat_request(
        &adapter.url,
        true,
        json!([{"role": "user", "content": "Keep going."}]),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let mut chunks = response.bytes_stream();
    let first = tokio::time::timeout(Duration::from_secs(3), chunks.next())
        .await
        .expect("first chunk arrives")
        .expect("stream has a chunk")
        .unwrap();
    assert!(String::from_utf8_lossy(&first).contains("Wait"));
    let request_id = fake.seen()[0].body["request_id"]
        .as_str()
        .unwrap()
        .to_string();
    adapter.shutdown().await;
    assert!(
        fake.cancels().iter().any(|id| id == &request_id),
        "shutdown must cancel active canonical turns"
    );
    fake.shutdown();
}

#[tokio::test]
async fn adapter_stream_decodes_with_chabeau() {
    use chabeau::api::adapters::AdapterKind;
    use chabeau::api::neutral::StreamEvent;
    use chabeau::core::chat_stream::{SimpleSseFramer, SseFrame, SseFramer};

    let fake = FakeCanonical::start(vec![Scenario::StreamText {
        parts: vec!["Hel".into(), "lo, ".into(), "world!".into()],
        finish_reason: "stop".into(),
        usage: Some(Usage::from_counts(5, 3)),
        with_tool: false,
    }])
    .await;
    let adapter = start_adapter(&fake).await;
    let response = chat_request(
        &adapter.url,
        true,
        json!([{"role": "user", "content": "Say hello."}]),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = response.bytes().await.unwrap();

    let mut framer = SimpleSseFramer::new();
    let mut decoder = AdapterKind::OpenaiChatCompletions.stream_decoder();
    let mut text = String::new();
    let mut completed = false;
    let mut usage_seen = false;
    let mut handle_frame = |frame: SseFrame,
                            text: &mut String,
                            completed: &mut bool,
                            usage_seen: &mut bool| {
        if let SseFrame::Data(payload) = frame {
            for event in decoder.decode_event(&payload) {
                match event {
                    StreamEvent::TextDelta(delta) => text.push_str(&delta),
                    StreamEvent::Usage(_) => *usage_seen = true,
                    StreamEvent::Completed { .. } => *completed = true,
                    StreamEvent::Failed(error) => panic!("adapter stream failed: {error:?}"),
                    _ => {}
                }
            }
        }
    };
    for chunk in bytes.chunks(7) {
        for frame in framer.push(chunk) {
            handle_frame(frame, &mut text, &mut completed, &mut usage_seen);
        }
    }
    for frame in framer.finish() {
        handle_frame(frame, &mut text, &mut completed, &mut usage_seen);
    }
    assert_eq!(text, "Hello, world!");
    assert!(completed, "Chabeau sees the final [DONE] frame");
    assert!(usage_seen, "Chabeau decodes the usage chunk");
    adapter.shutdown().await;
    fake.shutdown();
}

#[test]
fn talk_cli_adapter_roundtrip() {
    let llm = talk_testkit::fake_llm::FakeLlm::with_script(vec![
        talk_testkit::fake_llm::Reply::text("Hello from talkd."),
    ]);
    let server = talk_testkit::server::TestServer::start(llm.url());
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let client = CanonicalClient::new(server.base_url()).unwrap();
        let adapter = Adapter::new(client).bind().await.unwrap();
        let response = chat_request(
            &adapter.url,
            false,
            json!([{"role": "user", "content": "Hello."}]),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["choices"][0]["message"]["content"], "Hello from talkd.");
        adapter.shutdown().await;
    });
    drop(runtime);
    server.stop();
}
