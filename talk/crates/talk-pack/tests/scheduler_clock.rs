//! Phase 6 scheduler: controlled clock, overlap policies, missed policy.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration as StdDuration;

use talk_pack::clock::{Clock, ManualClock};
use talk_pack::config::{SchedulerConfig, TasksConfig};
use talk_pack::runtime::{DataBatchItem, DataStore, EnvironmentFiles, TaskStatus};
use talk_pack::scheduler::{
    next_cron_after, Occurrence, ScheduleExecutionError, ScheduleExecutor, ScheduleKind,
    SchedulerService,
};
use talk_pack::tasks::ShellRunner;
use talk_pack::{BashTools, DataService, DataSettings, RdfStore, TaskRegistry, VfsFiles};

struct Setup {
    rdf: Arc<RdfStore>,
    data: Arc<DataService>,
    files: Arc<dyn EnvironmentFiles>,
    tasks: Arc<TaskRegistry>,
    clock: Arc<ManualClock>,
    scheduler: Arc<SchedulerService>,
}

fn base_setup(overlap: &str, missed: &str) -> Setup {
    let clock = Arc::new(ManualClock::new(1_700_000_000));
    let rdf = Arc::new(RdfStore::in_memory().unwrap());
    let data = Arc::new(
        DataService::open(rdf.clone(), DataSettings::default(), Some("You are Talk.")).unwrap(),
    );
    data.apply(&[
        DataBatchItem::Set {
            key: "user.name".into(),
            value: "Ada".into(),
        },
        DataBatchItem::Set {
            key: "scripts.daily".into(),
            value: "echo due\ncat /user/name.txt\n".into(),
        },
    ])
    .unwrap();
    let files: Arc<dyn EnvironmentFiles> =
        Arc::new(VfsFiles::with_data(rdf.clone(), rdf.clone(), data.clone()).unwrap());
    let tasks = Arc::new(
        TaskRegistry::open_with_clock(
            rdf.clone(),
            &TasksConfig::default(),
            clock.clone(),
        )
        .unwrap(),
    );
    let bash = Arc::new(BashTools::new(files.clone(), 4096));
    let shell = Arc::new(ShellRunner::new(
        files.clone(),
        bash,
        tasks.clone(),
        512,
        StdDuration::from_secs(5),
    ));
    let executor: Arc<dyn ScheduleExecutor> =
        Arc::new(talk_pack::scheduler::RuntimeScheduleExecutor::new(
            files.clone(),
            shell,
            None,
        ));
    let config = SchedulerConfig {
        enabled: true,
        default_timezone: "UTC".into(),
        max_overlap: overlap.into(),
        missed_policy: missed.into(),
        max_history_per_schedule: 10,
    };
    let scheduler = Arc::new(
        SchedulerService::open_with_clock(
            rdf.clone(),
            tasks.clone(),
            &config,
            &TasksConfig::default(),
            Some(files.clone()),
            clock.clone(),
            Some(executor),
        )
        .unwrap(),
    );
    Setup {
        rdf,
        data,
        files,
        tasks,
        clock,
        scheduler,
    }
}

