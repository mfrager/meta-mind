//! Phase 6 request tool: bounded delegation, depth limit, clipping.

mod common;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use async_trait::async_trait;
use mm_llm::{
    DecoderKind, DeltaSink, LlmError, LlmRequest, LlmResponse, ProviderToolCall, Usage,
};
use serde_json::json;
use talk_pack::clock::ManualClock;
use talk_pack::config::{ModelProfile, TasksConfig};
use talk_pack::runtime::{LlmComplete, TaskKind, TaskStatus};
use talk_pack::{RequestTool, RdfStore, TaskRegistry, tool_schemas};

struct ScriptedLlm {
    responses: Mutex<VecDeque<Result<LlmResponse, LlmError>>>,
    requests: Mutex<Vec<LlmRequest>>,
}

impl ScriptedLlm {
    fn new(responses: Vec<Result<LlmResponse, LlmError>>) -> Self {
        Self {
            responses: Mutex::new(responses.into()),
            requests: Mutex::new(Vec::new()),
        }
    }

    fn requests(&self) -> Vec<LlmRequest> {
        self.requests.lock().unwrap().clone()
    }
}

#[async_trait]
impl LlmComplete for ScriptedLlm {
    async fn complete_stream(
        &self,
        request: &LlmRequest,
        sink: &mut dyn DeltaSink,
    ) -> Result<LlmResponse, LlmError> {
        self.requests.lock().unwrap().push(request.clone());
        let response = self
            .responses
            .lock()
            .unwrap()
            .pop_front()
            .ok_or_else(|| LlmError::Transport("script exhausted".into()))?;
        if let Ok(response) = &response {
            if !response.text.is_empty() {
                sink.delta(&response.text);
            }
        }
        response
    }
}

fn reply(text: &str, tool_calls: Vec<ProviderToolCall>) -> LlmResponse {
    let finish_reason = if tool_calls.is_empty() {
        "stop"
    } else {
        "tool_calls"
    };
    LlmResponse {
        call_id: ulid::Ulid::from_datetime(SystemTime::now()),
        text: text.into(),
        reasoning_chars: 0,
        reasoning_text: String::new(),
        model: "strong-model".into(),
        usage: Usage::default(),
        cached: false,
        schema_valid: true,
        decoder: DecoderKind::None,
        tool_calls,
        finish_reason: Some(finish_reason.into()),
        provider_metadata: Default::default(),
        streamed: false,
    }
}

fn setup(max_depth: usize, allow_tools: bool) -> (Arc<TaskRegistry>, talk_pack::TalkConfig) {
    let dir = tempfile::tempdir().unwrap();
    let mut config = common::talk_config(dir.path());
    config.request.model = "strong".into();
    config.request.max_depth = max_depth;
    config.request.allow_tools = allow_tools;
    config.models.insert(
        "strong".into(),
        ModelProfile {
            model: "strong-model".into(),
            max_tokens: 256,
            temperature: 0.1,
            host: "http://127.0.0.1:9".into(),
            idle_timeout_seconds: 5,
            api_key_env: String::new(),
            cache_ip: false,
        },
    );
    let rdf = Arc::new(RdfStore::in_memory().unwrap());
    let tasks = Arc::new(
        TaskRegistry::open_with_clock(
            rdf,
            &TasksConfig::default(),
            Arc::new(ManualClock::new(100)),
        )
        .unwrap(),
    );
    (tasks, config)
}

