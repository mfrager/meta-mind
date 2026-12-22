//! Self-tests for the talk-testkit fixtures.

use std::time::Duration;

use chrono::Duration as ChronoDuration;
use serde_json::json;
use talk_testkit::clock::TestClock;
use talk_testkit::events::{
    canonical_events, openai_chunks, openai_payloads, EventError,
};
use talk_testkit::fake_llm::{FakeLlm, Reply, ScriptedToolCall};
use talk_testkit::faults::{FaultKind, Faults};
use talk_testkit::http::{canonical_turn, openai_turn, test_ulid, vchp_turn};
use talk_testkit::server::TestServer;
use talk_testkit::snapshot::{compare, normalize};
use talk_testkit::store::TempStore;

fn post_model(url: &str, body: serde_json::Value) -> reqwest::blocking::Response {
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(10))
        .no_proxy()
        .build()
        .unwrap()
        .post(format!("{url}/v1/chat/completions"))
        .json(&body)
        .send()
        .unwrap()
}

#[test]
fn fake_model_serves_text_tool_calls_and_records_requests() {
    let llm = FakeLlm::with_script(vec![
        Reply::text("hello fixture"),
        Reply::tool_calls(vec![ScriptedToolCall::new(
            "bash",
            r#"{"command":"ls"}"#,
        )]),
    ]);
    let body = json!({
        "model": "test-model",
        "max_tokens": 42,
        "temperature": 0.3,
        "stream": true,
        "messages": [{"role": "user", "content": "Say hello."}],
        "tools": [
            {"type": "function", "function": {"name": "bash"}},
            {"type": "function", "function": {"name": "data"}}
        ]
    });

    let text_response = post_model(llm.url(), body.clone());
    assert_eq!(text_response.status(), 200);
    let text_raw = text_response.text().unwrap();
    let chunks = openai_chunks(&text_raw).unwrap();
    let text: String = chunks
        .iter()
        .filter_map(|chunk| chunk["choices"][0]["delta"]["content"].as_str())
        .collect();
    assert_eq!(text, "hello fixture");

    let tool_response = post_model(llm.url(), body);
    assert_eq!(tool_response.status(), 200);
    let tool_raw = tool_response.text().unwrap();
    let payloads = openai_payloads(&tool_raw);
    assert!(payloads.iter().any(|payload| payload.contains("\"name\":\"bash\"")));
    assert_eq!(payloads.last().map(String::as_str), Some("[DONE]"));

    llm.wait_for_requests(2, Duration::from_secs(2));
    let requests = llm.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].model.as_deref(), Some("test-model"));
    assert_eq!(requests[0].max_tokens, Some(42));
    assert_eq!(requests[0].temperature, Some(0.3));
    assert_eq!(requests[0].tools, vec!["bash", "data"]);
    assert_eq!(requests[0].messages.len(), 1);
    assert_eq!(requests[0].stream, Some(true));
}

#[test]
fn fake_model_serves_errors_early_close_and_no_reply() {
    let llm = FakeLlm::with_script(vec![
        Reply::error(503, "model overloaded"),
        Reply::early_close(vec!["partial".into()]),
        Reply::no_reply(),
    ]);
    let body = json!({
        "model": "test",
        "stream": true,
        "messages": [{"role": "user", "content": "hi"}]
    });

    let error = post_model(llm.url(), body.clone());
    assert_eq!(error.status(), 503);
    assert!(error.text().unwrap().contains("model overloaded"));

    let broken = post_model(llm.url(), body.clone());
    assert_eq!(broken.status(), 200);
    let raw = broken.text().unwrap();
    let error = openai_chunks(&raw).unwrap_err();
    assert!(matches!(error, EventError::EarlyClose(_)), "{error}");

    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(2))
        .no_proxy()
        .build()
        .unwrap();
    let result = client
        .post(format!("{}/v1/chat/completions", llm.url()))
        .json(&body)
        .send();
    assert!(result.is_err(), "no reply must fail the client request");
}