#[test]
fn schedule_runs_on_controlled_clock() {
    let setup = base_setup("skip", "skip");
    let (id, next_run) = setup
        .scheduler
        .add_schedule(
            ScheduleKind::Cron,
            "0 * * * * *",
            "/scripts/daily.sh",
            None,
            None,
            None,
            None,
        )
        .unwrap();
    let expected_next = next_cron_after("0 * * * * *", "UTC", setup.clock.now_secs())
        .unwrap()
        .unwrap();
    assert_eq!(next_run, Some(expected_next));
    assert!(id.starts_with('S'), "{id}");

    let view = setup.scheduler.execute_sched(&format!("show {id}")).unwrap();
    assert!(view.contains("KIND: cron"), "{view}");
    assert!(view.contains("/scripts/daily.sh"), "{view}");
    let listed = setup.scheduler.execute_sched("list").unwrap();
    assert!(listed.contains(&id), "{listed}");

    // Before the due time nothing runs.
    setup.clock.set(expected_next - 1);
    assert!(setup.scheduler.tick().unwrap().is_empty());
    assert!(setup.tasks.all_records().unwrap().is_empty());

    // At the due time exactly one shell task runs with fresh script snapshot.
    setup.clock.set(expected_next);
    let started = setup.scheduler.tick().unwrap();
    assert_eq!(started.len(), 1, "{started:?}");
    let summary = setup
        .tasks
        .get(&talk_pack::TaskId::new(started[0].clone()))
        .unwrap()
        .unwrap();
    assert_eq!(summary.status, TaskStatus::Completed, "{summary:?}");
    assert!(summary.schedule_id.as_deref() == Some(id.as_str()));
    let result = summary.result.unwrap_or_default();
    assert!(result.contains("due"), "{result}");
    assert!(result.contains("The user's name is: Ada"), "{result}");

    let schedule = setup.scheduler.schedule(&id).unwrap().unwrap();
    assert_eq!(schedule.last_run, Some(expected_next));
    assert_eq!(
        schedule.last_task_id.as_ref().map(|task| task.as_str()),
        Some(started[0].as_str())
    );
    assert!(schedule.next_run.unwrap() > expected_next);
    assert_eq!(schedule.history.last().unwrap().status, "completed");

    // A second tick at the same time does not rerun.
    assert!(setup.scheduler.tick().unwrap().is_empty());

    // Updating the script changes the next execution (fresh snapshot per run).
    setup
        .data
        .apply(&[DataBatchItem::Set {
            key: "scripts.daily".into(),
            value: "echo updated\n".into(),
        }])
        .unwrap();
    let next_due = schedule.next_run.unwrap();
    setup.clock.set(next_due);
    let started_again = setup.scheduler.tick().unwrap();
    assert_eq!(started_again.len(), 1);
    let second = setup
        .tasks
        .get(&talk_pack::TaskId::new(started_again[0].clone()))
        .unwrap()
        .unwrap();
    assert!(second.result.unwrap_or_default().contains("updated"));

    // Command validation: bad targets and past one-shot times fail clearly.
    let bad_target = setup
        .scheduler
        .execute_sched("add cron \"0 * * * * *\" /etc/passwd")
        .unwrap_err();
    assert!(bad_target.to_string().contains("/scripts"), "{bad_target}");
    let past_at = setup
        .scheduler
        .execute_sched("add at \"2000-01-01 00:00\" /scripts/daily.sh")
        .unwrap_err();
    assert!(past_at.to_string().contains("future"), "{past_at}");
    let missing = setup
        .scheduler
        .execute_sched("add cron \"0 * * * * *\" /scripts/missing.sh")
        .unwrap_err();
    assert!(missing.to_string().contains("missing"), "{missing}");

    // Disable/enable and cancel persistence commands work.
    setup
        .scheduler
        .execute_sched(&format!("disable {id}"))
        .unwrap();
    assert!(!setup.scheduler.schedule(&id).unwrap().unwrap().enabled);
    assert!(setup
        .scheduler
        .execute_sched(&format!("enable {id}"))
        .unwrap()
        .contains("enabled"));
    setup
        .scheduler
        .execute_sched(&format!("cancel {id}"))
        .unwrap();
    assert!(setup.scheduler.schedule(&id).unwrap().is_none());
    let _ = (setup.rdf, setup.files);
}

struct GateExecutor {
    calls: AtomicUsize,
    started: Mutex<Option<Sender<()>>>,
    release: Mutex<Option<Receiver<()>>>,
}

impl GateExecutor {
    fn new() -> (Self, Receiver<()>, Sender<()>) {
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        (
            Self {
                calls: AtomicUsize::new(0),
                started: Mutex::new(Some(started_tx)),
                release: Mutex::new(Some(release_rx)),
            },
            started_rx,
            release_tx,
        )
    }
}

impl ScheduleExecutor for GateExecutor {
    fn execute(&self, _occurrence: &Occurrence<'_>) -> Result<String, ScheduleExecutionError> {
        let index = self.calls.fetch_add(1, Ordering::SeqCst);
        if index == 0 {
            if let Some(sender) = self.started.lock().unwrap().take() {
                let _ = sender.send(());
            }
            if let Some(receiver) = self.release.lock().unwrap().take() {
                let _ = receiver.recv();
            }
        }
        Ok(format!("run-{index}"))
    }
}

