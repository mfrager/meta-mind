//! Phase 6 scheduler/task persistence: restart, missed boot policy, malformed
//! records, and interrupted task recovery.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration as StdDuration;

use cubecast::core::id::Id;
use cubecast::core::model::{GraphName, Quad, Term};
use talk_pack::clock::{Clock, ManualClock};
use talk_pack::config::{SchedulerConfig, TasksConfig};
use talk_pack::runtime::{DataBatchItem, DataStore, EnvironmentFiles, TaskKind, TaskStatus};
use talk_pack::scheduler::{
    next_cron_after, RuntimeScheduleExecutor, ScheduleExecutor, ScheduleKind, SchedulerService,
};
use talk_pack::tasks::ShellRunner;
use talk_pack::{BashTools, DataService, DataSettings, RdfStore, TaskRegistry, VfsFiles};

fn open_scheduler(
    rdf: Arc<RdfStore>,
    data: Arc<DataService>,
    tasks: Arc<TaskRegistry>,
    clock: Arc<ManualClock>,
    config: &SchedulerConfig,
) -> (Arc<VfsFiles>, SchedulerService) {
    let files = Arc::new(VfsFiles::with_data(rdf.clone(), rdf.clone(), data).unwrap());
    let files_dyn: Arc<dyn EnvironmentFiles> = files.clone();
    let bash = Arc::new(BashTools::new(files_dyn.clone(), 4096));
    let shell = Arc::new(ShellRunner::new(
        files_dyn.clone(),
        bash,
        tasks.clone(),
        512,
        StdDuration::from_secs(5),
    ));
    let executor: Arc<dyn ScheduleExecutor> = Arc::new(RuntimeScheduleExecutor::new(
        files_dyn.clone(),
        shell,
        None,
    ));
    let scheduler = SchedulerService::open_with_clock(
        rdf,
        tasks,
        config,
        &TasksConfig::default(),
        Some(files_dyn),
        clock,
        Some(executor),
    )
    .unwrap();
    (files, scheduler)
}

