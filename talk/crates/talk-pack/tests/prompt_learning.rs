//! Phase 3 learning prompt flow: scripted model saves through `data` and reads
//! the saved value back on a later turn.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{json, Value};
use talk_pack::{boot, TalkConfig, TurnEvent};

#[derive(Debug, Clone)]
enum Step {
    ToolCall {
        id: String,
        name: String,
        arguments: String,
    },
    Text {
        text: String,
    },
}

#[derive(Clone)]
struct FakeState {
    script: Arc<Mutex<VecDeque<Step>>>,
    seen: Arc<Mutex<Vec<Value>>>,
}

struct FakeServer {
    url: String,
    seen: Arc<Mutex<Vec<Value>>>,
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

fn step_sse(step: &Step) -> String {
    match step {
        Step::ToolCall {
            id,
            name,
            arguments,
        } => {
            let mut out = sse_frame(json!({
                "choices": [{
                    "delta": {"tool_calls": [{
                        "index": 0,
                        "id": id,
                        "type": "function",
                        "function": {"name": name, "arguments": arguments}
                    }]},
                    "finish_reason": null
                }]
            }));
            out.push_str(&sse_frame(json!({
                "choices": [{
                    "delta": {},
                    "finish_reason": "tool_calls"
                }],
                "usage": {"prompt_tokens": 10, "completion_tokens": 5}
            })));
            out.push_str("data: [DONE]\n\n");
            out
        }
        Step::Text { text } => {
            let mut out = sse_frame(json!({
                "choices": [{
                    "delta": {"content": text},
                    "finish_reason": null
                }]
            }));
            out.push_str(&sse_frame(json!({
                "choices": [{
                    "delta": {},
                    "finish_reason": "stop"
                }],
                "usage": {"prompt_tokens": 10, "completion_tokens": 5}
            })));
            out.push_str("data: [DONE]\n\n");
            out
        }
    }
}

async fn chat_handler(
    State(state): State<FakeState>,
    Json(body): Json<Value>,
) -> Response {
    state.seen.lock().unwrap().push(body);
    let Some(step) = state.script.lock().unwrap().pop_front() else {
        return (StatusCode::INTERNAL_SERVER_ERROR, "script exhausted").into_response();
    };
    Response::builder()
        .header("content-type", "text/event-stream")
        .body(step_sse(&step).into())
        .unwrap()
}

async fn start_fake(script: Vec<Step>) -> FakeServer {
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

fn tool_output(events: &[TurnEvent]) -> String {
    events
        .iter()
        .filter_map(|event| match event {
            TurnEvent::ToolFinished {
                ok: true,
                output: Some(output),
                ..
            } => Some(output.clone()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test]
async fn learning_prompt_guides_save() {
    let fake = start_fake(vec![
        Step::ToolCall {
            id: "call-save".into(),
            name: "data".into(),
            arguments: json!({
                "items": [{"op": "set", "path": "projects.language", "value": "Rust"}]
            })
            .to_string(),
        },
        Step::Text {
            text: "Saved that the project uses Rust.".into(),
        },
        Step::ToolCall {
            id: "call-read".into(),
            name: "bash".into(),
            arguments: json!({"command": "cat /projects/language"}).to_string(),
        },
        Step::Text {
            text: "The project language is Rust.".into(),
        },
    ])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let booted = boot(test_config(dir.path(), &fake.url)).unwrap();
    let runtime = booted.runtime.clone();
    let session = runtime.history.create_session().unwrap();

    let first = runtime
        .agent
        .run_turn(&session, "The project uses Rust. Remember that.")
        .await;
    assert!(first.iter().any(|event| matches!(
        event,
        TurnEvent::ToolFinished { ok: true, .. }
    )));
    assert!(first.iter().any(|event| matches!(
        event,
        TurnEvent::TurnCompleted { .. }
    )));
    let stored = runtime
        .data
        .get(&talk_pack::DataPath::new("projects.language"))
        .unwrap()
        .expect("saved value exists");
    assert_eq!(stored.value, "Rust");

    let second = runtime
        .agent
        .run_turn(&session, "What language does the project use?")
        .await;
    assert!(second.iter().any(|event| matches!(
        event,
        TurnEvent::ToolFinished { ok: true, .. }
    )));
    assert!(tool_output(&second).contains("Rust"), "{second:?}");
    assert!(second.iter().any(|event| matches!(
        event,
        TurnEvent::TurnCompleted { .. }
    )));

    let seen = fake.seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 4);
    let prompt = seen[0]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|message| message["content"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(prompt.contains("When new information appears:"), "{prompt}");
    assert!(prompt.contains("data"), "{prompt}");
    let tools: Vec<&str> = seen[0]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["function"]["name"].as_str().unwrap())
        .collect();
    assert_eq!(tools.first().copied(), Some("bash"));
    assert!(tools.contains(&"data"), "{tools:?}");
    // A later turn's dynamic overlay sees the saved value's revision context.
    let second_prompt = seen[2]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|message| message["content"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(second_prompt.contains("CURRENT STATE"), "{second_prompt}");
    fake.shutdown();
}