fn overlap_setup(policy: &str) -> (Setup, Receiver<()>, Sender<()>, String, u64) {
    let clock = Arc::new(ManualClock::new(1_700_000_000));
    let rdf = Arc::new(RdfStore::in_memory().unwrap());
    let data = Arc::new(DataService::open(rdf.clone(), DataSettings::default(), None).unwrap());
    data.apply(&[DataBatchItem::Set {
        key: "scripts.daily".into(),
        value: "echo due\n".into(),
    }])
    .unwrap();
    let files: Arc<dyn EnvironmentFiles> =
        Arc::new(VfsFiles::with_data(rdf.clone(), rdf.clone(), data.clone()).unwrap());
    let tasks = Arc::new(
        TaskRegistry::open_with_clock(
            rdf.clone(),
            &TasksConfig::default(),
            clock.clone(),
        )
        .unwrap(),
    );
    let config = SchedulerConfig {
        enabled: true,
        default_timezone: "UTC".into(),
        max_overlap: policy.into(),
        missed_policy: "skip".into(),
        max_history_per_schedule: 10,
    };
    let (executor, started_rx, release_tx) = GateExecutor::new();
    let scheduler = Arc::new(
        SchedulerService::open_with_clock(
            rdf.clone(),
            tasks.clone(),
            &config,
            &TasksConfig::default(),
            Some(files.clone()),
            clock.clone(),
            Some(Arc::new(executor)),
        )
        .unwrap(),
    );
    let (id, due) = scheduler
        .add_schedule(
            ScheduleKind::Cron,
            "0 * * * * *",
            "/scripts/daily.sh",
            None,
            None,
            Some(policy),
            None,
        )
        .unwrap();
    let due = due.unwrap();
    let setup = Setup {
        rdf,
        data,
        files,
        tasks,
        clock,
        scheduler,
    };
    (setup, started_rx, release_tx, id, due)
}

fn assert_overlap_policy(policy: &str) {
    let (setup, started_rx, release_tx, id, due) = overlap_setup(policy);
    setup.clock.set(due);
    let scheduler = setup.scheduler.clone();
    let first = std::thread::spawn(move || {
        let _ = scheduler.tick();
    });
    started_rx
        .recv_timeout(StdDuration::from_secs(5))
        .unwrap_or_else(|_| panic!("first run did not start for {policy}"));
    let first_id = setup.scheduler.schedule(&id).unwrap().unwrap().last_task_id.unwrap();
    let next_due = setup.scheduler.next_run_secs(&id).unwrap().unwrap();
    assert!(next_due > due, "{policy}: next run did not advance");
    setup.clock.set(next_due);

    let second = setup.scheduler.tick().unwrap();
    match policy {
        "skip" => {
            assert!(second.is_empty(), "skip should not start: {second:?}");
            let schedule = setup.scheduler.schedule(&id).unwrap().unwrap();
            assert!(schedule
                .history
                .iter()
                .any(|entry| entry.status == "skipped_overlap"));
            assert_eq!(setup.tasks.all_records().unwrap().len(), 1);
            let task = setup.tasks.get(&first_id).unwrap().unwrap();
            assert!(task.status.is_active(), "first task should still be active");
        }
        "queue" => {
            assert!(second.is_empty(), "queue should not start yet: {second:?}");
            let schedule = setup.scheduler.schedule(&id).unwrap().unwrap();
            assert_eq!(schedule.queued, 1);
            assert!(schedule.history.iter().any(|entry| entry.status == "queued"));
            release_tx.send(()).unwrap();
            first.join().unwrap();
            let first_task = setup.tasks.get(&first_id).unwrap().unwrap();
            assert_eq!(first_task.status, TaskStatus::Completed);
            let queued_started = setup.scheduler.tick().unwrap();
            assert_eq!(queued_started.len(), 1, "queued run should start next tick");
            let queued_task = setup
                .tasks
                .get(&talk_pack::TaskId::new(queued_started[0].clone()))
                .unwrap()
                .unwrap();
            assert_eq!(queued_task.status, TaskStatus::Completed);
            assert_eq!(queued_task.result.as_deref(), Some("run-1"));
            assert_eq!(setup.scheduler.schedule(&id).unwrap().unwrap().queued, 0);
            assert_eq!(setup.tasks.all_records().unwrap().len(), 2);
            return;
        }
        "allow" => {
            assert_eq!(second.len(), 1, "allow should start overlapping run");
            let second_task = setup
                .tasks
                .get(&talk_pack::TaskId::new(second[0].clone()))
                .unwrap()
                .unwrap();
            assert_eq!(second_task.status, TaskStatus::Completed);
            assert_eq!(second_task.result.as_deref(), Some("run-1"));
            let first_task = setup.tasks.get(&first_id).unwrap().unwrap();
            assert!(first_task.status.is_active());
        }
        "replace" => {
            assert_eq!(second.len(), 1, "replace should start new run");
            let second_task = setup
                .tasks
                .get(&talk_pack::TaskId::new(second[0].clone()))
                .unwrap()
                .unwrap();
            assert_eq!(second_task.status, TaskStatus::Completed);
            let first_task = setup.tasks.get(&first_id).unwrap().unwrap();
            assert_eq!(first_task.status, TaskStatus::Cancelled);
            assert!(first_task
                .cancel_reason
                .unwrap_or_default()
                .contains("replaced"));
        }
        other => panic!("unexpected policy {other}"),
    }

    release_tx.send(()).unwrap();
    first.join().unwrap();
    let first_task = setup.tasks.get(&first_id).unwrap().unwrap();
    if policy == "replace" {
        assert_eq!(first_task.status, TaskStatus::Cancelled);
    } else {
        assert_eq!(first_task.status, TaskStatus::Completed);
    }
    if policy == "allow" {
        assert_eq!(setup.tasks.all_records().unwrap().len(), 2);
    }
    let _ = (setup.rdf, setup.files, setup.data);
}

