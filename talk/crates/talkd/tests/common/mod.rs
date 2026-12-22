//! Shared test helpers: scripted OpenAI server, Talk app state, and SSE parsing.

#![allow(dead_code)]

use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{json, Value};
use talk_pack::{boot, TalkConfig};
use talkd::AppState;
use tempfile::TempDir;

#[derive(Debug, Clone)]
pub enum FakeStep {
    ToolCall {
        id: String,
        command: String,
    },
    ToolCallNamed {
        id: String,
        name: String,
        arguments: String,
    },
    ToolCalls {
        calls: Vec<(String, String)>,
    },
    Text {
        parts: Vec<String>,
    },
    TextFinish {
        parts: Vec<String>,
        finish_reason: String,
    },
    TextAndToolCall {
        text: String,
        id: String,
        command: String,
    },
    TextThenMalformed {
        text: String,
    },
    Delayed {
        delay: Duration,
        text: String,
    },
}

#[derive(Debug, Clone)]
pub struct SeenRequest {
    pub auth: Option<String>,
    pub body: Value,
}

#[derive(Clone)]
struct FakeState {
    script: Arc<Mutex<VecDeque<FakeStep>>>,
    seen: Arc<Mutex<Vec<SeenRequest>>>,
}

pub struct FakeServer {
    pub url: String,
    pub seen: Arc<Mutex<Vec<SeenRequest>>>,
    handle: tokio::task::JoinHandle<()>,
}

impl FakeServer {
    pub fn shutdown(self) {
        self.handle.abort();
    }

    pub fn requests(&self) -> Vec<SeenRequest> {
        self.seen.lock().unwrap().clone()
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

fn text_sse(parts: &[String], finish_reason: &str) -> String {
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
            "finish_reason": finish_reason
        }],
        "usage": {"prompt_tokens": 13, "completion_tokens": 6}
    })));
    out.push_str("data: [DONE]\n\n");
    out
}

fn tool_sse(text: Option<&str>, calls: &[(String, String)]) -> String {
    let mut out = String::new();
    if let Some(text) = text {
        out.push_str(&sse_frame(json!({
            "choices": [{
                "delta": {"content": text},
                "finish_reason": null
            }]
        })));
    }
    let tool_calls: Vec<Value> = calls
        .iter()
        .enumerate()
        .map(|(index, (id, command))| tool_call_delta(index, id, command))
        .collect();
    out.push_str(&sse_frame(json!({
        "choices": [{
            "delta": {"tool_calls": tool_calls},
            "finish_reason": null
        }]
    })));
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

fn sse_for(step: &FakeStep) -> String {
    match step {
        FakeStep::ToolCall { id, command } => {
            tool_sse(None, &[(id.clone(), command.clone())])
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
        FakeStep::ToolCalls { calls } => tool_sse(None, calls),
        FakeStep::Text { parts } => text_sse(parts, "stop"),
        FakeStep::TextFinish {
            parts,
            finish_reason,
        } => text_sse(parts, finish_reason),
        FakeStep::TextAndToolCall { text, id, command } => {
            tool_sse(Some(text), &[(id.clone(), command.clone())])
        }
        FakeStep::TextThenMalformed { text } => {
            let mut out = sse_frame(json!({
                "choices": [{
                    "delta": {"content": text},
                    "finish_reason": null
                }]
            }));
            out.push_str("data: {not json}\n\n");
            out
        }
        FakeStep::Delayed { text, .. } => text_sse(&[text.clone()], "stop"),
    }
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

pub async fn start_fake(script: Vec<FakeStep>) -> FakeServer {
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

pub fn test_config(dir: &Path, host: &str) -> TalkConfig {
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

pub fn test_state(host: &str) -> (TempDir, Arc<AppState>) {
    let dir = tempfile::tempdir().unwrap();
    let booted = boot(test_config(dir.path(), host)).unwrap();
    (dir, Arc::new(AppState::from_booted(booted)))
}

#[derive(Debug, Clone)]
pub struct NativeEvent {
    pub id: u64,
    pub name: String,
    pub data: Value,
}

pub fn parse_native_sse(bytes: &[u8]) -> Vec<NativeEvent> {
    let text = String::from_utf8_lossy(bytes);
    let mut events = Vec::new();
    for frame in text.split("\n\n") {
        let mut id = None;
        let mut name = None;
        let mut data_lines = Vec::new();
        for line in frame.lines() {
            let line = line.trim_end_matches('\r');
            if let Some(rest) = line.strip_prefix("id:") {
                id = rest.trim().parse::<u64>().ok();
            } else if let Some(rest) = line.strip_prefix("event:") {
                name = Some(rest.trim().to_string());
            } else if let Some(rest) = line.strip_prefix("data:") {
                data_lines.push(rest.strip_prefix(' ').unwrap_or(rest).to_string());
            }
        }
        if let Some(name) = name {
            let id = id.expect("SSE event has an id");
            let payload = data_lines.join("\n");
            let data: Value = serde_json::from_str(&payload).unwrap_or_else(|error| {
                panic!("event data is not JSON: {error}: {payload:?}");
            });
            events.push(NativeEvent { id, name, data });
        }
    }
    events
}

pub fn sse_data_payloads(bytes: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(bytes);
    text.lines()
        .filter_map(|line| line.trim_end_matches('\r').strip_prefix("data:"))
        .map(|rest| rest.strip_prefix(' ').unwrap_or(rest).to_string())
        .collect()
}
