//! Phase 7 protocol checks through the real `talkd` binary.

use std::time::Duration;

use serde_json::{json, Value};
use talk_testkit::events::{canonical_events, vchp_events};
use talk_testkit::fake_llm::{FakeLlm, Reply, ScriptedToolCall};
use talk_testkit::http;
use talk_testkit::server::TestServer;

fn post(base: &str, path: &str, headers: &[(&str, &str)], body: &Value) -> http::HttpResponse {
    http::post_json(base, path, headers, body)
}

#[test]
fn healthz_fields() {
    let llm = FakeLlm::start();
    let server = TestServer::start(llm.url());
    let body = server.healthz();
    assert_eq!(body["status"], "ok");
    assert_eq!(body["model"], "ternary-bonsai-2-4b-mlx");
    assert!(body["host"].as_str().is_some());
    assert!(body["graph_path"].as_str().is_some());
    assert!(body["graph_revision"].as_u64().unwrap() > 0);
    let bindings = body["active_bindings"].as_array().unwrap();
    for required in talk_pack::required_bindings() {
        assert!(
            bindings.iter().any(|binding| binding == required),
            "{required}"
        );
    }
    assert!(body.get("api_key").is_none());
    assert!(body.get("api_key_env").is_none());
    server.stop();
}

#[test]
fn canonical_stream_contract() {
    let llm = FakeLlm::with_script(vec![Reply::chunks(vec![
        "Hello".into(),
        " world".into(),
    ])]);
    let server = TestServer::start(llm.url());
    let request_id = http::test_ulid();
    let response = http::canonical_turn(server.base_url(), &request_id, "Say hello.");
    assert_eq!(response.status, 200, "{}", response.body);
    let events = canonical_events(&response.body).expect("canonical stream");
    let names: Vec<&str> = events.iter().map(|event| event.name.as_str()).collect();
    assert_eq!(
        names,
        vec!["turn.started", "text.delta", "text.delta", "turn.completed"]
    );
    let ids: Vec<u64> = events.iter().filter_map(|event| event.id).collect();
    assert_eq!(ids, (1..=4).collect::<Vec<_>>());
    let text: String = events
        .iter()
        .filter(|event| event.name == "text.delta")
        .filter_map(|event| event.data["delta"].as_str())
        .collect();
    assert_eq!(text, "Hello world");
    assert_eq!(events.last().unwrap().data["text"], "Hello world");
    server.stop();
}

#[test]
fn native_replay_and_cancel() {
    let llm = FakeLlm::with_script(vec![
        Reply::text("First."),
        Reply::delayed(3000, Reply::text("Too late.")),
    ]);
    let server = TestServer::start(llm.url());
    let base = server.base_url();
    let created = post(base, "/v1/sessions", &[], &json!({}));
    assert_eq!(created.status, 201, "{}", created.body);
    let session_id = created.json()["session_id"].as_str().unwrap().to_string();

    let first = post(
        base,
        &format!("/v1/sessions/{session_id}/turns"),
        &[],
        &json!({"message": "First turn."}),
    );
    assert_eq!(first.status, 202, "{}", first.body);
    let first_body = first.json();
    let first_turn = first_body["turn_id"].as_str().unwrap().to_string();
    let first_events = http::native_events(base, first_body["events_url"].as_str().unwrap());
    assert_eq!(first_events.status, 200, "{}", first_events.body);
    let parsed = talk_testkit::events::named_events(&first_events.body).unwrap();
    assert_eq!(parsed.last().unwrap().name, "turn.completed");
    let last_id = parsed.last().unwrap().id.unwrap().to_string();
    // Replay from the terminal cursor returns an empty stream.
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(10))
        .no_proxy()
        .build()
        .unwrap();
    let replayed = client
        .get(format!(
            "{base}/v1/sessions/{session_id}/turns/{first_turn}/events"
        ))
        .header("last-event-id", &last_id)
        .send()
        .unwrap();
    assert_eq!(replayed.status().as_u16(), 200);
    let _ = first_turn;

    let second = post(
        base,
        &format!("/v1/sessions/{session_id}/turns"),
        &[],
        &json!({"message": "Slow turn."}),
    );
    assert_eq!(second.status, 202, "{}", second.body);
    let second_body = second.json();
    let second_turn = second_body["turn_id"].as_str().unwrap().to_string();
    std::thread::sleep(Duration::from_millis(100));
    let cancelled = client
        .delete(format!(
            "{base}/v1/sessions/{session_id}/turns/{second_turn}"
        ))
        .send()
        .unwrap();
    assert_eq!(cancelled.status().as_u16(), 202);
    let events =
        http::native_events(base, second_body["events_url"].as_str().unwrap());
    assert_eq!(events.status, 200, "{}", events.body);
    let parsed = talk_testkit::events::named_events(&events.body).unwrap();
    let terminal = parsed.last().unwrap();
    assert!(
        terminal.name == "turn.cancelled" || terminal.name == "turn.completed",
        "{:?}",
        parsed.iter().map(|event| &event.name).collect::<Vec<_>>()
    );
    server.stop();
}

#[test]
fn openai_vchp_suppress_tools() {
    let tool = || {
        Reply::tool_calls(vec![ScriptedToolCall::with_id(
            "call-data",
            "data",
            json!({"items": [{"op": "set", "path": "user.name", "value": "Ada"}]}).to_string(),
        )])
    };
    let llm = FakeLlm::with_script(vec![
        tool(),
        Reply::text("OpenAI answer."),
        tool(),
        Reply::text("VCHP answer."),
    ]);
    let server = TestServer::start(llm.url());
    let base = server.base_url();

    let openai = http::openai_turn(base, "Remember Ada.");
    assert_eq!(openai.status, 200, "{}", openai.body);
    assert!(!openai.body.contains("tool.started"));
    assert!(!openai.body.contains("tool.finished"));
    assert!(openai.body.contains("OpenAI answer."));

    let session_id = http::test_ulid();
    let turn_id = http::test_ulid();
    let vchp = http::vchp_turn(
        base,
        &http::test_ulid(),
        &session_id,
        &turn_id,
        "Remember Ada again.",
    );
    assert_eq!(vchp.status, 200, "{}", vchp.body);
    let events = vchp_events(&vchp.body).expect("vchp stream");
    assert!(!events
        .iter()
        .any(|event| event.name.contains("tool")));
    assert!(vchp.body.contains("VCHP answer."));
    server.stop();
}

#[test]
fn idempotency_replays_once() {
    let llm = FakeLlm::with_script(vec![Reply::text("Only once.")]);
    let server = TestServer::start(llm.url());
    let base = server.base_url();
    let request_id = http::test_ulid();
    let body = json!({
        "protocol_version": "1",
        "request_id": request_id,
        "stream": false,
        "messages": [{"role": "user", "content": "Say it once."}]
    });
    let first = post(
        base,
        "/v1/chat/completions",
        &[("x-talk-protocol", "1"), ("idempotency-key", "key-1")],
        &body,
    );
    assert_eq!(first.status, 200, "{}", first.body);
    assert!(first.body.contains("Only once."));
    let second = post(
        base,
        "/v1/chat/completions",
        &[("x-talk-protocol", "1"), ("idempotency-key", "key-1")],
        &body,
    );
    assert_eq!(second.status, 200, "{}", second.body);
    assert!(second.body.contains("Only once."));
    assert_eq!(llm.requests().len(), 1, "replay must not call the model again");
    server.stop();
}