#[test]
fn event_parser_detects_early_close_and_extra_terminal() {
    let complete = "\
event: turn.started
data: {\"turn_id\":\"a\"}

event: text.delta
data: {\"delta\":\"hi\"}

event: turn.completed
data: {\"text\":\"hi\"}

";
    let events = canonical_events(complete).unwrap();
    assert_eq!(events.len(), 3);
    assert_eq!(events.last().unwrap().name, "turn.completed");

    let early = "\
event: turn.started
data: {}

event: text.delta
data: {\"delta\":\"hi\"}

";
    let error = canonical_events(early).unwrap_err();
    assert!(matches!(error, EventError::EarlyClose(_)), "{error}");

    let extra = "\
event: turn.completed
data: {\"text\":\"one\"}

event: turn.completed
data: {\"text\":\"two\"}

";
    let error = canonical_events(extra).unwrap_err();
    assert!(matches!(error, EventError::ExtraTerminal(_)), "{error}");

    let openai_extra = "data: {\"choices\":[{\"delta\":{\"content\":\"hi\"}}]}\n\ndata: [DONE]\n\ndata: [DONE]\n\n";
    let error = openai_chunks(openai_extra).unwrap_err();
    assert!(matches!(error, EventError::ExtraTerminal(_)), "{error}");

    let openai_early = "data: {\"choices\":[{\"delta\":{\"content\":\"hi\"}}]}\n\n";
    let error = openai_chunks(openai_early).unwrap_err();
    assert!(matches!(error, EventError::EarlyClose(_)), "{error}");
}

#[test]
fn temp_store_reopens_and_stays_isolated() {
    let first = TempStore::new();
    let marker = first.write_file("graph/marker.txt", "kept");
    let reopened = first.reopen();
    assert_eq!(reopened.graph_path(), first.graph_path());
    assert!(marker.exists());
    assert_eq!(std::fs::read_to_string(&marker).unwrap(), "kept");

    let second = TempStore::new();
    assert_ne!(first.dir(), second.dir());
    assert!(!second.graph_path().join("marker.txt").exists());
}

#[test]
fn clock_moves_only_on_demand() {
    let clock = TestClock::new();
    let start = clock.now();
    assert_eq!(clock.now(), start);
    clock.advance(ChronoDuration::seconds(30));
    assert_eq!(clock.elapsed_since(start), ChronoDuration::seconds(30));
    assert_eq!(clock.now(), start + ChronoDuration::seconds(30));
}

#[test]
fn faults_are_consumed_once() {
    let faults = Faults::new();
    assert!(!faults.consume(FaultKind::RdfCommit));
    faults.fail_next(FaultKind::RdfCommit);
    assert!(faults.is_armed(FaultKind::RdfCommit));
    assert!(faults.consume(FaultKind::RdfCommit));
    assert!(!faults.consume(FaultKind::RdfCommit));
    assert!(!faults.is_armed(FaultKind::RdfCommit));
    faults.fail_next_times(FaultKind::ModelError, 2);
    assert!(faults.consume(FaultKind::ModelError));
    assert!(faults.consume(FaultKind::ModelError));
    assert!(!faults.consume(FaultKind::ModelError));
    faults.fail_next(FaultKind::CcrOpen);
    faults.reset();
    assert!(!faults.is_armed(FaultKind::CcrOpen));
}

#[test]
fn snapshot_normalizes_ids_times_paths_and_revisions() {
    let raw = "\
id=01ARZ3NDEKTSV4RRFFQ69G5FAV created_at=2026-12-21T10:11:12.123Z
path=/tmp/talk-testkit-abc/graph revision=7 \"revision\": 12
";
    let text = normalize(raw, &["/tmp/talk-testkit-abc"]);
    assert!(text.contains("<ULID>"), "{text}");
    assert!(text.contains("<TIMESTAMP>"), "{text}");
    assert!(text.contains("<TMP>/graph"), "{text}");
    assert!(text.contains("revision=<REVISION>"), "{text}");
    assert!(text.contains("\"revision\": <REVISION>"), "{text}");
    assert!(compare(
        "value revision=1 at /tmp/a",
        "value revision=9 at /tmp/a",
        &["/tmp/a"]
    )
    .is_ok());
    assert!(compare("value a", "value b", &[]).is_err());
}

#[test]
fn real_server_starts_serves_protocols_and_stops() {
    let llm = FakeLlm::with_script(vec![
        Reply::text("fixture ok"),
        Reply::text("openai ok"),
        Reply::text("vchp ok"),
    ]);
    let server = TestServer::start(llm.url());
    assert!(server.base_url().starts_with("http://127.0.0.1:"));

    let health = server.healthz();
    assert_eq!(health["status"], "ok");

    let response = canonical_turn(server.base_url(), &test_ulid(), "Say ok.");
    assert_eq!(response.status, 200, "{}", response.body);
    let events = canonical_events(&response.body).unwrap();
    assert_eq!(events.first().unwrap().name, "turn.started");
    assert_eq!(events.last().unwrap().data["text"], "fixture ok");

    let response = openai_turn(server.base_url(), "Say ok.");
    assert_eq!(response.status, 200, "{}", response.body);
    let chunks = openai_chunks(&response.body).unwrap();
    let text: String = chunks
        .iter()
        .filter_map(|chunk| chunk["choices"][0]["delta"]["content"].as_str())
        .collect();
    assert_eq!(text, "openai ok");

    let response = vchp_turn(
        server.base_url(),
        &test_ulid(),
        &test_ulid(),
        &test_ulid(),
        "Say ok.",
    );
    assert_eq!(response.status, 200, "{}", response.body);
    let events = talk_testkit::events::vchp_events(&response.body).unwrap();
    assert_eq!(events.last().unwrap().name, "response.completed");

    let requests = llm.requests();
    assert!(requests.len() >= 3, "model saw {} requests", requests.len());

    let store = server.stop();
    assert!(store.dir().exists(), "temp store must outlive the server");
    let reopened = store.reopen();
    assert!(reopened.graph_path().exists());
}