#[test]
fn schedule_survives_restart() {
    let dir = tempfile::tempdir().unwrap();
    let graph = dir.path().join("graph");
    let clock = Arc::new(ManualClock::new(1_700_000_000));
    let config = SchedulerConfig {
        enabled: true,
        default_timezone: "UTC".into(),
        max_overlap: "skip".into(),
        missed_policy: "skip".into(),
        max_history_per_schedule: 2,
    };

    let (id, third_due) = {
        let rdf = Arc::new(RdfStore::open(&graph).unwrap());
        let data = Arc::new(
            DataService::open(rdf.clone(), DataSettings::default(), None).unwrap(),
        );
        data.apply(&[DataBatchItem::Set {
            key: "scripts.job".into(),
            value: "echo persisted-output\n".into(),
        }])
        .unwrap();
        let tasks = Arc::new(
            TaskRegistry::open_with_clock(
                rdf.clone(),
                &TasksConfig::default(),
                clock.clone(),
            )
            .unwrap(),
        );
        let (_files, scheduler) =
            open_scheduler(rdf.clone(), data.clone(), tasks.clone(), clock.clone(), &config);
        let (id, due) = scheduler
            .add_schedule(
                ScheduleKind::Cron,
                "0 * * * * *",
                "/scripts/job.sh",
                None,
                None,
                None,
                None,
            )
            .unwrap();
        let due = due.unwrap();
        clock.set(due);
        let first = scheduler.tick().unwrap();
        assert_eq!(first.len(), 1);
        let second_due = scheduler.next_run_secs(&id).unwrap().unwrap();
        clock.set(second_due);
        let second = scheduler.tick().unwrap();
        assert_eq!(second.len(), 1);
        let view = scheduler.execute_sched(&format!("show {id}")).unwrap();
        assert!(view.contains("/scripts/job.sh"), "{view}");
        let schedule = scheduler.schedule(&id).unwrap().unwrap();
        let next_due = schedule.next_run.unwrap();
        assert_eq!(schedule.history.len(), 2);
        assert!(schedule
            .history
            .iter()
            .all(|entry| entry.status == "completed"));
        (id, next_due)
    };

    // Restart after missing a due time: skip policy records the miss, keeps the
    // bounded history, recalculates a future next run, and does not execute.
    clock.set(third_due + 30);
    let now = clock.now_secs();
    let (next_future, id2) = {
        let rdf = Arc::new(RdfStore::open(&graph).unwrap());
        let data = Arc::new(
            DataService::open(rdf.clone(), DataSettings::default(), None).unwrap(),
        );
        let persisted = data
            .get(&talk_pack::DataPath::new("scripts.job"))
            .unwrap()
            .expect("data survives restart");
        assert!(persisted.value.contains("persisted-output"));
        let tasks = Arc::new(
            TaskRegistry::open_with_clock(
                rdf.clone(),
                &TasksConfig::default(),
                clock.clone(),
            )
            .unwrap(),
        );
        let (_files, scheduler) =
            open_scheduler(rdf.clone(), data, tasks.clone(), clock.clone(), &config);
        let schedule = scheduler
            .schedule(&id)
            .unwrap()
            .expect("schedule survives restart");
        assert_eq!(schedule.kind, ScheduleKind::Cron);
        assert_eq!(schedule.expression, "0 * * * * *");
        assert_eq!(schedule.target, "/scripts/job.sh");
        assert_eq!(schedule.overlap, "skip");
        assert_eq!(schedule.missed_policy, "skip");
        let next_run = schedule.next_run.unwrap();
        assert_eq!(
            next_run,
            next_cron_after("0 * * * * *", "UTC", now).unwrap().unwrap()
        );
        assert!(next_run > now);
        assert_eq!(schedule.history.len(), 2);
        assert_eq!(schedule.history.last().unwrap().status, "skipped_missed");
        assert_eq!(tasks.all_records().unwrap().len(), 2);
        // Add a second schedule whose own persisted missed policy is `once`.
        scheduler
            .execute_sched(
                "add cron \"0 * * * * *\" /scripts/job.sh --missed once",
            )
            .unwrap();
        let id2 = scheduler
            .schedules()
            .unwrap()
            .into_iter()
            .find(|entry| entry.id != id)
            .expect("second schedule")
            .id;
        let due2 = scheduler.next_run_secs(&id2).unwrap().unwrap();
        assert_eq!(due2, next_run);
        (next_run, id2)
    };

    // Restart with a missed=once schedule runs exactly one catch-up occurrence.
    clock.set(next_future + 30);
    let catchup_now = clock.now_secs();
    let rdf = Arc::new(RdfStore::open(&graph).unwrap());
    let data = Arc::new(DataService::open(rdf.clone(), DataSettings::default(), None).unwrap());
    let tasks = Arc::new(
        TaskRegistry::open_with_clock(
            rdf.clone(),
            &TasksConfig::default(),
            clock.clone(),
        )
        .unwrap(),
    );
    let (_files, scheduler) =
        open_scheduler(rdf, data, tasks.clone(), clock, &config);
    let records = tasks.all_records().unwrap();
    assert_eq!(records.len(), 3, "exactly one catch-up task: {records:?}");
    let catchup = records
        .iter()
        .max_by_key(|task| task.created_at)
        .unwrap();
    assert_eq!(catchup.status, TaskStatus::Completed);
    assert_eq!(catchup.schedule_id.as_deref(), Some(id2.as_str()));
    assert!(catchup
        .result
        .as_deref()
        .unwrap_or_default()
        .contains("persisted-output"));
    let schedule = scheduler.schedule(&id2).unwrap().unwrap();
    assert_eq!(schedule.last_run, Some(catchup_now));
    assert!(schedule.next_run.unwrap() > catchup_now);
    assert!(schedule.history.len() <= 2);
    let skipped = scheduler.schedule(&id).unwrap().unwrap();
    assert_eq!(skipped.history.last().unwrap().status, "skipped_missed");
    assert_eq!(skipped.next_run.unwrap(), next_cron_after("0 * * * * *", "UTC", catchup_now).unwrap().unwrap());
}

