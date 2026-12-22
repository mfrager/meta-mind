//! Phase 8 limits: every configured hard limit fails closed.

mod common;

use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use talk_pack::clock::ManualClock;
use talk_pack::config::{FramesConfig, SchedulerConfig, TasksConfig};
use talk_pack::runtime::{DataBatchItem, DataStore, EnvironmentFiles, ToolsExecute};
use talk_pack::scheduler::{ScheduleKind, SchedulerService};
use talk_pack::tasks::ShellRunner;
use talk_pack::{
    BashTools, DataService, DataSettings, FrameService, FramesManage, RdfStore, TaskKind,
    TaskRegistry, VfsFiles,
};

fn limits_config() -> TalkConfigString {
    TalkConfigString(
        std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../config/talk.toml"),
        )
        .unwrap(),
    )
}

struct TalkConfigString(String);

impl TalkConfigString {
    fn with(&self, key: &str, value: &str) -> String {
        let prefix = format!("{key} =");
        let mut found = false;
        let mut out = Vec::new();
        for line in self.0.lines() {
            if line.trim_start().starts_with(&prefix) {
                found = true;
                out.push(format!("{key} = {value}"));
            } else {
                out.push(line.to_string());
            }
        }
        assert!(found, "config has key {key}");
        out.join("\n") + "\n"
    }
}

#[test]
fn config_hard_caps_are_enforced() {
    let base = limits_config();
    for (key, value) in [
        ("max_items", "1025"),
        ("max_value_bytes", "1048577"),
        ("max_batch_bytes", "4194305"),
        ("max_suspended", "33"),
        ("max_known", "1025"),
        ("max_missing", "1025"),
        ("max_plan", "129"),
        ("max_update_bytes", "16385"),
        ("max_depth", "9"),
        ("max_steps", "0"),
        ("max_tool_calls", "0"),
        ("max_tool_result_chars", "0"),
        ("max_active_tasks", "0"),
        ("max_schedules", "0"),
        ("shell_timeout_seconds", "0"),
        ("history_max_entries", "0"),
        ("window_tokens", "0"),
        ("output_reserve", "0"),
    ] {
        let raw = base.with(key, value);
        assert!(
            talk_pack::TalkConfig::parse(&raw).is_err(),
            "{key} = {value} must be rejected"
        );
    }
}

#[test]
fn data_limits_fail_closed() {
    let settings = DataSettings {
        max_items: 1,
        max_value_bytes: 5,
        max_batch_bytes: 8,
        ..DataSettings::default()
    };
    let (_rdf, service) = common::open_settings(settings, Some(common::PROMPT));

    // Value byte limit.
    let too_big = common::set(&service, "user.name", "123456");
    assert!(!too_big.ok, "{too_big:?}");
    assert!(common::value(&service, "user.name").is_none());
    assert!(common::set(&service, "user.name", "Ada").ok);

    // Item count limit per batch.
    let second = service
        .apply(&[
            DataBatchItem::Set {
                key: "projects.language".into(),
                value: "Rust".into(),
            },
            DataBatchItem::Set {
                key: "goals.one".into(),
                value: "x".into(),
            },
        ])
        .unwrap();
    assert!(!second.ok, "{second:?}");
    assert!(common::value(&service, "projects.language").is_none());

    // Batch byte limit commits nothing.
    let (_rdf2, service2) = common::open_settings(
        DataSettings {
            max_items: 10,
            max_value_bytes: 10,
            max_batch_bytes: 8,
            ..DataSettings::default()
        },
        Some(common::PROMPT),
    );
    let batch = service2
        .apply(&[
            DataBatchItem::Set {
                key: "user.name".into(),
                value: "12345".into(),
            },
            DataBatchItem::Set {
                key: "projects.language".into(),
                value: "12345".into(),
            },
        ])
        .unwrap();
    assert!(!batch.ok, "{batch:?}");
    assert!(common::value(&service2, "user.name").is_none());
    assert!(common::value(&service2, "projects.language").is_none());

    // Path byte length and segment depth limits.
    assert!(
        !common::set(&service2, &format!("user.{}", "a".repeat(252)), "x").ok
    );
    let deep = (0..9).map(|index| format!("k{index}")).collect::<Vec<_>>();
    assert!(!common::set(&service2, &deep.join("."), "x").ok);
    // Protected root is rejected before any write.
    let protected = common::set(&service2, "runtime.anything", "x");
    assert!(!protected.ok);
    assert!(!common::set(&service2, "scheduler.jobs", "x").ok);
}

