//! Phase 6 script interpreter and request file rules.

use std::sync::Arc;
use std::time::Duration;

use talk_pack::clock::ManualClock;
use talk_pack::config::TasksConfig;
use talk_pack::runtime::{DataBatchItem, DataStore, EnvironmentFiles, TaskKind, TaskStatus};
use talk_pack::tasks::request_file::{
    parse_request_text, read_request_file, read_script_file, parse_duration,
};
use talk_pack::tasks::ShellRunner;
use talk_pack::{BashTools, DataService, DataSettings, RdfStore, TaskRegistry, VfsFiles};

fn setup() -> (
    Arc<RdfStore>,
    Arc<DataService>,
    Arc<dyn EnvironmentFiles>,
    Arc<TaskRegistry>,
    ShellRunner,
) {
    let rdf = Arc::new(RdfStore::in_memory().unwrap());
    let data = Arc::new(
        DataService::open(rdf.clone(), DataSettings::default(), Some("You are Talk.")).unwrap(),
    );
    let files: Arc<dyn EnvironmentFiles> = Arc::new(
        VfsFiles::with_data(rdf.clone(), rdf.clone(), data.clone()).unwrap(),
    );
    let tasks = Arc::new(
        TaskRegistry::open_with_clock(
            rdf.clone(),
            &TasksConfig::default(),
            Arc::new(ManualClock::new(100)),
        )
        .unwrap(),
    );
    let bash = Arc::new(BashTools::new(files.clone(), 4096));
    let runner = ShellRunner::new(
        files.clone(),
        bash,
        tasks.clone(),
        512,
        Duration::from_secs(5),
    );
    (rdf, data, files, tasks, runner)
}

#[test]
fn script_interpreter_rules() {
    let (_rdf, data, files, tasks, runner) = setup();
    data.apply(&[
        DataBatchItem::Set {
            key: "user.name".into(),
            value: "Ada".into(),
        },
        DataBatchItem::Set {
            key: "scripts.demo".into(),
            value: "echo \"starting\"\n# a comment\ncat /user/name.txt\nlsinfo /user\n".into(),
        },
        DataBatchItem::Set {
            key: "scripts.bad_write".into(),
            value: "echo hacked > /user/name.txt\n".into(),
        },
        DataBatchItem::Set {
            key: "scripts.forbidden".into(),
            value: "data list\n".into(),
        },
        DataBatchItem::Set {
            key: "scripts.many".into(),
            value: (0..80)
                .map(|index| format!("echo line-{index:02}-padding-padding"))
                .collect::<Vec<_>>()
                .join("\n"),
        },
    ])
    .unwrap();

    // Compatibility aliases expose /scripts/<name>.sh and /requests/<name>.txt.
    let script = read_script_file(&files, "/scripts/demo.sh").unwrap();
    assert!(script.contains("cat /user/name.txt"), "{script}");

    let task_id = runner
        .run_script("/scripts/demo.sh", Some("session-script"), None)
        .unwrap();
    let summary = tasks.get(&task_id).unwrap().unwrap();
    assert_eq!(summary.kind, TaskKind::Shell);
    assert_eq!(summary.status, TaskStatus::Completed, "{summary:?}");
    let result = summary.result.unwrap_or_default();
    assert!(result.contains("starting"), "{result}");
    assert!(result.contains("The user's name is: Ada"), "{result}");
    assert!(result.contains("name.txt"), "{result}");

    // Writes, redirection, and forbidden commands fail without changing data.
    let write_id = runner.run_script("/scripts/bad_write.sh", None, None).unwrap();
    let write_summary = tasks.get(&write_id).unwrap().unwrap();
    assert_eq!(write_summary.status, TaskStatus::Failed);
    assert!(write_summary.error.unwrap_or_default().contains("denied"));
    assert_eq!(
        data.get(&talk_pack::DataPath::new("user.name"))
            .unwrap()
            .unwrap()
            .value,
        "Ada"
    );

    let forbidden_id = runner
        .run_script("/scripts/forbidden.sh", None, None)
        .unwrap();
    let forbidden = tasks.get(&forbidden_id).unwrap().unwrap();
    assert_eq!(forbidden.status, TaskStatus::Failed);
    assert!(forbidden.error.unwrap_or_default().contains("data"));

    // Output is capped with a clear truncation marker.
    let many_id = runner.run_script("/scripts/many.sh", None, None).unwrap();
    let many = tasks.get(&many_id).unwrap().unwrap();
    assert_eq!(many.status, TaskStatus::Completed);
    let many_result = many.result.unwrap_or_default();
    assert!(many_result.contains("[output truncated]"), "{many_result}");
    assert!(many_result.len() <= 512 + 32, "{}", many_result.len());

    // `.txt` is a request file, not a shell script.
    let error = read_script_file(&files, "/scripts/demo.txt").unwrap_err();
    assert!(error.contains(".sh"), "{error}");

    // Timeout produces a clear failure.
    let short = ShellRunner::new(
        files.clone(),
        Arc::new(BashTools::new(files.clone(), 4096)),
        tasks.clone(),
        512,
        Duration::from_secs(0),
    );
    let timeout_id = short.run_script("/scripts/demo.sh", None, None).unwrap();
    let timed_out = tasks.get(&timeout_id).unwrap().unwrap();
    assert_eq!(timed_out.status, TaskStatus::Failed);
    assert_eq!(timed_out.error_code.as_deref(), Some("timeout"));
}

#[test]
fn request_file_front_matter() {
    let (_rdf, data, files, _tasks, _runner) = setup();
    let plain = parse_request_text("Review the goals.\nReturn a short report.\n").unwrap();
    assert_eq!(plain.prompt, "Review the goals.\nReturn a short report.");
    assert!(plain.model.is_none());
    assert!(plain.timeout_seconds.is_none());

    let with_front = parse_request_text(
        "---\nmodel: strong\noutput: report\ntimeout: 10m\n---\nReview goals.\n",
    )
    .unwrap();
    assert_eq!(with_front.prompt, "Review goals.");
    assert_eq!(with_front.model.as_deref(), Some("strong"));
    assert_eq!(with_front.output.as_deref(), Some("report"));
    assert_eq!(with_front.timeout_seconds, Some(600));

    let unknown = parse_request_text("---\nsecret: yes\n---\nHi\n").unwrap_err();
    assert!(unknown.contains("secret"), "{unknown}");
    assert!(parse_duration("15m").unwrap() == Duration::from_secs(900));
    assert!(parse_duration("bad").is_err());

    data.apply(&[DataBatchItem::Set {
        key: "requests.weekly".into(),
        value: "---\noutput: summary\n---\nSummarize the week.\n".into(),
    }])
    .unwrap();
    let spec = read_request_file(&files, "/requests/weekly.txt").unwrap();
    assert_eq!(spec.prompt, "Summarize the week.");
    assert_eq!(spec.output.as_deref(), Some("summary"));
    assert!(read_request_file(&files, "/scripts/demo.txt").is_err());
    let _ = files.read("/scripts/missing.sh").unwrap_err();
}