#[test]
fn request_delegates_bounded() {
    let (tasks, config) = setup(1, false);
    let llm = Arc::new(ScriptedLlm::new(vec![Ok(reply(
        "Use immutable revisions.",
        Vec::new(),
    ))]));
    let llm_dyn: Arc<dyn LlmComplete> = llm.clone();
    let tool = RequestTool::new(config, tasks.clone()).with_llm_for("strong", llm_dyn);

    let result = tool.execute_request(
        &json!({
            "task": "Evaluate the RDF versioning design.",
            "context": "The system uses RDF.",
            "output": "Short recommendation.",
            "model": "strong"
        })
        .to_string(),
        None,
    );
    assert!(result.ok, "{}", result.error);
    assert!(result.stdout.contains("REQUEST: completed"), "{}", result.stdout);
    assert!(
        result.stdout.contains("Use immutable revisions."),
        "{}",
        result.stdout
    );

    let records = tasks.all_records().unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].kind, TaskKind::Request);
    assert_eq!(records[0].status, TaskStatus::Completed);
    assert!(records[0].result.as_deref().unwrap().contains("Use immutable"));

    let requests = llm.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].model.as_deref(), Some("strong-model"));
    assert!(requests[0].tools.is_empty(), "delegated models get no tools by default");
    let prompt = format!("{:?}", requests[0].messages);
    assert!(prompt.contains("Evaluate the RDF versioning design"));
    assert!(!prompt.contains("bash"));
    assert!(!prompt.contains("data tool"));

    // Unknown profiles fail clearly and record a failed task.
    let bad = tool.execute_request(
        &json!({"task": "x", "model": "missing"}).to_string(),
        None,
    );
    assert!(!bad.ok);
    assert!(bad.error.contains("REQUEST: failed"), "{}", bad.error);
    assert!(bad.error.contains("unknown model profile"), "{}", bad.error);
    assert!(bad.error.contains("request_failed"), "{}", bad.error);
    let records = tasks.all_records().unwrap();
    assert_eq!(records.len(), 2);
    assert_eq!(records[1].status, TaskStatus::Failed);
    assert_eq!(records[1].error_code.as_deref(), Some("request_failed"));

    // Tool order includes request after bash and data.
    let names: Vec<String> = tool_schemas().into_iter().map(|schema| schema.name).collect();
    assert_eq!(names, vec!["bash", "data", "request"]);

    // Over-limit input is rejected before any model call.
    let huge = json!({"task": "x".repeat(9 * 1024)}).to_string();
    let rejected = tool.execute_request(&huge, None);
    assert!(!rejected.ok);
    assert!(rejected.error.contains("too large") || rejected.error.contains("limit"));
    assert_eq!(llm.requests().len(), 1);
}

#[test]
fn request_depth_limit() {
    let (tasks, config) = setup(1, true);
    let llm = Arc::new(ScriptedLlm::new(vec![]));
    let llm_dyn: Arc<dyn LlmComplete> = llm.clone();
    let tool = RequestTool::new(config, tasks.clone()).with_llm_for("strong", llm_dyn);
    let args = json!({"task": "nested"}).to_string();

    // Depth 1 with max_depth = 1 stops nested delegation.
    let blocked = tool.execute_with(&args, None, 1, None, None);
    assert!(!blocked.ok);
    assert!(blocked.error.contains("depth_limit"), "{}", blocked.error);
    assert!(tasks.all_records().unwrap().is_empty());

    // max_depth = 2 allows one nested request and offers only `request`.
    let (tasks2, config2) = setup(2, true);
    let nested_args = json!({"task": "inner", "model": "strong"}).to_string();
    let llm2 = Arc::new(ScriptedLlm::new(vec![
        Ok(reply(
            "",
            vec![ProviderToolCall {
                id: "nested-1".into(),
                name: "request".into(),
                arguments: nested_args,
            }],
        )),
        Ok(reply("inner answer", Vec::new())),
        Ok(reply("outer answer", Vec::new())),
    ]));
    let llm2_dyn: Arc<dyn LlmComplete> = llm2.clone();
    let tool2 = RequestTool::new(config2, tasks2.clone()).with_llm_for("strong", llm2_dyn);
    let result = tool2.execute_request(
        &json!({"task": "outer", "model": "strong"}).to_string(),
        None,
    );
    assert!(result.ok, "{}", result.error);
    assert!(result.stdout.contains("outer answer"), "{}", result.stdout);
    let requests = llm2.requests();
    assert_eq!(requests.len(), 3);
    let outer_tools: Vec<String> = requests[0].tools.iter().map(|tool| tool.name.clone()).collect();
    assert_eq!(outer_tools, vec!["request"]);
    assert!(requests[1].tools.is_empty());
    let records = tasks2.all_records().unwrap();
    assert_eq!(records.len(), 2);
    let outer = records
        .iter()
        .find(|task| task.name == "outer")
        .expect("outer task");
    let inner = records
        .iter()
        .find(|task| task.name == "inner")
        .expect("inner task");
    assert_eq!(inner.parent_id.as_ref(), Some(&outer.id));
}

