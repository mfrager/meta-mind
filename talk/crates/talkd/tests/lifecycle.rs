//! Phase 7: server shutdown stops the scheduler and cancels active work.

mod common;

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::json;
use tower::ServiceExt;

#[tokio::test]
async fn shutdown_cancels_active_work() {
    let fake = common::start_fake(vec![common::FakeStep::Delayed {
        delay: Duration::from_secs(5),
        text: "Too late.".into(),
    }])
    .await;
    let (_dir, state) = common::test_state(&fake.url);
    state.runtime.data.apply(&[talk_pack::DataBatchItem::Set {
        key: "scripts.keep".into(),
        value: "echo keep\n".into(),
    }]).unwrap();
    let added = state
        .runtime
        .schedules
        .execute_command("add in \"1h\" /scripts/keep.sh")
        .unwrap();
    assert!(added.starts_with("added S"), "{added}");
    state
        .start_scheduler(Duration::from_millis(10))
        .expect("scheduler driver starts");
    assert!(!state.scheduler_stopped());

    let app = talkd::router(state.clone());
    let task = tokio::spawn(async move {
        app.oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/chat/completions")
                .header("content-type", "application/json")
                .header("x-talk-protocol", "1")
                .body(Body::from(
                    json!({
                        "protocol_version": "1",
                        "request_id": talk_testkit::http::test_ulid(),
                        "stream": true,
                        "messages": [{"role": "user", "content": "Wait."}]
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
    });
    tokio::time::sleep(Duration::from_millis(150)).await;
    state.shutdown("test shutdown");
    assert!(state.scheduler_stopped());

    let response = tokio::time::timeout(Duration::from_secs(3), task)
        .await
        .expect("turn ends on shutdown")
        .expect("task join")
        .expect("response");
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let events = common::parse_native_sse(&bytes);
    let terminal = events.last().expect("terminal event");
    assert!(
        terminal.name == "turn.cancelled" || terminal.name == "turn.failed",
        "{}",
        terminal.name
    );

    let records = state.task_registry.all_records().unwrap();
    assert!(
        records.iter().all(|record| !record.status.is_active()),
        "no task may stay active after shutdown: {records:?}"
    );
    let schedules = state.runtime.schedules.list_schedules().unwrap();
    assert!(!schedules.is_empty(), "persisted schedules stay after stop");
    let _ = Arc::clone(&state);
    fake.shutdown();
}
