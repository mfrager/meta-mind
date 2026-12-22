//! Scripted OpenAI-compatible server tests for the agent loop.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{json, Value};
use talk_pack::{
    boot, AgentManage, AgentService, ConversationHistory, StoredMessage, TalkConfig, TalkError,
    TurnEvent,
};

#[derive(Debug, Clone)]
enum FakeStep {
    ToolCall { id: String, command: String },
    ToolCallNamed {
        id: String,
        name: String,
        arguments: String,
    },
    ToolCalls { calls: Vec<(String, String)> },
    Text { parts: Vec<String> },
    TextAndToolCall { text: String, id: String, command: String },
    ReasoningThenText { reasoning: String, text: String },
    Delayed { delay: Duration, text: String },
}

#[derive(Debug, Clone)]
struct SeenRequest {
    auth: Option<String>,
    body: Value,
}

#[derive(Clone)]
struct FakeState {
    script: Arc<Mutex<VecDeque<FakeStep>>>,
    seen: Arc<Mutex<Vec<SeenRequest>>>,
}

struct FakeServer {
    url: String,
    seen: Arc<Mutex<Vec<SeenRequest>>>,
    handle: tokio::task::JoinHandle<()>,
}

impl FakeServer {
    fn shutdown(self) {
        self.handle.abort();
    }
}

fn sse_frame(value: Value) -> String {
    format!("data: {value}\n\n")
}

fn tool_call_delta(index: usize, id: &str, command: &str) -> Value {
    tool_call_named_delta(index, id, "bash", &json!({"command": command}).to_string())
}

fn tool_call_named_delta(index: usize, id: &str, name: &str, arguments: &str) -> Value {
    json!({
        "index": index,
        "id": id,
        "type": "function",
        "function": {
            "name": name,
            "arguments": arguments
        }
    })
}

fn sse_for(step: &FakeStep) -> String {
    match step {
        FakeStep::ToolCall { id, command } => {
            let mut out = sse_frame(json!({
                "choices": [{
                    "delta": {"tool_calls": [tool_call_delta(0, id, command)]},
                    "finish_reason": null
                }]
            }));
            out.push_str(&sse_frame(json!({
                "choices": [{
                    "delta": {},
                    "finish_reason": "tool_calls"
                }],
                "usage": {"prompt_tokens": 11, "completion_tokens": 7}
            })));
            out.push_str("data: [DONE]\n\n");
            out
        }
        FakeStep::ToolCallNamed {
            id,
            name,
            arguments,
        } => {
            let mut out = sse_frame(json!({
                "choices": [{
                    "delta": {"tool_calls": [tool_call_named_delta(0, id, name, arguments)]},
                    "finish_reason": null
                }]
            }));
            out.push_str(&sse_frame(json!({
                "choices": [{
                    "delta": {},
                    "finish_reason": "tool_calls"
                }],
                "usage": {"prompt_tokens": 11, "completion_tokens": 7}
            })));
            out.push_str("data: [DONE]\n\n");
            out
        }
        FakeStep::ToolCalls { calls } => {
            let tool_calls: Vec<Value> = calls
                .iter()
                .enumerate()
                .map(|(index, (id, command))| tool_call_delta(index, id, command))
                .collect();
            let mut out = sse_frame(json!({
                "choices": [{
                    "delta": {"tool_calls": tool_calls},
                    "finish_reason": null
                }]
            }));
            out.push_str(&sse_frame(json!({
                "choices": [{
                    "delta": {},
                    "finish_reason": "tool_calls"
                }],
                "usage": {"prompt_tokens": 11, "completion_tokens": 9}
            })));
            out.push_str("data: [DONE]\n\n");
            out
        }
        FakeStep::Text { parts } => text_sse(parts),
        FakeStep::TextAndToolCall { text, id, command } => {
            let mut out = sse_frame(json!({
                "choices": [{
                    "delta": {"content": text},
                    "finish_reason": null
                }]
            }));
            out.push_str(&sse_frame(json!({
                "choices": [{
                    "delta": {"tool_calls": [tool_call_delta(0, id, command)]},
                    "finish_reason": null
                }]
            })));
            out.push_str(&sse_frame(json!({
                "choices": [{
                    "delta": {},
                    "finish_reason": "tool_calls"
                }],
                "usage": {"prompt_tokens": 11, "completion_tokens": 5}
            })));
            out.push_str("data: [DONE]\n\n");
            out
        }
        FakeStep::ReasoningThenText { reasoning, text } => {
            let mut out = sse_frame(json!({
                "choices": [{
                    "delta": {"reasoning_content": reasoning},
                    "finish_reason": null
                }]
            }));
            out.push_str(&text_sse(&[text.clone()]));
            out
        }
        FakeStep::Delayed { text, .. } => text_sse(&[text.clone()]),
    }
}