#[test]
fn request_result_clipped() {
    let (tasks, mut config) = setup(1, false);
    config.agent.tool_output_bytes = 120;
    let llm = Arc::new(ScriptedLlm::new(vec![Ok(reply(
        &"X".repeat(500),
        Vec::new(),
    ))]));
    let llm_dyn: Arc<dyn LlmComplete> = llm.clone();
    let tool = RequestTool::new(config.clone(), tasks.clone()).with_llm_for("strong", llm_dyn);
    let result = tool.execute_request(
        &json!({"task": "long answer", "model": "strong"}).to_string(),
        None,
    );
    assert!(result.ok, "{}", result.error);
    assert!(result.stdout.len() <= 120, "len={} {}", result.stdout.len(), result.stdout);
    assert!(result.stdout.contains("[result truncated]"), "{}", result.stdout);
    let record = tasks.all_records().unwrap().remove(0);
    assert!(record.result.as_deref().unwrap().len() <= 120);

    // Failed delegated model gives one clear failure, never partial success.
    let llm_fail = Arc::new(ScriptedLlm::new(vec![Err(LlmError::Transport(
        "upstream broke".into(),
    ))]));
    let llm_fail_dyn: Arc<dyn LlmComplete> = llm_fail.clone();
    let failing = RequestTool::new(config, tasks.clone()).with_llm_for("strong", llm_fail_dyn);
    let failed = failing.execute_request(
        &json!({"task": "will fail", "model": "strong"}).to_string(),
        None,
    );
    assert!(!failed.ok);
    assert!(failed.stdout.is_empty());
    assert!(failed.error.contains("REQUEST: failed"), "{}", failed.error);
    assert!(failed.error.contains("request_failed"), "{}", failed.error);
    assert!(failed.error.contains("upstream broke"), "{}", failed.error);
    let records = tasks.all_records().unwrap();
    let failed_record = records
        .iter()
        .find(|task| task.name == "will fail")
        .expect("failed task record");
    assert_eq!(failed_record.status, TaskStatus::Failed);
    assert_eq!(failed_record.error_code.as_deref(), Some("request_failed"));
}

