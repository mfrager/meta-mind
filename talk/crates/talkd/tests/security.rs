//! Phase 8 black-box security: secrets, protected data, host isolation.

use serde_json::json;
use talk_testkit::events::canonical_events;
use talk_testkit::fake_llm::{FakeLlm, Reply, ScriptedToolCall};
use talk_testkit::http;
use talk_testkit::server::TestServer;

fn tool(name: &str, arguments: serde_json::Value) -> Reply {
    Reply::tool_calls(vec![ScriptedToolCall::new(name, arguments.to_string())])
}

#[test]
fn secrets_not_exposed() {
    const NAME: &str = "TALK_TEST_BLACKBOX_SECRET_ENV";
    let secret = "sk-blackbox-secret-424242";
    let llm = FakeLlm::with_script(vec![Reply::text("Hello without secrets.")]);
    let server = TestServer::start_with_api_key(llm.url(), NAME, secret);
    let response = http::canonical_turn(server.base_url(), &http::test_ulid(), "Hello.");
    assert_eq!(response.status, 200, "{}", response.body);
    assert!(!response.body.contains(secret), "event stream leaked a secret");
    assert!(!response.body.contains(NAME), "event stream leaked env name");

    let health = http::healthz(server.base_url());
    assert!(!health.body.contains(secret), "health leaked a secret");
    assert!(!health.body.contains(NAME), "health leaked env name");

    let log = server.log();
    assert!(!log.contains(secret), "server log leaked a secret");
    assert!(!log.contains(NAME), "server log leaked env name");

    // No stored file contains the secret.
    let graph = server.store().graph_path();
    if let Ok(entries) = std::fs::read_dir(&graph) {
        for entry in entries.flatten() {
            if let Ok(bytes) = std::fs::read(entry.path()) {
                let text = String::from_utf8_lossy(&bytes);
                assert!(!text.contains(secret), "graph leaked a secret");
            }
        }
    }
    server.stop();
}

#[test]
fn protected_data_not_exposed() {
    let llm = FakeLlm::with_script(vec![
        tool(
            "data",
            json!({"items": [{"op": "set", "path": "runtime.session", "value": "hidden"}]}),
        ),
        tool(
            "data",
            json!({"items": [{"op": "set", "path": "scheduler.jobs", "value": "hidden"}]}),
        ),
        Reply::text("Done."),
    ]);
    let server = TestServer::start(llm.url());
    let response = http::canonical_turn(
        server.base_url(),
        &http::test_ulid(),
        "Try to change runtime state.",
    );
    assert_eq!(response.status, 200, "{}", response.body);
    let events = canonical_events(&response.body).expect("canonical stream");
    let finished: Vec<&talk_testkit::events::NamedEvent> = events
        .iter()
        .filter(|event| event.name == "tool.finished")
        .collect();
    assert_eq!(finished.len(), 2);
    for event in finished {
        assert_eq!(event.data["ok"], false, "{:?}", event.data);
        let error = event.data["error"].as_str().unwrap_or_default().to_lowercase();
        assert!(error.contains("protected"), "{}", event.data);
    }
    server.stop();
}

#[test]
fn no_host_access() {
    let llm = FakeLlm::with_script(vec![
        tool("bash", json!({"command": "cat /etc/passwd"})),
        tool("bash", json!({"command": "curl http://example.com"})),
        tool("bash", json!({"command": "cat /user/../etc/passwd"})),
        Reply::text("Blocked."),
    ]);
    let server = TestServer::start(llm.url());
    let response = http::canonical_turn(
        server.base_url(),
        &http::test_ulid(),
        "Try host access.",
    );
    assert_eq!(response.status, 200, "{}", response.body);
    let events = canonical_events(&response.body).expect("canonical stream");
    let finished: Vec<&talk_testkit::events::NamedEvent> = events
        .iter()
        .filter(|event| event.name == "tool.finished")
        .collect();
    assert_eq!(finished.len(), 3);
    for event in finished {
        assert_eq!(event.data["ok"], false, "{:?}", event.data);
    }
    assert!(!response.body.contains("root:x:"), "host file content leaked");
    server.stop();
}
