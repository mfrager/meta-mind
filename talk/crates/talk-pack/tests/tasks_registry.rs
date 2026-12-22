//! Phase 6 task registry: lifecycle, limits, history, ps/kill.

use std::sync::Arc;

use serde_json::json;
use talk_pack::clock::ManualClock;
use talk_pack::config::TasksConfig;
use talk_pack::runtime::{TaskKind, TaskStatus, TasksManage, ToolsExecute};
use talk_pack::{BashTools, RdfStore, TaskRegistry, VfsFiles};

fn registry_with(clock: Arc<ManualClock>, config: TasksConfig) -> (Arc<RdfStore>, Arc<TaskRegistry>) {
    let rdf = Arc::new(RdfStore::in_memory().unwrap());
    let registry = Arc::new(TaskRegistry::open_with_clock(rdf.clone(), &config, clock).unwrap());
    (rdf, registry)
}

#[test]
fn ps_and_kill() {
    let clock = Arc::new(ManualClock::new(1_000));
    let config = TasksConfig::default();
    let (rdf, tasks) = registry_with(clock.clone(), config);

    let protected = tasks
        .create_protected(TaskKind::Turn, "scheduler runtime", None)
        .unwrap();
    tasks.start(&protected).unwrap();
    let parent = tasks
        .create_full(
            TaskKind::Turn,
            "turn",
            Some("session-1"),
            None,
            None,
            None,
            false,
        )
        .unwrap();
    let child = tasks
        .create_full(
            TaskKind::Shell,
            "/scripts/review.sh",
            Some("session-1"),
            Some(&parent),
            None,
            None,
            false,
        )
        .unwrap();
    tasks.start(&parent).unwrap();
    tasks.start(&child).unwrap();
    clock.advance(18);

    let tasks_face: Arc<dyn TasksManage> = tasks.clone();
    let files = Arc::new(
        VfsFiles::new(rdf.clone(), rdf.clone())
            .unwrap()
            .with_tasks(tasks_face.clone()),
    );
    let bash = BashTools::new(files, 8192).with_tasks(tasks_face);

    let listed = tasks.ps_report("", Some("session-1")).unwrap();
    assert!(listed.contains(parent.as_str()), "{}", listed);
    assert!(listed.contains(child.as_str()), "{}", listed);
    assert!(listed.contains("running"), "{}", listed);
    assert!(!listed.contains(protected.as_str()), "{}", listed);

    let listed_bash = bash.execute(
        "bash",
        &json!({"command": "ps"}).to_string(),
        None,
    );
    assert!(listed_bash.ok, "{}", listed_bash.error);
    assert!(listed_bash.stdout.contains(parent.as_str()), "{}", listed_bash.stdout);

    let all = bash
        .execute("bash", &json!({"command": "ps -a -f"}).to_string(), None);
    assert!(all.ok, "{}", all.error);
    assert!(all.stdout.contains("ID: "), "{}", all.stdout);
    assert!(all.stdout.contains(protected.as_str()), "{}", all.stdout);
    assert!(all.stdout.contains("CANCELABLE: no"), "{}", all.stdout);

    let detail = bash
        .execute(
            "bash",
            &json!({"command": format!("ps -p {}", parent)}).to_string(),
            None,
        );
    assert!(detail.ok, "{}", detail.error);
    assert!(detail.stdout.contains("STATE: running"), "{}", detail.stdout);

    // Protected tasks reject kill; unknown tasks fail; terminal tasks no-op.
    let rejected = bash
        .execute(
            "bash",
            &json!({"command": format!("kill {}", protected)}).to_string(),
            None,
        );
    assert!(!rejected.ok);
    assert!(rejected.error.contains("protected"), "{}", rejected.error);
    assert_eq!(
        tasks.get(&protected).unwrap().unwrap().status,
        TaskStatus::Running
    );

    let unknown = bash.execute(
        "bash",
        &json!({"command": "kill Tmissing"}).to_string(),
        None,
    );
    assert!(!unknown.ok);
    assert!(unknown.error.contains("not found"), "{}", unknown.error);

    // Killing the parent cancels the child task too.
    let killed = bash
        .execute(
            "bash",
            &json!({"command": format!("kill {} --reason \"no longer needed\"", parent)}).to_string(),
            None,
        );
    assert!(killed.ok, "{}", killed.error);
    let parent_summary = tasks.get(&parent).unwrap().unwrap();
    let child_summary = tasks.get(&child).unwrap().unwrap();
    assert_eq!(parent_summary.status, TaskStatus::Cancelled);
    assert_eq!(child_summary.status, TaskStatus::Cancelled);
    assert_eq!(parent_summary.cancel_reason.as_deref(), Some("no longer needed"));
    assert!(tasks.is_cancelled(&parent));
    assert!(tasks.is_cancelled(&child));

    // Late output after cancellation is discarded.
    tasks.complete(&child, "late output").unwrap();
    let child_summary = tasks.get(&child).unwrap().unwrap();
    assert_eq!(child_summary.status, TaskStatus::Cancelled);
    assert!(child_summary.result.is_none());

    let again = bash
        .execute(
            "bash",
            &json!({"command": format!("kill {}", parent)}).to_string(),
            None,
        );
    assert!(again.ok, "{}", again.error);
    assert!(again.stdout.contains("nothing changed"), "{}", again.stdout);

    // Process views are read-only and safe.
    let stats = tasks.process_view("stats").unwrap();
    assert!(stats.contains("total:"), "{stats}");
    let _ = files;
}

#[test]
fn task_registry_limits_and_history() {
    let clock = Arc::new(ManualClock::new(10_000));
    let config = TasksConfig {
        max_active_tasks: 2,
        history_max_entries: 2,
        history_retention_seconds: 100,
        ..TasksConfig::default()
    };
    let (_rdf, tasks) = registry_with(clock.clone(), config);

    let first = tasks
        .create_full(TaskKind::Request, "one", Some("s"), None, None, None, false)
        .unwrap();
    let second = tasks
        .create_full(TaskKind::Request, "two", Some("s"), None, None, None, false)
        .unwrap();
    let error = tasks
        .create_full(TaskKind::Request, "three", Some("s"), None, None, None, false)
        .unwrap_err();
    assert!(error.to_string().contains("limit"), "{error}");
    tasks.start(&first).unwrap();
    tasks.complete(&first, "ok").unwrap();
    let third = tasks
        .create_full(TaskKind::Request, "three", Some("s"), None, None, None, false)
        .unwrap();
    assert!(tasks.list_tasks("completed").unwrap().iter().any(|task| task.id == first));

    // Count trimming keeps at most two terminal records.
    tasks.start(&second).unwrap();
    tasks.complete(&second, "ok").unwrap();
    clock.advance(10);
    tasks.start(&third).unwrap();
    tasks.complete(&third, "ok").unwrap();
    let terminal: Vec<_> = tasks
        .all_records()
        .unwrap()
        .into_iter()
        .filter(|task| task.status.is_terminal())
        .collect();
    assert!(terminal.len() <= 2, "{terminal:?}");
    assert!(terminal.iter().any(|task| task.id == third));

    // Age trimming removes old terminal records.
    clock.advance(1_000);
    let later = tasks
        .create_full(TaskKind::Shell, "later", Some("s"), None, None, None, false)
        .unwrap();
    let records = tasks.all_records().unwrap();
    assert!(records.iter().all(|task| task.id == later || task.id == second || task.id == third));
    assert!(!records.iter().any(|task| task.id == first));
}
