//! Phase 8 restart matrix across live states.

use std::path::Path;
use std::time::Duration;

use serde_json::json;
use talk_pack::config::ContextConfig;
use talk_pack::runtime::DataBatchItem;
use talk_pack::{TalkConfig, TaskKind, TaskStatus};
use talk_testkit::fake_llm::{FakeLlm, Reply};
use talk_testkit::http;
use talk_testkit::server::TestServer;
use talk_testkit::store::TempStore;

fn base_config(store: &TempStore) -> TalkConfig {
    let raw = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../config/talk.toml"),
    )
    .unwrap();
    let mut config: TalkConfig = toml::from_str(&raw).unwrap();
    config.storage.graph_path = store.graph_path();
    config.context.ccr_path = store.ccr_path();
    config.prompt.path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../talk/prompts/system.md");
    config.llm.openai.cache_ip = false;
    config.context = ContextConfig {
        enabled: true,
        window_tokens: 1000,
        output_reserve: 100,
        safety_margin: 0.0,
        compact_at: 50,
        compact_target: 30,
        hard_limit: 90,
        recent_turns: 1,
        reversible: true,
        ccr_path: store.ccr_path(),
        ..ContextConfig::default()
    };
    config
}

#[test]
fn restart_after_clean_stop() {
    let llm = FakeLlm::with_script(vec![Reply::text("Before restart.")]);
    let server = TestServer::start(llm.url());
    let first = http::canonical_turn(server.base_url(), &http::test_ulid(), "Hello.");
    assert_eq!(first.status, 200, "{}", first.body);
    let store = server.stop();
    llm.push(Reply::text("After restart."));
    let restarted = TestServer::start_with_store(store, llm.url());
    assert_eq!(restarted.healthz()["status"], "ok");
    let second = http::canonical_turn(restarted.base_url(), &http::test_ulid(), "Again.");
    assert_eq!(second.status, 200, "{}", second.body);
    assert!(second.body.contains("After restart."));
    restarted.stop();
}

#[test]
fn restart_after_active_turn() {
    let llm = FakeLlm::with_script(vec![
        Reply::delayed(3000, Reply::text("Slow answer.")),
        Reply::text("After restart."),
    ]);
    let server = TestServer::start(llm.url());
    let base = server.base_url();
    let created = http::post_json(base, "/v1/sessions", &[], &json!({}));
    assert_eq!(created.status, 201, "{}", created.body);
    let session_id = created.json()["session_id"].as_str().unwrap().to_string();
    let started = http::post_json(
        base,
        &format!("/v1/sessions/{session_id}/turns"),
        &[],
        &json!({"message": "Slow turn."}),
    );
    assert_eq!(started.status, 202, "{}", started.body);
    std::thread::sleep(Duration::from_millis(100));
    let store = server.stop();

    let restarted = TestServer::start_with_store(store, llm.url());
    let base = restarted.base_url();
    let created = http::post_json(base, "/v1/sessions", &[], &json!({}));
    assert_eq!(created.status, 201, "{}", created.body);
    let session_id = created.json()["session_id"].as_str().unwrap().to_string();
    let reply = http::post_json(
        base,
        "/v1/chat/completions",
        &[("x-talk-protocol", "1")],
        &json!({
            "protocol_version": "1",
            "request_id": http::test_ulid(),
            "session_id": session_id,
            "message": "New turn after restart.",
            "stream": true
        }),
    );
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert!(reply.body.contains("After restart."));
    assert!(reply.body.contains("turn.completed"));
    restarted.stop();
}

#[test]
fn restart_interrupts_running_request_and_shell_tasks_and_schedules() {
    let llm = FakeLlm::start();
    let server = TestServer::start(llm.url());
    let store = server.stop();
    let config = base_config(&store);
    let booted = talk_pack::boot(config.clone()).unwrap();
    booted
        .runtime
        .data
        .apply(&[DataBatchItem::Set {
            key: "scripts.keep".into(),
            value: "echo keep\n".into(),
        }])
        .unwrap();
    let request = booted
        .task_registry
        .create_full(TaskKind::Request, "request", Some("s"), None, None, None, false)
        .unwrap();
    booted.task_registry.start(&request).unwrap();
    let shell = booted
        .task_registry
        .create_full(TaskKind::Shell, "shell", Some("s"), None, None, None, false)
        .unwrap();
    booted.task_registry.start(&shell).unwrap();
    booted
        .runtime
        .schedules
        .execute_command("add in \"1h\" /scripts/keep.sh")
        .unwrap();
    drop(booted);

    let rebooted = talk_pack::boot(config).unwrap();
    for id in [&request, &shell] {
        let task = rebooted.task_registry.get(id).unwrap().unwrap();
        assert_eq!(task.status, TaskStatus::Interrupted, "{task:?}");
    }
    let schedules = rebooted.runtime.schedules.list_schedules().unwrap();
    assert_eq!(schedules.len(), 1, "schedule definition survives restart");
}

#[tokio::test]
async fn restart_with_context_folds_preserves_recall() {
    let store = TempStore::new();
    let config = base_config(&store);
    let booted = talk_pack::boot(config.clone()).unwrap();
    let session = booted.runtime.history.create_session().unwrap();
    for index in 0..12 {
        let role = if index % 2 == 0 { "user" } else { "assistant" };
        let content = format!("folded message {index:02} {}", "original text ".repeat(14));
        booted
            .runtime
            .context
            .push_message(&session, role, &content, None, None)
            .await
            .unwrap();
    }
    booted.runtime.context.compact(&session).await.unwrap();
    let folds = booted.runtime.context.fold_ids().unwrap();
    assert!(!folds.is_empty(), "compaction must create a fold");
    let first = folds[0].clone();
    drop(booted);

    let rebooted = talk_pack::boot(config).unwrap();
    let folds = rebooted.runtime.context.fold_ids().unwrap();
    assert!(folds.iter().any(|id| id == &first));
    let original = rebooted.runtime.context.recall_fold(&first).await.unwrap();
    assert!(
        original.contains("folded message") || original.contains("original text"),
        "{original}"
    );
}

#[test]
fn restart_after_data_write_failure_fails_clearly() {
    let dir = tempfile::tempdir().unwrap();
    let blocker = dir.path().join("not-a-directory");
    std::fs::write(&blocker, b"file").unwrap();
    let store = TempStore::new();
    let mut config = base_config(&store);
    config.storage.graph_path = blocker.join("graph");
    let error = match talk_pack::boot(config) {
        Ok(_) => panic!("boot must fail when the graph path is not writable"),
        Err(error) => error,
    };
    assert!(!error.to_string().is_empty());
}