fn text_sse(parts: &[String]) -> String {
    let mut out = String::new();
    for part in parts {
        out.push_str(&sse_frame(json!({
            "choices": [{
                "delta": {"content": part},
                "finish_reason": null
            }]
        })));
    }
    out.push_str(&sse_frame(json!({
        "choices": [{
            "delta": {},
            "finish_reason": "stop"
        }],
        "usage": {"prompt_tokens": 13, "completion_tokens": 6}
    })));
    out.push_str("data: [DONE]\n\n");
    out
}

async fn chat_handler(
    State(state): State<FakeState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let auth = headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    state
        .seen
        .lock()
        .unwrap()
        .push(SeenRequest { auth, body });
    let Some(step) = state.script.lock().unwrap().pop_front() else {
        return (StatusCode::INTERNAL_SERVER_ERROR, "script exhausted").into_response();
    };
    if let FakeStep::Delayed { delay, .. } = &step {
        tokio::time::sleep(*delay).await;
    }
    Response::builder()
        .header("content-type", "text/event-stream")
        .body(sse_for(&step).into())
        .unwrap()
}

async fn start_fake(script: Vec<FakeStep>) -> FakeServer {
    let state = FakeState {
        script: Arc::new(Mutex::new(script.into())),
        seen: Arc::new(Mutex::new(Vec::new())),
    };
    let seen = state.seen.clone();
    let app = Router::new()
        .route("/v1/chat/completions", post(chat_handler))
        .with_state(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    FakeServer {
        url: format!("http://{addr}"),
        seen,
        handle,
    }
}

fn test_config(dir: &Path, host: &str) -> TalkConfig {
    let raw = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../config/talk.toml"),
    )
    .unwrap();
    let mut config: TalkConfig = toml::from_str(&raw).unwrap();
    config.storage.graph_path = dir.join("graph");
    config.context.ccr_path = dir.join("ccr.sqlite");
    config.prompt.path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../talk/prompts/system.md");
    config.llm.openai.host = host.to_string();
    config.llm.openai.api_key_env = String::new();
    config
}

fn names(events: &[TurnEvent]) -> Vec<&'static str> {
    events.iter().map(TurnEvent::name).collect()
}

fn final_text(events: &[TurnEvent]) -> Option<String> {
    events.iter().rev().find_map(|event| match event {
        TurnEvent::TurnCompleted { text, .. } => Some(text.clone()),
        _ => None,
    })
}

fn failed_code(events: &[TurnEvent]) -> Option<String> {
    events.iter().rev().find_map(|event| match event {
        TurnEvent::TurnFailed { code, .. } => Some(code.clone()),
        _ => None,
    })
}