#[test]
fn schedule_overlap_and_missed_policy() {
    for policy in ["skip", "queue", "allow", "replace"] {
        assert_overlap_policy(policy);
    }

    // Missed policy under a controlled tick.
    for policy in ["skip", "once"] {
        let setup = base_setup("skip", policy);
        let (id, due) = setup
            .scheduler
            .add_schedule(
                ScheduleKind::Cron,
                "0 * * * * *",
                "/scripts/daily.sh",
                None,
                None,
                None,
                Some(policy),
            )
            .unwrap();
        let due = due.unwrap();
        let now = due + 120;
        setup.clock.set(now);
        let started = setup.scheduler.tick().unwrap();
        let schedule = setup.scheduler.schedule(&id).unwrap().unwrap();
        assert!(schedule.next_run.unwrap() > now, "{policy}: next run must be future");
        if policy == "skip" {
            assert_eq!(schedule.last_run, None);
            assert!(started.is_empty(), "skip should not catch up");
            assert!(setup.tasks.all_records().unwrap().is_empty());
            assert_eq!(schedule.history.last().unwrap().status, "skipped_missed");
        } else {
            assert_eq!(schedule.last_run, Some(now));
            assert_eq!(started.len(), 1, "once should catch up exactly once");
            assert_eq!(setup.tasks.all_records().unwrap().len(), 1);
            assert!(setup
                .tasks
                .get(&talk_pack::TaskId::new(started[0].clone()))
                .unwrap()
                .unwrap()
                .status
                == TaskStatus::Completed);
        }
    }
}

