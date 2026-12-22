//! Phase 6 parent cancellation propagation and late-output discard.

use std::sync::Arc;

use talk_pack::clock::ManualClock;
use talk_pack::config::TasksConfig;
use talk_pack::runtime::{TaskKind, TaskStatus};
use talk_pack::{RdfStore, TaskRegistry};

#[test]
fn parent_cancel_reaches_children() {
    let clock = Arc::new(ManualClock::new(500));
    let rdf = Arc::new(RdfStore::in_memory().unwrap());
    let tasks = TaskRegistry::open_with_clock(rdf, &TasksConfig::default(), clock).unwrap();

    let parent = tasks
        .create_full(
            TaskKind::Turn,
            "turn",
            Some("session-a"),
            None,
            None,
            None,
            false,
        )
        .unwrap();
    let request = tasks
        .create_full(
            TaskKind::Request,
            "delegated request",
            Some("session-a"),
            Some(&parent),
            None,
            None,
            false,
        )
        .unwrap();
    let shell = tasks
        .create_full(
            TaskKind::Shell,
            "/scripts/job.sh",
            Some("session-a"),
            Some(&request),
            None,
            None,
            false,
        )
        .unwrap();
    let sibling = tasks
        .create_full(
            TaskKind::Request,
            "other request",
            Some("session-b"),
            None,
            None,
            None,
            false,
        )
        .unwrap();
    for id in [&parent, &request, &shell, &sibling] {
        tasks.start(id).unwrap();
    }
    let request_token = tasks.token(&request).unwrap();
    let shell_token = tasks.token(&shell).unwrap();

    tasks.cancel_with_reason(&parent, None).unwrap();

    assert_eq!(tasks.get(&parent).unwrap().unwrap().status, TaskStatus::Cancelled);
    assert_eq!(tasks.get(&request).unwrap().unwrap().status, TaskStatus::Cancelled);
    assert_eq!(tasks.get(&shell).unwrap().unwrap().status, TaskStatus::Cancelled);
    assert_eq!(tasks.get(&sibling).unwrap().unwrap().status, TaskStatus::Running);
    assert!(request_token.is_cancelled());
    assert!(shell_token.is_cancelled());
    assert!(tasks.is_cancelled(&request));
    assert!(tasks.is_cancelled(&shell));

    // Late output from cancelled children is discarded.
    tasks.complete(&request, "late request output").unwrap();
    tasks.fail(&shell, "script_failed", "killed").unwrap();
    let request_summary = tasks.get(&request).unwrap().unwrap();
    let shell_summary = tasks.get(&shell).unwrap().unwrap();
    assert_eq!(request_summary.status, TaskStatus::Cancelled);
    assert_eq!(shell_summary.status, TaskStatus::Cancelled);
    assert!(request_summary.result.is_none());
    assert!(shell_summary.error.is_none());

    // Cancel-all skips protected runtime tasks.
    let protected = tasks
        .create_protected(TaskKind::Turn, "scheduler", None)
        .unwrap();
    tasks.start(&protected).unwrap();
    tasks.cancel_all("shutdown").unwrap();
    assert_eq!(tasks.get(&sibling).unwrap().unwrap().status, TaskStatus::Cancelled);
    assert_eq!(tasks.get(&protected).unwrap().unwrap().status, TaskStatus::Running);
}