#[tokio::test]
async fn bash_write_persists_name_transcript_and_later_turn_reads_it() {
    let fake = start_fake(vec![
        FakeStep::ToolCallNamed {
            id: "call-write".into(),
            name: "data".into(),
            arguments: json!({"items": [{"op": "set", "path": "user.name", "value": "Ada"}]})
                .to_string(),
        },
        FakeStep::Text {
            parts: vec!["Saved. ".into(), "Ada is in /user/name.txt.".into()],
        },
        FakeStep::ToolCall {
            id: "call-read".into(),
            command: "cat /user/name.txt".into(),
        },
        FakeStep::Text {
            parts: vec!["Your name is Ada.".into()],
        },
    ])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let booted = boot(test_config(dir.path(), &fake.url)).unwrap();
    let runtime = booted.runtime.clone();
    let session = runtime.history.create_session().unwrap();

    let events = runtime
        .agent
        .run_turn(
            &session,
            "My name is Ada. Save it to /user/name.txt with the bash tool.",
        )
        .await;
    assert_eq!(
        names(&events),
        vec![
            "turn.started",
            "tool.started",
            "tool.finished",
            "text.delta",
            "text.delta",
            "turn.completed"
        ]
    );
    assert_eq!(
        final_text(&events).as_deref(),
        Some("Saved. Ada is in /user/name.txt.")
    );
    let tool_started = events.iter().find_map(|event| match event {
        TurnEvent::ToolStarted {
            call_id,
            name,
            command,
        } => Some((call_id.clone(), name.clone(), command.clone())),
        _ => None,
    });
    assert_eq!(
        tool_started,
        Some((
            "call-write".into(),
            "data".into(),
            "data: 1 items".into()
        ))
    );
    assert!(events.iter().any(|event| matches!(
        event,
        TurnEvent::ToolFinished {
            call_id,
            ok: true,
            output: Some(_),
            error: None,
            ..
        } if call_id == "call-write"
    )));

    assert_eq!(runtime.identity.read_name().unwrap().as_deref(), Some("Ada"));
    let transcript = runtime.history.recent_messages(&session, 20).unwrap();
    let roles: Vec<&str> = transcript.iter().map(|message| message.role.as_str()).collect();
    assert_eq!(roles, vec!["user", "assistant", "tool", "assistant"]);
    assert_eq!(transcript[3].content, "Saved. Ada is in /user/name.txt.");
    let turtle = runtime.history.read_transcript_turtle(&session).unwrap();
    assert!(turtle.contains("urn:mm:talk:Message"));
    assert!(turtle.contains("Saved. Ada is in /user/name.txt."));

    let second = runtime
        .agent
        .run_turn(&session, "What is my name? Check /user/name.txt.")
        .await;
    assert_eq!(second.last().map(TurnEvent::name), Some("turn.completed"));
    assert!(second.iter().any(|event| matches!(
        event,
        TurnEvent::ToolStarted { command, .. } if command == "cat /user/name.txt"
    )));
    assert!(second.iter().any(|event| matches!(
        event,
        TurnEvent::ToolFinished {
            ok: true,
            output: Some(output),
            ..
        } if output == "The user's name is: Ada"
    )));
    assert_eq!(final_text(&second).as_deref(), Some("Your name is Ada."));
    let transcript = runtime.history.recent_messages(&session, 20).unwrap();
    assert_eq!(transcript.len(), 8);

    let seen = fake.seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 4);
    assert!(seen.iter().all(|request| request.auth.is_none()));
    assert_eq!(seen[0].body["model"], "ternary-bonsai-2-4b-mlx");
    assert_eq!(seen[0].body["tool_choice"], "auto");
    assert_eq!(seen[0].body["tools"][0]["function"]["name"], "bash");
    fake.shutdown();
}