#[test]
fn scheduler_disabled_returns_clear_error() {
    let clock = Arc::new(ManualClock::new(1_700_000_000));
    let rdf = Arc::new(RdfStore::in_memory().unwrap());
    let data = Arc::new(DataService::open(rdf.clone(), DataSettings::default(), None).unwrap());
    data.apply(&[DataBatchItem::Set {
        key: "scripts.daily".into(),
        value: "echo due\n".into(),
    }])
    .unwrap();
    let files: Arc<dyn EnvironmentFiles> =
        Arc::new(VfsFiles::with_data(rdf.clone(), rdf.clone(), data.clone()).unwrap());
    let tasks = Arc::new(
        TaskRegistry::open_with_clock(
            rdf.clone(),
            &TasksConfig::default(),
            clock.clone(),
        )
        .unwrap(),
    );
    let disabled = SchedulerConfig {
        enabled: false,
        ..SchedulerConfig::default()
    };
    let service = SchedulerService::open_with_clock(
        rdf.clone(),
        tasks.clone(),
        &disabled,
        &TasksConfig::default(),
        Some(files.clone()),
        clock.clone(),
        None,
    )
    .unwrap();
    assert!(!service.enabled());
    assert!(service.schedules().unwrap().is_empty());
    let error = service.execute_sched("list").unwrap_err();
    assert!(error.to_string().contains("disabled"), "{error}");
    assert!(service.tick().is_err());

    let enabled_service = SchedulerService::open_with_clock(
        rdf.clone(),
        tasks.clone(),
        &SchedulerConfig::default(),
        &TasksConfig::default(),
        Some(files.clone()),
        clock.clone(),
        None,
    )
    .unwrap();
    let (id, _) = enabled_service
        .add_schedule(
            ScheduleKind::Cron,
            "0 * * * * *",
            "/scripts/daily.sh",
            None,
            None,
            None,
            None,
        )
        .unwrap();
    drop(enabled_service);

    // Persisted schedules are not loaded while disabled, then load when enabled.
    let reopened_disabled = SchedulerService::open_with_clock(
        rdf.clone(),
        tasks.clone(),
        &disabled,
        &TasksConfig::default(),
        Some(files.clone()),
        clock.clone(),
        None,
    )
    .unwrap();
    assert!(reopened_disabled.schedules().unwrap().is_empty());
    drop(reopened_disabled);
    let reopened = SchedulerService::open_with_clock(
        rdf.clone(),
        tasks.clone(),
        &SchedulerConfig::default(),
        &TasksConfig::default(),
        Some(files),
        clock,
        None,
    )
    .unwrap();
    assert!(reopened.schedule(&id).unwrap().is_some());
}

#[tokio::test]
async fn scheduler_driver_ticks_and_stops() {
    let setup = base_setup("skip", "skip");
    let (id, due) = setup
        .scheduler
        .add_schedule(
            ScheduleKind::Cron,
            "0 * * * * *",
            "/scripts/daily.sh",
            None,
            None,
            None,
            Some("skip"),
        )
        .unwrap();
    let due = due.unwrap();
    let handle = setup
        .scheduler
        .start_driver(StdDuration::from_millis(10))
        .expect("driver starts on a Tokio runtime");
    assert!(!handle.is_stopped());

    // Move the controlled clock past the due time; the Tokio driver ticks.
    setup.clock.set(due);
    tokio::time::sleep(StdDuration::from_millis(80)).await;
    let schedule = setup.scheduler.schedule(&id).unwrap().unwrap();
    assert_eq!(schedule.last_run, Some(due));
    let after_first = setup.tasks.all_records().unwrap().len();
    assert!(after_first >= 1, "driver must trigger one fresh task");

    // Stop the driver. Nothing runs after stop, and schedules stay persisted.
    handle.stop();
    assert!(handle.is_stopped());
    setup.clock.set(due + 3600);
    tokio::time::sleep(StdDuration::from_millis(60)).await;
    assert_eq!(
        setup.tasks.all_records().unwrap().len(),
        after_first,
        "stopped driver must not trigger again"
    );
    assert!(setup.scheduler.schedule(&id).unwrap().is_some());

    // Shutdown hook stops the scheduler driver and cancels task children.
    let hooks = talk_pack::ShutdownHooks::new(setup.tasks.clone(), Some(Arc::new(handle)));
    let second = setup
        .scheduler
        .start_driver(StdDuration::from_millis(10))
        .unwrap();
    hooks.set_scheduler_stop(Arc::new(second)).unwrap();
    assert!(!hooks.scheduler_stopped());
    hooks.shutdown("test shutdown").unwrap();
    assert!(hooks.scheduler_stopped());
}

#[tokio::test]
async fn scheduler_driver_rejects_disabled_config() {
    let disabled_scheduler = SchedulerService::open_with_clock(
        Arc::new(RdfStore::in_memory().unwrap()),
        Arc::new(
            TaskRegistry::open_with_clock(
                Arc::new(RdfStore::in_memory().unwrap()),
                &TasksConfig::default(),
                Arc::new(ManualClock::new(1_000)),
            )
            .unwrap(),
        ),
        &SchedulerConfig {
            enabled: false,
            ..SchedulerConfig::default()
        },
        &TasksConfig::default(),
        None,
        Arc::new(ManualClock::new(1_000)),
        None,
    )
    .unwrap();
    let disabled = Arc::new(disabled_scheduler);
    let error = disabled
        .start_driver(StdDuration::from_millis(10))
        .unwrap_err();
    assert!(error.to_string().contains("disabled"), "{error}");
}