#[test]
fn scheduled_request_file_uses_profile_and_records_result() {
    use talk_pack::clock::ManualClock;
    use talk_pack::runtime::{DataBatchItem, DataStore, EnvironmentFiles};
    use talk_pack::scheduler::{
        RuntimeScheduleExecutor, ScheduleExecutor, ScheduleKind, SchedulerService,
    };
    use talk_pack::tasks::ShellRunner;
    use talk_pack::{BashTools, DataService, DataSettings, VfsFiles};

    let dir = tempfile::tempdir().unwrap();
    let mut config = common::talk_config(dir.path());
    config.request.model = "strong".into();
    config.models.insert(
        "strong".into(),
        ModelProfile {
            model: "strong-model".into(),
            max_tokens: 256,
            temperature: 0.1,
            host: "http://127.0.0.1:9".into(),
            idle_timeout_seconds: 5,
            api_key_env: String::new(),
            cache_ip: false,
        },
    );
    let clock = Arc::new(ManualClock::new(1_700_000_000));
    let rdf = Arc::new(RdfStore::in_memory().unwrap());
    let data = Arc::new(
        DataService::open(rdf.clone(), DataSettings::default(), None).unwrap(),
    );
    data.apply(&[
        DataBatchItem::Set {
            key: "requests.weekly".into(),
            value: "---\nmodel: strong\noutput: short\n---\nSummarize the week.\n".into(),
        },
        DataBatchItem::Set {
            key: "requests.plain".into(),
            value: "Plain request body.\n".into(),
        },
    ])
    .unwrap();
    let files: Arc<dyn EnvironmentFiles> =
        Arc::new(VfsFiles::with_data(rdf.clone(), rdf.clone(), data).unwrap());
    let tasks = Arc::new(
        TaskRegistry::open_with_clock(
            rdf.clone(),
            &TasksConfig::default(),
            clock.clone(),
        )
        .unwrap(),
    );
    let llm = Arc::new(ScriptedLlm::new(vec![
        Ok(reply("Weekly summary ready.", Vec::new())),
        Ok(reply("Weekly summary ready again.", Vec::new())),
        Ok(reply("Plain summary ready.", Vec::new())),
    ]));
    let llm_dyn: Arc<dyn LlmComplete> = llm.clone();
    let request_tool = Arc::new(
        RequestTool::new(config.clone(), tasks.clone()).with_llm_for("strong", llm_dyn),
    );
    let bash = Arc::new(BashTools::new(files.clone(), 4096));
    let shell = Arc::new(ShellRunner::new(
        files.clone(),
        bash,
        tasks.clone(),
        512,
        std::time::Duration::from_secs(5),
    ));
    let executor: Arc<dyn ScheduleExecutor> = Arc::new(RuntimeScheduleExecutor::new(
        files.clone(),
        shell,
        Some(request_tool),
    ));
    let scheduler = SchedulerService::open_with_clock(
        rdf.clone(),
        tasks.clone(),
        &config.scheduler,
        &config.tasks,
        Some(files),
        clock.clone(),
        Some(executor),
    )
    .unwrap();
    let (id1, due1) = scheduler
        .add_schedule(
            ScheduleKind::Cron,
            "0 * * * * *",
            "/requests/weekly.txt",
            None,
            None,
            None,
            None,
        )
        .unwrap();
    clock.set(due1.unwrap());
    let started = scheduler.tick().unwrap();
    assert_eq!(started.len(), 1, "{started:?}");
    let summary = tasks
        .get(&talk_pack::TaskId::new(started[0].clone()))
        .unwrap()
        .unwrap();
    assert_eq!(summary.kind, TaskKind::Request);
    assert_eq!(summary.status, TaskStatus::Completed, "{summary:?}");
    assert!(summary
        .result
        .as_deref()
        .unwrap_or_default()
        .contains("Weekly summary ready."));
    assert_eq!(
        scheduler.schedule(&id1).unwrap().unwrap().last_task_id.as_ref().map(|id| id.as_str()),
        Some(started[0].as_str())
    );

    // Schedule model profile applies when the request file has none.
    let due2 = scheduler.next_run_secs(&id1).unwrap().unwrap();
    let (id2, _) = scheduler
        .add_schedule(
            ScheduleKind::Cron,
            "0 * * * * *",
            "/requests/plain.txt",
            Some("strong"),
            None,
            None,
            None,
        )
        .unwrap();
    clock.set(due2);
    let started = scheduler.tick().unwrap();
    assert_eq!(started.len(), 2, "both schedules due: {started:?}");
    let records = tasks.all_records().unwrap();
    let plain = records
        .iter()
        .find(|task| task.name == "/requests/plain.txt")
        .expect("plain scheduled request");
    assert_eq!(plain.schedule_id.as_deref(), Some(id2.as_str()));
    assert_eq!(plain.status, TaskStatus::Completed, "{plain:?}");
    assert!(plain
        .result
        .as_deref()
        .unwrap_or_default()
        .contains("Plain summary ready."));
    let requests = llm.requests();
    assert_eq!(requests.len(), 3);
    assert!(requests.iter().all(|request| request.model.as_deref() == Some("strong-model")));
}