#[tokio::test]
async fn text_before_tool_call_is_in_final_text_and_matches_deltas() {
    let fake = start_fake(vec![
        FakeStep::TextAndToolCall {
            text: "Checking. ".into(),
            id: "call-read".into(),
            command: "cat /user/name.txt".into(),
        },
        FakeStep::Text {
            parts: vec!["No name yet.".into()],
        },
    ])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let booted = boot(test_config(dir.path(), &fake.url)).unwrap();
    let session = booted.runtime.history.create_session().unwrap();
    let events = booted.runtime.agent.run_turn(&session, "Do you know me?").await;
    let deltas: String = events
        .iter()
        .filter_map(|event| match event {
            TurnEvent::TextDelta { delta } => Some(delta.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(deltas, "Checking. No name yet.");
    assert_eq!(final_text(&events).as_deref(), Some(deltas.as_str()));
    assert!(events.iter().any(|event| matches!(
        event,
        TurnEvent::TurnCompleted { finish_reason, .. } if finish_reason == "stop"
    )));
    fake.shutdown();
}

#[tokio::test]
async fn failed_tool_result_does_not_fail_the_turn() {
    let fake = start_fake(vec![
        FakeStep::ToolCall {
            id: "call-bad".into(),
            command: "not-a-command".into(),
        },
        FakeStep::Text {
            parts: vec!["That command failed.".into()],
        },
    ])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let booted = boot(test_config(dir.path(), &fake.url)).unwrap();
    let session = booted.runtime.history.create_session().unwrap();
    let events = booted.runtime.agent.run_turn(&session, "Run a bad command.").await;
    assert!(events.iter().any(|event| matches!(
        event,
        TurnEvent::ToolFinished { ok: false, error: Some(_), .. }
    )));
    assert_eq!(
        final_text(&events).as_deref(),
        Some("That command failed.")
    );
    assert!(events.iter().any(|event| matches!(event, TurnEvent::TurnCompleted { .. })));
    fake.shutdown();
}

#[tokio::test]
async fn reasoning_text_is_not_forwarded_to_events() {
    let fake = start_fake(vec![FakeStep::ReasoningThenText {
        reasoning: "secret reasoning tokens".into(),
        text: "Visible answer.".into(),
    }])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let booted = boot(test_config(dir.path(), &fake.url)).unwrap();
    let session = booted.runtime.history.create_session().unwrap();
    let events = booted
        .runtime
        .agent
        .run_turn(&session, "Say something useful.")
        .await;
    let joined: String = events
        .iter()
        .filter_map(|event| match event {
            TurnEvent::TextDelta { delta } => Some(delta.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(joined, "Visible answer.");
    assert_eq!(final_text(&events).as_deref(), Some("Visible answer."));
    let debug = format!("{events:?}");
    assert!(!debug.contains("secret reasoning"), "{debug}");
    fake.shutdown();
}

#[tokio::test]
async fn max_steps_limit_ends_turn_failed() {
    let fake = start_fake(vec![FakeStep::ToolCallNamed {
        id: "call-1".into(),
        name: "data".into(),
        arguments: json!({"items": [{"op": "set", "path": "user.name", "value": "Ada"}]})
            .to_string(),
    }])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let mut config = test_config(dir.path(), &fake.url);
    config.agent.max_steps = 1;
    let booted = boot(config).unwrap();
    let session = booted.runtime.history.create_session().unwrap();
    let events = booted.runtime.agent.run_turn(&session, "Save Ada.").await;
    assert_eq!(failed_code(&events).as_deref(), Some("max_steps"));
    assert_eq!(
        booted.runtime.identity.read_name().unwrap().as_deref(),
        Some("Ada")
    );
    fake.shutdown();
}

#[tokio::test]
async fn max_tool_calls_limit_fails_before_tool_execution() {
    let fake = start_fake(vec![FakeStep::ToolCalls {
        calls: vec![
            ("call-a".into(), "cat /user/name.txt".into()),
            ("call-b".into(), "cat /user/name.txt".into()),
        ],
    }])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let mut config = test_config(dir.path(), &fake.url);
    config.agent.max_tool_calls = 1;
    let booted = boot(config).unwrap();
    let session = booted.runtime.history.create_session().unwrap();
    let events = booted.runtime.agent.run_turn(&session, "Save two names.").await;
    assert_eq!(failed_code(&events).as_deref(), Some("max_tool_calls"));
    assert!(!events
        .iter()
        .any(|event| matches!(event, TurnEvent::ToolStarted { .. })));
    assert_eq!(booted.runtime.identity.read_name().unwrap(), None);
    fake.shutdown();
}

#[tokio::test]
async fn turn_deadline_fails_with_timeout() {
    let fake = start_fake(vec![FakeStep::Delayed {
        delay: Duration::from_millis(1500),
        text: "Too late.".into(),
    }])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let mut config = test_config(dir.path(), &fake.url);
    config.agent.turn_timeout_seconds = 1;
    let booted = boot(config).unwrap();
    let session = booted.runtime.history.create_session().unwrap();
    let events = booted.runtime.agent.run_turn(&session, "Wait forever.").await;
    assert_eq!(failed_code(&events).as_deref(), Some("timeout"));
    fake.shutdown();
}

#[tokio::test]
async fn cancel_token_stops_the_loop_and_keeps_completed_messages() {
    let fake = start_fake(vec![FakeStep::Delayed {
        delay: Duration::from_secs(2),
        text: "Should not arrive.".into(),
    }])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let booted = boot(test_config(dir.path(), &fake.url)).unwrap();
    let runtime = booted.runtime.clone();
    let session = runtime.history.create_session().unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let token = cancel.clone();
    let agent = runtime.agent.clone();
    let session_for_turn = session.clone();
    let handle = tokio::spawn(async move {
        agent
            .run_turn_with_cancel(&session_for_turn, "Take your time.", token)
            .await
    });
    tokio::time::sleep(Duration::from_millis(120)).await;
    cancel.store(true, Ordering::SeqCst);
    let events = handle.await.unwrap();
    assert_eq!(events.last().map(TurnEvent::name), Some("turn.cancelled"));
    assert!(!events.iter().any(|event| matches!(
        event,
        TurnEvent::TurnCompleted { .. } | TurnEvent::TurnFailed { .. }
    )));
    let messages = runtime.history.recent_messages(&session, 10).unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].role, "user");
    fake.shutdown();
}

struct FailingHistory {
    inner: Arc<dyn ConversationHistory>,
    fail_role: &'static str,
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
        session_id: &str,
        role: &str,
        content: &str,
        tool_call_id: Option<&str>,
        tool_name: Option<&str>,
    ) -> Result<StoredMessage, TalkError> {
        if role == self.fail_role {
            return Err(TalkError::Rdf("simulated RDF write failure".into()));
        }
        self.inner.append_message(
            session_id,
            role,
            content,
            tool_call_id,
            tool_name,
        )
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
async fn rdf_write_failure_fails_turn_before_assistant_completion() {
    let fake = start_fake(vec![FakeStep::Text {
        parts: vec!["Should not be saved.".into()],
    }])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let booted = boot(test_config(dir.path(), &fake.url)).unwrap();
    let runtime = booted.runtime.clone();
    let history: Arc<dyn ConversationHistory> = Arc::new(FailingHistory {
        inner: runtime.history.clone(),
        fail_role: "assistant",
    });
    let agent = AgentService::new(
        runtime.prompt.clone(),
        history,
        runtime.llm.clone(),
        runtime.tools.clone(),
        booted.config.llm.model.clone(),
        booted.config.agent.max_steps,
        booted.config.agent.max_tool_calls,
        Duration::from_secs(booted.config.agent.turn_timeout_seconds),
        booted.config.llm.max_tokens,
        booted.config.llm.temperature,
    );
    let session = runtime.history.create_session().unwrap();
    let events = agent.run_turn(&session, "Hello.").await;
    assert_eq!(events.last().map(TurnEvent::name), Some("turn.failed"));
    assert_eq!(failed_code(&events).as_deref(), Some("persistence"));
    assert!(!events
        .iter()
        .any(|event| matches!(event, TurnEvent::TurnCompleted { .. })));
    let messages = runtime.history.recent_messages(&session, 10).unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].role, "user");
    let transcript = runtime.history.read_transcript_turtle(&session).unwrap();
    assert!(!transcript.contains("Should not be saved."), "{transcript}");
    fake.shutdown();
}

#[tokio::test]
async fn upstream_http_error_becomes_turn_failed() {
    let fake = start_fake(vec![]).await;
    let dir = tempfile::tempdir().unwrap();
    let booted = boot(test_config(dir.path(), &fake.url)).unwrap();
    let session = booted.runtime.history.create_session().unwrap();
    let events = booted.runtime.agent.run_turn(&session, "Hello.").await;
    assert_eq!(
        failed_code(&events).as_deref(),
        Some("upstream_unavailable")
    );
    fake.shutdown();
}
