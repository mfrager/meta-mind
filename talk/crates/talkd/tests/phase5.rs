//! Phase 5 hardening tests: restart, upstream and storage faults, and route locks.

mod common;

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use talk_pack::boot;
use talkd::{router, AppState};
use tower::ServiceExt;

use common::{
    parse_native_sse, start_fake, test_config, FakeStep, NativeEvent,
};

async fn request_json(
    app: &axum::Router,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    let body = match body {
        Some(value) => {
            builder = builder.header("content-type", "application/json");
            Body::from(value.to_string())
        }
        None => Body::empty(),
    };
    let response = app
        .clone()
        .oneshot(builder.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let value = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&bytes) }));
    (status, value)
}

async fn get_events(app: &axum::Router, url: &str) -> (StatusCode, Vec<NativeEvent>) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(url)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, parse_native_sse(&bytes))
}

fn event_names(events: &[NativeEvent]) -> Vec<&str> {
    events.iter().map(|event| event.name.as_str()).collect()
}

async fn wait_for_fake_request(fake: &common::FakeServer) {
    for _ in 0..200 {
        if !fake.requests().is_empty() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("fake model never received a request");
}

#[tokio::test]
async fn restart_keeps_name_transcript_and_continues_session() {
    let fake = start_fake(vec![
        FakeStep::ToolCallNamed {
            id: "call-write".into(),
            name: "data".into(),
            arguments: json!({"items": [{"op": "set", "path": "user.name", "value": "Ada"}]})
                .to_string(),
        },
        FakeStep::Text {
            parts: vec!["Saved Ada.".into()],
        },
        FakeStep::Text {
            parts: vec!["Your name is Ada.".into()],
        },
    ])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let booted = boot(test_config(dir.path(), &fake.url)).unwrap();
    let state = Arc::new(AppState::from_booted(booted));
    let app = router(state.clone());

    let (status, created) = request_json(&app, "POST", "/v1/sessions", None).await;
    assert_eq!(status, StatusCode::CREATED);
    let session_id = created["session_id"].as_str().unwrap().to_string();
    let turns_uri = format!("/v1/sessions/{session_id}/turns");
    let (status, started) = request_json(
        &app,
        "POST",
        &turns_uri,
        Some(json!({"message": "My name is Ada. Save it to /user/name.txt."})),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let turn_id = started["turn_id"].as_str().unwrap().to_string();
    let events_url = started["events_url"].as_str().unwrap().to_string();
    let (status, events) = get_events(&app, &events_url).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(events.last().unwrap().name, "turn.completed");
    assert_eq!(state.runtime.identity.read_name().unwrap().as_deref(), Some("Ada"));
    let first_transcript = state
        .runtime
        .history
        .read_transcript_turtle(&session_id)
        .unwrap();
    assert!(first_transcript.contains("Saved Ada."));

    drop(app);
    drop(state);

    let booted_again = boot(test_config(dir.path(), &fake.url)).unwrap();
    let state_again = Arc::new(AppState::from_booted(booted_again));
    assert_eq!(
        state_again.runtime.identity.read_name().unwrap().as_deref(),
        Some("Ada")
    );
    assert_eq!(
        state_again.runtime.history.list_sessions().unwrap(),
        vec![session_id.clone()]
    );
    assert_eq!(
        state_again
            .runtime
            .history
            .read_transcript_turtle(&session_id)
            .unwrap(),
        first_transcript
    );
    let messages = state_again
        .runtime
        .history
        .recent_messages(&session_id, 20)
        .unwrap();
    let roles: Vec<&str> = messages.iter().map(|message| message.role.as_str()).collect();
    assert_eq!(roles, vec!["user", "assistant", "tool", "assistant"]);

    let app_again = router(state_again.clone());
    let (status, error) = request_json(&app_again, "GET", &events_url, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{error}");
    assert_eq!(error["error"]["code"], "not_found");

    let (status, started_again) = request_json(
        &app_again,
        "POST",
        &turns_uri,
        Some(json!({"message": "What is my name?"})),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let next_turn_id = started_again["turn_id"].as_str().unwrap().to_string();
    assert_ne!(next_turn_id, turn_id);
    let (status, next_events) = get_events(
        &app_again,
        started_again["events_url"].as_str().unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(next_events.last().unwrap().name, "turn.completed");
    assert_eq!(next_events.last().unwrap().data["text"], "Your name is Ada.");

    let messages = state_again
        .runtime
        .history
        .recent_messages(&session_id, 20)
        .unwrap();
    assert_eq!(messages.len(), 6);
    let second_transcript = state_again
        .runtime
        .history
        .read_transcript_turtle(&session_id)
        .unwrap();
    assert!(second_transcript.contains("Your name is Ada."));

    let seen = fake.requests();
    assert_eq!(seen.len(), 3);
    let last_prompt = format!("{:?}", seen[2].body["messages"]);
    assert!(last_prompt.contains("My name is Ada."), "{last_prompt}");
    assert!(last_prompt.contains("Saved Ada."), "{last_prompt}");
    assert!(last_prompt.contains("What is my name?"), "{last_prompt}");
    assert_eq!(
        state_again.runtime.history.list_sessions().unwrap(),
        vec![session_id]
    );
    fake.shutdown();
}

#[tokio::test]
async fn restart_drops_running_turns_and_unblocks_session() {
    let fake = start_fake(vec![
        FakeStep::Delayed {
            delay: Duration::from_secs(2),
            text: "Too late.".into(),
        },
        FakeStep::Text {
            parts: vec!["Fresh answer.".into()],
        },
    ])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let booted = boot(test_config(dir.path(), &fake.url)).unwrap();
    let state = Arc::new(AppState::from_booted(booted));
    let app = router(state.clone());

    let (status, created) = request_json(&app, "POST", "/v1/sessions", None).await;
    assert_eq!(status, StatusCode::CREATED);
    let session_id = created["session_id"].as_str().unwrap().to_string();
    let turns_uri = format!("/v1/sessions/{session_id}/turns");
    let (status, started) = request_json(
        &app,
        "POST",
        &turns_uri,
        Some(json!({"message": "Take your time."})),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let events_url = started["events_url"].as_str().unwrap().to_string();
    wait_for_fake_request(&fake).await;

    // Simulate a process restart: drop the old app and boot from the same graph.
    drop(app);
    drop(state);
    let mut booted_again = None;
    for _ in 0..100 {
        match boot(test_config(dir.path(), &fake.url)) {
            Ok(booted) => {
                booted_again = Some(booted);
                break;
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
        }
    }
    let booted_again = booted_again.expect("restart should reopen the graph after cancellation");
    let state_again = Arc::new(AppState::from_booted(booted_again));
    let app_again = router(state_again.clone());

    let (status, error) = request_json(&app_again, "GET", &events_url, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{error}");
    assert_eq!(error["error"]["code"], "not_found");
    let messages = state_again
        .runtime
        .history
        .recent_messages(&session_id, 10)
        .unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].role, "user");
    assert_eq!(messages[0].content, "Take your time.");

    let (status, started_again) = request_json(
        &app_again,
        "POST",
        &turns_uri,
        Some(json!({"message": "Try again."})),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let (status, next_events) = get_events(
        &app_again,
        started_again["events_url"].as_str().unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(next_events.last().unwrap().name, "turn.completed");
    assert_eq!(next_events.last().unwrap().data["text"], "Fresh answer.");
    let messages = state_again
        .runtime
        .history
        .recent_messages(&session_id, 10)
        .unwrap();
    let roles: Vec<&str> = messages.iter().map(|message| message.role.as_str()).collect();
    assert_eq!(roles, vec!["user", "user", "assistant"]);
    let transcript = state_again
        .runtime
        .history
        .read_transcript_turtle(&session_id)
        .unwrap();
    assert!(transcript.contains("Fresh answer."));
    assert!(!transcript.contains("Too late."));
    fake.shutdown();
}

#[tokio::test]
async fn malformed_upstream_stream_fails_turn_and_saves_no_assistant() {
    let fake = start_fake(vec![FakeStep::TextThenMalformed {
        text: "Partial".into(),
    }])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let booted = boot(test_config(dir.path(), &fake.url)).unwrap();
    let state = Arc::new(AppState::from_booted(booted));
    let app = router(state.clone());

    let (_, created) = request_json(&app, "POST", "/v1/sessions", None).await;
    let session_id = created["session_id"].as_str().unwrap().to_string();
    let (status, started) = request_json(
        &app,
        "POST",
        &format!("/v1/sessions/{session_id}/turns"),
        Some(json!({"message": "Hello."})),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let (status, events) = get_events(&app, started["events_url"].as_str().unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(event_names(&events), vec!["turn.started", "text.delta", "turn.failed"]);
    assert_eq!(events.last().unwrap().data["code"], "upstream_error");
    assert!(!events.iter().any(|event| event.name == "turn.completed"));
    let messages = state.runtime.history.recent_messages(&session_id, 10).unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].role, "user");
    let transcript = state
        .runtime
        .history
        .read_transcript_turtle(&session_id)
        .unwrap();
    assert!(!transcript.contains("Partial"), "{transcript}");
    fake.shutdown();
}

#[tokio::test]
async fn slow_upstream_hits_turn_timeout() {
    let fake = start_fake(vec![FakeStep::Delayed {
        delay: Duration::from_millis(3000),
        text: "Too late.".into(),
    }])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let mut config = test_config(dir.path(), &fake.url);
    config.agent.turn_timeout_seconds = 1;
    let booted = boot(config).unwrap();
    let state = Arc::new(AppState::from_booted(booted));
    let app = router(state.clone());

    let (_, created) = request_json(&app, "POST", "/v1/sessions", None).await;
    let session_id = created["session_id"].as_str().unwrap().to_string();
    let (status, started) = request_json(
        &app,
        "POST",
        &format!("/v1/sessions/{session_id}/turns"),
        Some(json!({"message": "Wait forever."})),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let began = Instant::now();
    let (status, events) = get_events(&app, started["events_url"].as_str().unwrap()).await;
    let elapsed = began.elapsed();
    assert_eq!(status, StatusCode::OK);
    assert_eq!(event_names(&events), vec!["turn.started", "turn.failed"]);
    assert_eq!(events.last().unwrap().data["code"], "timeout");
    assert!(elapsed < Duration::from_millis(2200), "timeout took {elapsed:?}");
    let messages = state.runtime.history.recent_messages(&session_id, 10).unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].role, "user");
    fake.shutdown();
}

#[test]
fn graph_path_not_writable_fails_boot() {
    let dir = tempfile::tempdir().unwrap();
    let blocker = dir.path().join("not-a-directory");
    std::fs::write(&blocker, b"file").unwrap();
    let mut config = test_config(dir.path(), "http://127.0.0.1:1");
    config.storage.graph_path = blocker.join("graph");
    let error = match boot(config) {
        Ok(_) => panic!("boot must fail when the graph path is not writable"),
        Err(error) => error,
    };
    assert!(!error.to_string().is_empty());
}

fn read_source(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|error| {
        panic!("cannot read {}: {error}", path.display());
    })
}

fn production_code(source: &str) -> &str {
    source.split("#[cfg(test)]").next().unwrap_or(source)
}

#[test]
fn talkd_routes_do_not_import_llm_shell_or_rdf_directly() {
    let talkd_manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let talkd_src = talkd_manifest.join("src");
    let forbidden = [
        "mm_llm",
        "OpenAiClient",
        "vfs_bashkit",
        "Shell",
        "RdfStore",
        "GraphEngine",
        "mm_graph",
        "GraphBackend",
    ];
    for file in ["lib.rs", "facade.rs", "turns.rs", "main.rs"] {
        let source = read_source(&talkd_src.join(file));
        for token in forbidden {
            assert!(
                !source.contains(token),
                "talkd/src/{file} must not use {token} directly"
            );
        }
    }
    let cargo = read_source(&talkd_manifest.join("Cargo.toml"));
    for dependency in ["mm-llm", "vfs-bashkit", "mm-graph"] {
        assert!(
            !cargo.contains(dependency),
            "talkd must not depend on {dependency} directly"
        );
    }
}

#[test]
fn all_boot_paths_use_the_plugin_manager() {
    let talkd_manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let repo_root = talkd_manifest.join("../../..");
    let talk_pack_src = repo_root.join("talk/crates/talk-pack/src");
    let talkd_src = talkd_manifest.join("src");

    let main_source = read_source(&talkd_src.join("main.rs"));
    assert!(
        main_source.contains("talk_pack::boot("),
        "talkd main must boot through talk_pack::boot"
    );
    assert!(
        main_source.contains("AppState::from_booted("),
        "talkd main must wrap the booted runtime"
    );

    let boot_source = read_source(&talk_pack_src.join("boot.rs"));
    assert!(boot_source.contains("Manager::new()"));
    assert!(boot_source.contains("apply_pack(&mut manager"));
    assert!(boot_source.contains("builder.freeze("));
    assert!(boot_source.contains("CORE_BINDINGS"));

    for (dir, allowed) in [(&talk_pack_src, "boot.rs"), (&talkd_src, "")] {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().and_then(|value| value.to_str()) != Some("rs") {
                continue;
            }
            let name = path.file_name().unwrap().to_str().unwrap();
            if name == allowed {
                continue;
            }
            let source = read_source(&path);
            let code = production_code(&source);
            assert!(
                !code.contains("TalkRuntimeBuilder::new("),
                "{name} must not construct a runtime builder outside boot.rs"
            );
            assert!(
                !code.contains(".freeze("),
                "{name} must not freeze a runtime outside boot.rs"
            );
        }
    }
}