#[test]
fn malformed_persisted_schedule_fails_boot() {
    let rdf = Arc::new(RdfStore::in_memory().unwrap());
    let tasks = Arc::new(
        TaskRegistry::open_with_clock(
            rdf.clone(),
            &TasksConfig::default(),
            Arc::new(ManualClock::new(1_000)),
        )
        .unwrap(),
    );
    let subject = "urn:talk:scheduler:entry:Sbad";
    let graph = "urn:talk:graph:schedules";
    let quad = Quad {
        subject: Term::Iri(Id::new(subject).unwrap()),
        predicate: Id::new("urn:talk:record").unwrap(),
        object: Term::string("{not json".to_string()),
        graph: GraphName::Iri(Id::new(graph).unwrap()),
    };
    rdf.apply_quads_transactional(&[], &[quad]).unwrap();
    let error = SchedulerService::open_with_clock(
        rdf,
        tasks,
        &SchedulerConfig::default(),
        &TasksConfig::default(),
        None,
        Arc::new(ManualClock::new(1_000)),
        None,
    )
    .err()
    .expect("malformed schedule must fail boot");
    assert!(error.to_string().contains("Sbad"), "{error}");
}

#[test]
fn task_restart_marks_interrupted() {
    let dir = tempfile::tempdir().unwrap();
    let graph = dir.path().join("graph");
    let parent_id;
    let child_id;
    {
        let rdf = Arc::new(RdfStore::open(&graph).unwrap());
        let tasks = TaskRegistry::open_with_clock(
            rdf,
            &TasksConfig::default(),
            Arc::new(ManualClock::new(1_000)),
        )
        .unwrap();
        parent_id = tasks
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
        child_id = tasks
            .create_full(
                TaskKind::Request,
                "delegate",
                Some("session-a"),
                Some(&parent_id),
                None,
                None,
                false,
            )
            .unwrap();
        tasks.start(&parent_id).unwrap();
        tasks.start(&child_id).unwrap();
    }

    let rdf = Arc::new(RdfStore::open(&graph).unwrap());
    let tasks = TaskRegistry::open_with_clock(
        rdf.clone(),
        &TasksConfig::default(),
        Arc::new(ManualClock::new(2_000)),
    )
    .unwrap();
    for id in [&parent_id, &child_id] {
        let task = tasks.get(id).unwrap().expect("task survives restart");
        assert_eq!(task.status, TaskStatus::Interrupted, "{task:?}");
        assert_eq!(task.error_code.as_deref(), Some("interrupted"));
        assert!(task.error.unwrap_or_default().contains("stopped"));
        assert_eq!(task.finished_at, Some(2_000));
        assert!(task.result.is_none());
    }
    assert_eq!(tasks.all_records().unwrap().len(), 2);
    // New tasks can be created after recovery.
    let fresh = tasks
        .create_full(
            TaskKind::Shell,
            "/scripts/new.sh",
            Some("session-a"),
            None,
            None,
            None,
            false,
        )
        .unwrap();
    tasks.start(&fresh).unwrap();
    tasks.complete(&fresh, "ok").unwrap();
    assert_eq!(
        tasks.get(&fresh).unwrap().unwrap().status,
        TaskStatus::Completed
    );

    // Malformed persisted task record also fails boot with its ID.
    let bad_rdf = Arc::new(RdfStore::in_memory().unwrap());
    let quad = Quad {
        subject: Term::Iri(Id::new("urn:talk:task:Tbad").unwrap()),
        predicate: Id::new("urn:talk:record").unwrap(),
        object: Term::string("{bad".to_string()),
        graph: GraphName::Iri(Id::new("urn:talk:graph:tasks").unwrap()),
    };
    bad_rdf.apply_quads_transactional(&[], &[quad]).unwrap();
    let error = TaskRegistry::open_with_clock(
        bad_rdf,
        &TasksConfig::default(),
        Arc::new(ManualClock::new(1_000)),
    )
    .err()
    .expect("malformed task must fail boot");
    assert!(error.to_string().contains("Tbad"), "{error}");
    let _ = Path::new(".");
}
