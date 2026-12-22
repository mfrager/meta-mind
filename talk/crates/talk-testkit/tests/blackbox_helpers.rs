//! Phase 7 helpers: real server, scripted model, SSE, and restart.

use talk_testkit::events::canonical_events;
use talk_testkit::fake_llm::{FakeLlm, Reply};
use talk_testkit::http;
use talk_testkit::server::TestServer;

#[test]
fn blackbox_helpers_handle_sse_and_restart() {
    let llm = FakeLlm::with_script(vec![Reply::text("Hello from the real server.")]);
    let server = TestServer::start(llm.url());
    let response = http::canonical_turn(server.base_url(), &http::test_ulid(), "Hello.");
    assert_eq!(response.status, 200, "{}", response.body);
    let events = canonical_events(&response.body).expect("valid canonical SSE");
    assert_eq!(events.last().unwrap().name, "turn.completed");
    let store = server.stop();
    let restarted = TestServer::start_with_store(store, llm.url());
    assert_eq!(restarted.healthz()["status"], "ok");
    restarted.stop();
}