#[test]
fn bash_and_script_limits_fail_closed() {
    let (rdf, service) = common::open_raw(Some(common::PROMPT));
    let service = Arc::new(service);
    assert!(common::set(&service, "projects.notes", &"line\n".repeat(100)).ok);
    let files: Arc<dyn EnvironmentFiles> =
        Arc::new(VfsFiles::with_data(rdf.clone(), rdf.clone(), service.clone()).unwrap());
    let tools = BashTools::new(files.clone(), 32);

    let too_long = format!("cat /{}", "a".repeat(512));
    let result = tools.execute("bash", &json!({"command": too_long}).to_string(), None);
    assert!(!result.ok);
    assert!(result.error.contains("too long"), "{}", result.error);

    let output = tools.execute(
        "bash",
        &json!({"command": "cat /projects/notes"}).to_string(),
        None,
    );
    assert!(output.ok, "{}", output.error);
    assert!(
        output.stdout.len() <= 32 + 32 && output.stdout.contains("[output truncated]"),
        "output cap failed: {:?}",
        output.stdout
    );

    // Script output and runtime limits use the same caps.
    let tasks = Arc::new(
        TaskRegistry::open_with_clock(
            rdf.clone(),
            &TasksConfig::default(),
            Arc::new(ManualClock::new(100)),
        )
        .unwrap(),
    );
    let bash = Arc::new(BashTools::new(files.clone(), 4096));
    let runner = ShellRunner::new(files, bash, tasks.clone(), 16, Duration::from_secs(0));
    let script = runner.run_script("/scripts/notes.sh", None, None).unwrap();
    let summary = tasks.get(&script).unwrap().unwrap();
    assert_eq!(talk_pack::TaskStatus::Failed, summary.status);
    assert_eq!(summary.error_code.as_deref(), Some("script_invalid"));
}

#[test]
fn frame_limits_fail_closed() {
    let rdf = Arc::new(RdfStore::in_memory().unwrap());
    let config = FramesConfig {
        max_goal_chars: 10,
        max_update_bytes: 256,
        max_plan: 2,
        max_suspended: 1,
        ..FramesConfig::default()
    };
    let service = FrameService::open(rdf, &config).unwrap();

    let toolarge = json!({
        "mode": "new_frame",
        "goal": "This goal is far longer than ten characters",
        "next": "ask:x"
    })
    .to_string();
    assert!(service.apply_update("s1", &toolarge).is_err());
    assert!(service.active_frame_model("s1").unwrap().is_none());

    let long_update = json!({
        "mode": "new_frame",
        "goal": "Trip",
        "known": ["x".repeat(300)]
    })
    .to_string();
    assert!(service.apply_update("s1", &long_update).is_err());

    let too_many_plan = json!({
        "mode": "new_frame",
        "goal": "Trip",
        "plan": ["one", "two", "three"]
    })
    .to_string();
    assert!(service.apply_update("s1", &too_many_plan).is_err());

    // At most max_suspended frames are kept.
    let first = json!({"mode": "new_frame", "goal": "A", "status": "waiting"}).to_string();
    assert!(service.apply_update("s1", &first).is_ok());
    let second = json!({"mode": "interrupt_frame", "goal": "B", "status": "waiting"}).to_string();
    assert!(service.apply_update("s1", &second).is_ok());
    let third = json!({"mode": "interrupt_frame", "goal": "C", "status": "waiting"}).to_string();
    assert!(service.apply_update("s1", &third).is_err());
}

#[test]
fn task_and_schedule_limits_fail_closed() {
    let clock = Arc::new(ManualClock::new(1_700_000_000));
    let rdf = Arc::new(RdfStore::in_memory().unwrap());
    let data = Arc::new(
        DataService::open(rdf.clone(), DataSettings::default(), Some(common::PROMPT)).unwrap(),
    );
    assert!(common::set(&data, "scripts.keep", "echo keep\n").ok);
    let files: Arc<dyn EnvironmentFiles> =
        Arc::new(VfsFiles::with_data(rdf.clone(), rdf.clone(), data.clone()).unwrap());
    let tasks_config = TasksConfig {
        max_active_tasks: 1,
        max_schedules: 1,
        ..TasksConfig::default()
    };
    let tasks = Arc::new(
        TaskRegistry::open_with_clock(rdf.clone(), &tasks_config, clock.clone()).unwrap(),
    );
    let first = tasks
        .create_full(TaskKind::Request, "one", Some("s"), None, None, None, false)
        .unwrap();
    let second = tasks
        .create_full(TaskKind::Request, "two", Some("s"), None, None, None, false);
    assert!(second.is_err(), "active task limit must fail closed");
    tasks.cancel_with_reason(&first, Some("done")).unwrap();

    let bash = Arc::new(BashTools::new(files.clone(), 4096));
    let shell = Arc::new(ShellRunner::new(
        files.clone(),
        bash,
        tasks.clone(),
        512,
        Duration::from_secs(5),
    ));
    let executor: Arc<dyn talk_pack::scheduler::ScheduleExecutor> =
        Arc::new(talk_pack::scheduler::RuntimeScheduleExecutor::new(
            files.clone(),
            shell,
            None,
        ));
    let scheduler = SchedulerService::open_with_clock(
        rdf.clone(),
        tasks.clone(),
        &SchedulerConfig::default(),
        &tasks_config,
        Some(files),
        clock,
        Some(executor),
    )
    .unwrap();
    let scheduler = Arc::new(scheduler);
    let ok = scheduler.add_schedule(
        ScheduleKind::In,
        "1h",
        "/scripts/keep.sh",
        None,
        None,
        None,
        None,
    );
    assert!(ok.is_ok(), "{:?}", ok.err());
    let over = scheduler.add_schedule(
        ScheduleKind::In,
        "1h",
        "/scripts/keep.sh",
        None,
        None,
        None,
        None,
    );
    let error = over.unwrap_err();
    assert!(error.to_string().contains("limit"), "{error}");
}
