//! Phase 7: restart checks through the real `talkd` binary and boot recovery.

use std::time::Duration;

use serde_json::json;
use talk_testkit::fake_llm::{FakeLlm, Reply, ScriptedToolCall};
use talk_testkit::http;
use talk_testkit::server::TestServer;

fn tool(name: &str, arguments: serde_json::Value) -> Reply {
    Reply::tool_calls(vec![ScriptedToolCall::new(name, arguments.to_string())])
}

#[test]
fn full_restart_preserves_state() {
    let llm = FakeLlm::with_script(vec![
        tool(
            "data",
            json!({"items": [{"op": "set", "path": "user.name", "value": "Ada"}]}),
        ),
        Reply::text("Saved Ada."),
        tool("bash", json!({"command": "cat /user/name.txt"})),
        Reply::text("Ada is still here."),
    ]);
    let server = TestServer::start(llm.url());
    let base = server.base_url();
    let session_id = http::test_ulid();
    let first = http::post_json(
        base,
        "/v1/chat/completions",
        &[("x-talk-protocol", "1")],
        &json!({
            "protocol_version": "1",
            "request_id": http::test_ulid(),
            "session_id": session_id,
            "stream": true,
            "messages": [{"role": "user", "content": "My name is Ada."}]
        }),
    );
    assert_eq!(first.status, 200, "{}", first.body);
    assert!(first.body.contains("Saved Ada."));

    let store = server.stop();
    // Give the old model script a fresh start after the restart.
    let llm2_url = llm.url();
    let restarted = TestServer::start_with_store(store.reopen(), llm2_url);
    let second = http::post_json(
        restarted.base_url(),
        "/v1/chat/completions",
        &[("x-talk-protocol", "1")],
        &json!({
            "protocol_version": "1",
            "request_id": http::test_ulid(),
            "session_id": session_id,
            "stream": true,
            "message": "What is my name?"
        }),
    );
    assert_eq!(second.status, 200, "{}", second.body);
    assert!(second.body.contains("Ada is still here."));
    let requests = llm.wait_for_requests(4, Duration::from_secs(5));
    assert_eq!(requests.len(), 4, "four model requests across the restart");
    let second_turn_prompt = requests[2].body["messages"].to_string();
    assert!(
        second_turn_prompt.contains("My name is Ada."),
        "{second_turn_prompt}"
    );
    assert!(
        second_turn_prompt.contains("Saved Ada."),
        "{second_turn_prompt}"
    );
    let tool_result = requests[3].body["messages"].to_string();
    assert!(
        tool_result.contains("The user's name is: Ada"),
        "{tool_result}"
    );
    restarted.stop();
}

#[test]
fn data_survives_restart() {
    let llm = FakeLlm::with_script(vec![
        tool(
            "data",
            json!({"items": [{"op": "set", "path": "user.name", "value": "Grace"}]}),
        ),
        Reply::text("Saved Grace."),
        tool("bash", json!({"command": "cat /user/name.txt"})),
        Reply::text("Grace survived."),
    ]);
    let server = TestServer::start(llm.url());
    let first = http::canonical_turn(server.base_url(), &http::test_ulid(), "Save Grace.");
    assert_eq!(first.status, 200, "{}", first.body);
    let store = server.stop();
    let restarted = TestServer::start_with_store(store, llm.url());
    let second = http::canonical_turn(
        restarted.base_url(),
        &http::test_ulid(),
        "Read the saved name.",
    );
    assert_eq!(second.status, 200, "{}", second.body);
    let requests = llm.requests();
    assert!(
        requests
            .last()
            .unwrap()
            .body["messages"]
            .to_string()
            .contains("The user's name is: Grace"),
        "data must survive restart"
    );
    restarted.stop();
}

#[test]
fn schedules_reload_and_running_tasks_become_interrupted() {
    let llm = FakeLlm::with_script(vec![
        tool(
            "data",
            json!({"items": [{"op": "set", "path": "scripts.keep", "value": "echo keep\n"}]}),
        ),
        Reply::text("Script saved."),
        tool(
            "bash",
            json!({"command": "sched add in \"1h\" /scripts/keep.sh"}),
        ),
        Reply::text("Schedule added."),
        tool("bash", json!({"command": "sched list"})),
        Reply::text("Schedule listed."),
    ]);
    let server = TestServer::start(llm.url());
    let base = server.base_url();
    let first = http::canonical_turn(base, &http::test_ulid(), "Save a script.");
    assert_eq!(first.status, 200, "{}", first.body);
    let second = http::canonical_turn(base, &http::test_ulid(), "Add a schedule.");
    assert_eq!(second.status, 200, "{}", second.body);
    let store = server.stop();

    // Create and persist a running task, then reboot to check recovery.
    let config_path = store.config_path();
    let booted = talk_pack::boot(talk_pack::TalkConfig::load(&config_path).unwrap()).unwrap();
    let task = booted
        .task_registry
        .create_full(
            talk_pack::TaskKind::Turn,
            "in-flight",
            None,
            None,
            None,
            None,
            false,
        )
        .unwrap();
    booted.task_registry.start(&task).unwrap();
    drop(booted);
    let rebooted = talk_pack::boot(talk_pack::TalkConfig::load(&config_path).unwrap()).unwrap();
    let recovered = rebooted
        .task_registry
        .get(&task)
        .unwrap()
        .expect("persisted task");
    assert_eq!(recovered.status, talk_pack::TaskStatus::Interrupted);
    drop(rebooted);

    // The schedule reloads and can be listed after the restart.
    let restarted = TestServer::start_with_store(store.reopen(), llm.url());
    let listed = http::canonical_turn(
        restarted.base_url(),
        &http::test_ulid(),
        "List schedules.",
    );
    assert_eq!(listed.status, 200, "{}", listed.body);
    let requests = llm.wait_for_requests(6, Duration::from_secs(5));
    let tool_result = requests
        .last()
        .unwrap()
        .body["messages"]
        .to_string();
    assert!(
        tool_result.contains("/scripts/keep.sh"),
        "schedule must reload: {tool_result}"
    );
    restarted.stop();
}
