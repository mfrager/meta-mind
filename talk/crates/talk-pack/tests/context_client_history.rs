//! Phase 4 client-history turns: supplied history affects the request but is
//! not written into the stored transcript.

use std::path::Path;
use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::response::Response;
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{json, Value};
use talk_pack::{boot, AgentTurnInput, PromptMessage, TalkConfig, TurnEvent};

#[derive(Clone)]
struct FakeState {
    seen: Arc<Mutex<Vec<Value>>>,
}

async fn chat_handler(
    State(state): State<FakeState>,
    Json(body): Json<Value>,
) -> Response {
    state.seen.lock().unwrap().push(body);
    let mut out = String::new();
    out.push_str(&format!(
        "data: {}\n\n",
        json!({"choices": [{"delta": {"content": "Answer."}, "finish_reason": null}]})
    ));
    out.push_str(&format!(
        "data: {}\n\n",
        json!({"choices": [{"delta": {}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 5, "completion_tokens": 2}})
    ));
    out.push_str("data: [DONE]\n\n");
    Response::builder()
        .header("content-type", "text/event-stream")
        .body(out.into())
        .unwrap()
}

async fn start_fake() -> (String, Arc<Mutex<Vec<Value>>>, tokio::task::JoinHandle<()>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let state = FakeState { seen: seen.clone() };
    let app = Router::new()
        .route("/v1/chat/completions", post(chat_handler))
        .with_state(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{addr}"), seen, handle)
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

#[tokio::test]
async fn client_history_not_rewritten() {
    let (url, seen, handle) = start_fake().await;
    let dir = tempfile::tempdir().unwrap();
    let booted = boot(test_config(dir.path(), &url)).unwrap();
    let runtime = booted.runtime.clone();
    let session = runtime.history.create_session().unwrap();

    let input = AgentTurnInput {
        message: "Current question.".into(),
        history: Some(vec![
            PromptMessage::new("user", "Old supplied question."),
            PromptMessage::new("assistant", "Old supplied reply."),
        ]),
        max_tokens: None,
        temperature: None,
    };
    let events = runtime
        .agent
        .run_turn_with_input(
            &session,
            "turn-client",
            input,
            Arc::new(std::sync::atomic::AtomicBool::new(false)),
            Arc::new(|_| {}),
        )
        .await;
    assert!(
        events
            .iter()
            .any(|event| matches!(event, TurnEvent::TurnCompleted { .. })),
        "{events:?}"
    );

    // The request saw the supplied history and the new user message.
    let requests = seen.lock().unwrap().clone();
    assert_eq!(requests.len(), 1);
    let prompt = format!("{:?}", requests[0]["messages"]);
    assert!(prompt.contains("Old supplied question."), "{prompt}");
    assert!(prompt.contains("Old supplied reply."), "{prompt}");
    assert!(prompt.contains("Current question."), "{prompt}");
    assert!(!prompt.contains("Answer."), "{prompt}");

    // The stored transcript holds only the new user message and reply.
    let stored = runtime.history.recent_messages(&session, 10).unwrap();
    let contents: Vec<&str> = stored.iter().map(|message| message.content.as_str()).collect();
    assert_eq!(contents, vec!["Current question.", "Answer."]);
    handle.abort();
}
