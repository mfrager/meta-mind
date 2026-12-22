//! Phase 6 frame links to delegated tasks.

use std::sync::Arc;

use serde_json::json;
use talk_pack::clock::ManualClock;
use talk_pack::config::{FramesConfig, TasksConfig};
use talk_pack::runtime::{ConversationHistory, FramesManage, TaskKind, TaskStatus, TasksManage};
use talk_pack::{FrameService, FrameStatus, RdfStore, TaskRegistry};

#[test]
fn frame_links_task() {
    let rdf = Arc::new(RdfStore::in_memory().unwrap());
    let tasks = Arc::new(
        TaskRegistry::open_with_clock(
            rdf.clone(),
            &TasksConfig::default(),
            Arc::new(ManualClock::new(1_000)),
        )
        .unwrap(),
    );
    let frames = FrameService::open(rdf.clone(), &FramesConfig::default())
        .unwrap()
        .with_tasks(tasks.clone());
    let session = rdf.create_session().unwrap();

    frames
        .apply_update(
            &session,
            &json!({
                "mode": "new_frame",
                "goal": "Prepare the weekly review",
                "next": "delegate"
            })
            .to_string(),
        )
        .unwrap();
    let active = frames.active_frame_model(&session).unwrap().unwrap();
    assert_eq!(active.status, FrameStatus::Executing);
    assert_eq!(active.task_ids.len(), 1);
    let task_id = active.task_ids[0].clone();
    let task = tasks
        .get_task(&talk_pack::TaskId::new(task_id.clone()))
        .unwrap()
        .expect("delegated task exists");
    assert_eq!(task.kind, TaskKind::Request);
    assert_eq!(task.session_id.as_deref(), Some(session.as_str()));
    assert_eq!(task.status, TaskStatus::Queued);

    // Completing the task makes its result visible on the frame and returns
    // the frame to active work.
    tasks.start_task(&talk_pack::TaskId::new(task_id.clone())).unwrap();
    tasks
        .complete_task(&talk_pack::TaskId::new(task_id.clone()), "Review prepared")
        .unwrap();
    let active = frames.active_frame_model(&session).unwrap().unwrap();
    assert_eq!(active.status, FrameStatus::Active);
    assert_eq!(active.result.as_deref(), Some("Review prepared"));
    assert!(active.safe_text().contains("Review prepared"), "{}", active.safe_text());

    // A failed delegated task records the failure text on the frame without
    // cancelling or completing the frame.
    frames
        .apply_update(
            &session,
            &json!({
                "mode": "continue_frame",
                "known": ["review_ready=true"],
                "next": "delegate"
            })
            .to_string(),
        )
        .unwrap();
    let active = frames.active_frame_model(&session).unwrap().unwrap();
    assert_eq!(active.task_ids.len(), 2);
    let failed_id = active.task_ids[1].clone();
    tasks.start_task(&talk_pack::TaskId::new(failed_id.clone())).unwrap();
    tasks
        .fail_task(
            &talk_pack::TaskId::new(failed_id.clone()),
            "request_failed",
            "model timed out",
        )
        .unwrap();
    let active = frames.active_frame_model(&session).unwrap().unwrap();
    assert_eq!(active.status, FrameStatus::Active);
    assert_eq!(active.result.as_deref(), Some("model timed out"));

    // Result and task links persist in the frame store.
    drop(frames);
    let reopened = FrameService::open(rdf.clone(), &FramesConfig::default())
        .unwrap()
        .with_tasks(tasks.clone());
    let active = reopened.active_frame_model(&session).unwrap().unwrap();
    assert_eq!(active.task_ids.len(), 2);
    assert_eq!(active.result.as_deref(), Some("model timed out"));
}
