//! End-to-end process pipeline flows over scripted models.
//!
//! Every test drives the real `TurnPipeline` through the real registry and
//! asserts durable state (instances, journals, queues), never an internal
//! intermediate.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use mm_agentstream::{EventStore, LlmGateway};
use mm_cme::{Persona, ThreePassConfig, TurnPipeline};
use mm_llm::{LlmClient, MockClient, ProviderToolCall, ScriptedResponse};
use mm_process::config::ProcessConfig;
use mm_process::engine::ProcessRegistry;
use mm_process::instance::{InstanceState, StepExecution};
use mm_process::plan::{Plan, PlanStatus, PlanStructure};
use mm_process::plan_builder::{PlanBuilder, PlanStepDraft, PlanType};
use mm_process::queue::{QueueItem, QueueItemState};
use mm_process::store::ProcessStore;
use mm_process::template::{
    InstanceConfig, ProcessStep, ProcessTemplate, ProcessType, StepType, WaitCondition,
};
use mm_process::{compile_to_template, now_ms};
use mm_prompt::PromptStore;
use serde_json::json;

struct Harness {
    _dir: tempfile::TempDir,
    store: Arc<ProcessStore>,
    events: Arc<EventStore>,
    registry: ProcessRegistry,
}

fn harness(script: Vec<ScriptedResponse>, enabled: bool) -> Harness {
    let dir = tempfile::tempdir().unwrap();
    let events = Arc::new(EventStore::new(dir.path()).unwrap());
    let client = Arc::new(MockClient::script(script));
    let gateway: Arc<dyn LlmClient> = Arc::new(LlmGateway::new(client, events.clone()));
    let prompts = Arc::new(
        PromptStore::load(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/prompts"))
            .unwrap(),
    );
    let pipeline = Arc::new(
        TurnPipeline::new(
            events.clone(),
            gateway,
            prompts,
            ThreePassConfig::default(),
            "mock-small",
            Persona::default(),
        )
        .unwrap(),
    );
    let store = Arc::new(ProcessStore::open(dir.path().join("data")).unwrap());
    let mut config = ProcessConfig::default();
    config.process.enabled = enabled;
    let registry = ProcessRegistry::new(store.clone(), pipeline, events.clone(), config);
    Harness {
        _dir: dir,
        store,
        events,
        registry,
    }
}

fn approved(reply: &str) -> ScriptedResponse {
    ScriptedResponse::text(reply).with_tool_calls(vec![ProviderToolCall {
        id: "call-approve".into(),
        name: "metamind.approve".into(),
        arguments: json!({ "success": true }).to_string(),
    }])
}

fn data() -> BTreeMap<String, String> {
    BTreeMap::from([("topic".into(), "auth".into())])
}

fn llm_step(uri: &str, order: u32, deps: Vec<String>, group: Option<&str>) -> ProcessStep {
    ProcessStep {
        uri: uri.into(),
        order,
        label: format!("Step {order}"),
        instructions_template: format!("Do step {order} about {{{{data.topic}}}}."),
        step_type: StepType::LlmToolLoop,
        tools_allowed: vec!["conversation.topic".into()],
        wait: None,
        parallel_group: group.map(str::to_owned),
        output_bindings: vec!["reply".into()],
        timeout_ms: None,
        depends_on: deps,
        subprocess_template: None,
    }
}

fn template(uri: &str, process_type: ProcessType, parallel: bool) -> ProcessTemplate {
    ProcessTemplate {
        uri: uri.into(),
        label: "Flow".into(),
        description: None,
        process_type,
        steps: vec![
            llm_step(&format!("{uri}/s1"), 1, vec![], None),
            llm_step(&format!("{uri}/s2"), 2, vec![format!("{uri}/s1")], None),
        ],
        parallel_enabled: parallel,
        batch: None,
        process_doc: None,
        version: 0,
        derived_from_plan: None,
        ephemeral: false,
        created_at_ms: 1,
        created_by: "tests".into(),
        content_hash: String::new(),
    }
}

fn save_template(harness: &Harness, template: &mut ProcessTemplate) {
    harness.store.save_template(template).unwrap();
}

#[tokio::test]
async fn a_two_step_template_runs_to_completed() {
    let harness = harness(vec![approved("one"), approved("two")], true);
    let mut saved = template("mmd:process/T", ProcessType::LlmOperations, false);
    save_template(&harness, &mut saved);
    let instance = harness
        .registry
        .start("mmd:process/T", None, data(), "tests", None)
        .unwrap();
    assert_eq!(instance.state, InstanceState::Running);
    let done = harness.registry.run(&instance.uri).await.unwrap();
    assert_eq!(done.state, InstanceState::Completed);
    assert_eq!(done.completed_steps, vec![1, 2]);
    let executions = harness.store.list_executions(&instance.uri).unwrap();
    assert_eq!(executions.len(), 2);
    assert!(executions.iter().all(|execution| execution.success));
    let analytics = harness.registry.analytics(now_ms()).unwrap();
    assert!(analytics.total >= 1);
    assert!(analytics.by_state.contains_key("completed"));
    assert_eq!(analytics.queue_depth_total, 0);
    assert_eq!(analytics.max_depth, 0);
    assert_eq!(analytics.expired_leases, 0);
}

#[tokio::test]
async fn a_wait_step_pauses_for_a_signal_then_resumes() {
    let mut two = template("mmd:process/W", ProcessType::LlmOperations, false);
    two.steps.insert(
        1,
        ProcessStep {
            uri: "mmd:process/W/gate".into(),
            order: 2,
            label: "Gate".into(),
            instructions_template: "Wait.".into(),
            step_type: StepType::WaitCondition,
            tools_allowed: vec![],
            wait: Some(WaitCondition::ToolResult {
                required_keys: vec!["go".into()],
            }),
            parallel_group: None,
            output_bindings: vec![],
            timeout_ms: None,
            depends_on: vec!["mmd:process/W/s1".into()],
            subprocess_template: None,
        },
    );
    two.steps[2].order = 3;
    two.steps[2].depends_on = vec!["mmd:process/W/gate".into()];
    let harness = harness(vec![approved("one"), approved("three")], true);
    save_template(&harness, &mut two);
    let instance = harness
        .registry
        .start("mmd:process/W", None, data(), "tests", None)
        .unwrap();
    let waiting = harness.registry.run(&instance.uri).await.unwrap();
    assert_eq!(waiting.state, InstanceState::Waiting);
    assert_eq!(waiting.completed_steps, vec![1]);
    assert!(harness
        .registry
        .signal(&instance.uri, "stop", "1")
        .await
        .is_err());
    let done = harness
        .registry
        .signal(&instance.uri, "go", "1")
        .await
        .unwrap();
    assert_eq!(done.state, InstanceState::Completed);
    assert_eq!(done.completed_steps, vec![1, 2, 3]);
}

#[tokio::test]
async fn a_user_input_step_binds_the_operator_message() {
    let mut with_input = template("mmd:process/U", ProcessType::Conversational, false);
    with_input.steps.insert(
        0,
        ProcessStep {
            uri: "mmd:process/U/ask".into(),
            order: 1,
            label: "What notes?".into(),
            instructions_template: "Ask.".into(),
            step_type: StepType::UserInput,
            tools_allowed: vec![],
            wait: None,
            parallel_group: None,
            output_bindings: vec!["notes".into()],
            timeout_ms: None,
            depends_on: vec![],
            subprocess_template: None,
        },
    );
    with_input.steps[1].order = 2;
    with_input.steps[2].order = 3;
    with_input.steps[1].depends_on = vec!["mmd:process/U/ask".into()];
    with_input.steps[2].depends_on = vec![with_input.steps[1].uri.clone()];
    let harness = harness(vec![approved("noted"), approved("done")], true);
    save_template(&harness, &mut with_input);
    let instance = harness
        .registry
        .start("mmd:process/U", None, data(), "tests", None)
        .unwrap();
    let waiting = harness.registry.run(&instance.uri).await.unwrap();
    assert_eq!(waiting.state, InstanceState::Waiting);
    assert!(waiting.pending_prompt.is_some());
    let done = harness
        .registry
        .resume_input(&instance.uri, "ship it")
        .await
        .unwrap();
    assert_eq!(done.state, InstanceState::Completed);
    assert_eq!(done.data.get("notes").map(String::as_str), Some("ship it"));
}

#[tokio::test]
async fn a_parallel_group_runs_together_and_merges_in_order() {
    let mut parallel = template("mmd:process/P", ProcessType::LlmOperations, true);
    parallel.steps = vec![
        llm_step("mmd:process/P/a", 1, vec![], Some("g")),
        llm_step("mmd:process/P/b", 2, vec![], Some("g")),
    ];
    let harness = harness(vec![approved("a says hi"), approved("b says hi")], true);
    save_template(&harness, &mut parallel);
    let instance = harness
        .registry
        .start(
            "mmd:process/P",
            None,
            data(),
            "tests",
            Some(InstanceConfig {
                parallel_enabled: true,
                batch: None,
                max_parallel_items: 2,
            }),
        )
        .unwrap();
    let done = harness.registry.run(&instance.uri).await.unwrap();
    assert_eq!(done.state, InstanceState::Completed);
    assert_eq!(done.completed_steps, vec![1, 2]);
    let executions = harness.store.list_executions(&instance.uri).unwrap();
    assert_eq!(executions.len(), 2);
    assert!(executions.iter().all(|execution| execution.success));
}

#[tokio::test]
async fn queue_items_are_consumed_exactly_once() {
    let harness = harness(vec![approved("first"), approved("second")], true);
    let mut saved = template("mmd:process/Q", ProcessType::LlmOperations, false);
    save_template(&harness, &mut saved);
    let instance = harness
        .registry
        .start("mmd:process/Q", None, data(), "tests", None)
        .unwrap();
    for (id, input) in [("a", "first job"), ("b", "second job")] {
        let mut queue = harness.store.load_queue(&instance.uri).unwrap();
        queue
            .enqueue(
                QueueItem {
                    id: format!("{}/{id}", instance.uri),
                    instance_uri: instance.uri.clone(),
                    payload: json!({ "input": input }),
                    idempotency_key: None,
                    priority: 0,
                    created_at_ms: 1,
                    state: QueueItemState::Queued,
                    owner: None,
                    deadline_ms: 0,
                    attempts: 0,
                },
                1000,
            )
            .unwrap();
        harness.store.save_queue(&instance.uri, &queue).unwrap();
    }
    assert_eq!(
        harness
            .registry
            .pump_queue(&instance.uri, "w1")
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        harness
            .registry
            .pump_queue(&instance.uri, "w1")
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        harness
            .registry
            .pump_queue(&instance.uri, "w1")
            .await
            .unwrap(),
        0
    );
    let queue = harness.store.load_queue(&instance.uri).unwrap();
    assert_eq!(queue.depth(), 0);
    let executions = harness.store.list_executions(&instance.uri).unwrap();
    assert_eq!(
        executions
            .iter()
            .filter(|execution| execution.success)
            .count(),
        2
    );
}

#[tokio::test]
async fn a_subprocess_step_runs_the_child_inline_and_merges() {
    let harness = harness(vec![approved("child did it")], true);
    let mut child = ProcessTemplate {
        uri: "mmd:process/C".into(),
        label: "Child".into(),
        description: None,
        process_type: ProcessType::LlmOperations,
        steps: vec![llm_step("mmd:process/C/only", 1, vec![], None)],
        parallel_enabled: false,
        batch: None,
        process_doc: None,
        version: 0,
        derived_from_plan: None,
        ephemeral: false,
        created_at_ms: 1,
        created_by: "tests".into(),
        content_hash: String::new(),
    };
    save_template(&harness, &mut child);
    let mut parent = ProcessTemplate {
        uri: "mmd:process/SP".into(),
        label: "Parent".into(),
        description: None,
        process_type: ProcessType::LlmOperations,
        steps: vec![ProcessStep {
            uri: "mmd:process/SP/sub".into(),
            order: 1,
            label: "Delegate".into(),
            instructions_template: "Delegate about {{data.topic}}.".into(),
            step_type: StepType::Subprocess,
            tools_allowed: vec![],
            wait: None,
            parallel_group: None,
            output_bindings: vec!["reply".into()],
            timeout_ms: None,
            depends_on: vec![],
            subprocess_template: Some("mmd:process/C".into()),
        }],
        parallel_enabled: false,
        batch: None,
        process_doc: None,
        version: 0,
        derived_from_plan: None,
        ephemeral: false,
        created_at_ms: 1,
        created_by: "tests".into(),
        content_hash: String::new(),
    };
    save_template(&harness, &mut parent);
    let instance = harness
        .registry
        .start("mmd:process/SP", None, data(), "tests", None)
        .unwrap();
    let done = harness.registry.run(&instance.uri).await.unwrap();
    assert_eq!(done.state, InstanceState::Completed);
    let child = harness
        .store
        .load_instance(&format!("{}/sub1", instance.uri))
        .unwrap();
    assert_eq!(child.state, InstanceState::Completed);
    assert_eq!(child.depth, 1);
    let executions = harness.store.list_executions(&child.uri).unwrap();
    assert_eq!(executions.len(), 1);
    assert!(executions[0].success);
}

#[tokio::test]
async fn a_subprocess_cycle_fails_the_parent() {
    let harness = harness(vec![], true);
    let mut looping = ProcessTemplate {
        uri: "mmd:process/LOOP".into(),
        label: "Loop".into(),
        description: None,
        process_type: ProcessType::LlmOperations,
        steps: vec![ProcessStep {
            uri: "mmd:process/LOOP/sub".into(),
            order: 1,
            label: "Recurse".into(),
            instructions_template: "Recurse.".into(),
            step_type: StepType::Subprocess,
            tools_allowed: vec![],
            wait: None,
            parallel_group: None,
            output_bindings: vec![],
            timeout_ms: None,
            depends_on: vec![],
            subprocess_template: Some("mmd:process/LOOP".into()),
        }],
        parallel_enabled: false,
        batch: None,
        process_doc: None,
        version: 0,
        derived_from_plan: None,
        ephemeral: false,
        created_at_ms: 1,
        created_by: "tests".into(),
        content_hash: String::new(),
    };
    save_template(&harness, &mut looping);
    let instance = harness
        .registry
        .start("mmd:process/LOOP", None, data(), "tests", None)
        .unwrap();
    let failed = harness.registry.run(&instance.uri).await.unwrap();
    assert_eq!(failed.state, InstanceState::Failed);
    assert!(failed
        .failure
        .as_deref()
        .unwrap_or("")
        .contains("PLAN_STRUCTURE_INVALID"));
}

#[tokio::test]
async fn backend_steps_fail_honestly_and_retry_reruns() {
    let mut backend = template("mmd:process/B", ProcessType::BackendService, false);
    backend.steps = vec![ProcessStep {
        uri: "mmd:process/B/call".into(),
        order: 1,
        label: "Call".into(),
        instructions_template: "Call the backend.".into(),
        step_type: StepType::BackendCall,
        tools_allowed: vec![],
        wait: None,
        parallel_group: None,
        output_bindings: vec![],
        timeout_ms: None,
        depends_on: vec![],
        subprocess_template: None,
    }];
    let harness = harness(vec![], true);
    save_template(&harness, &mut backend);
    let instance = harness
        .registry
        .start("mmd:process/B", None, data(), "tests", None)
        .unwrap();
    let failed = harness.registry.run(&instance.uri).await.unwrap();
    assert_eq!(failed.state, InstanceState::Failed);
    assert!(failed
        .failure
        .as_deref()
        .unwrap_or("")
        .contains("backend_unavailable"));
    let retried = harness.registry.retry_step(&instance.uri, 1).unwrap();
    assert_eq!(retried.state, InstanceState::Running);
    let failed = harness.registry.run(&instance.uri).await.unwrap();
    assert_eq!(failed.state, InstanceState::Failed);
    let reloaded = harness.store.load_instance(&instance.uri).unwrap();
    assert_eq!(reloaded.attempts.get(&1), Some(&2));
}

#[tokio::test]
async fn expired_conversational_instances_fail_on_sweep() {
    let harness = harness(vec![], true);
    let mut saved = template("mmd:process/E", ProcessType::Conversational, false);
    save_template(&harness, &mut saved);
    let instance = harness
        .registry
        .start("mmd:process/E", None, data(), "tests", None)
        .unwrap();
    assert!(instance.expires_at_ms.is_some());
    let report = harness
        .registry
        .sweep(now_ms().saturating_add(2 * 3_600_000))
        .unwrap();
    assert_eq!(report.expired_instances, 1);
    let reloaded = harness.store.load_instance(&instance.uri).unwrap();
    assert_eq!(reloaded.state, InstanceState::Failed);
}

#[tokio::test]
async fn sweep_expires_a_plan_and_emits_an_event() {
    use mm_agentstream::EventType;
    let harness = harness(vec![], true);
    let plan = Plan {
        id: "mmd:plan/01P".into(),
        session_id: "plan-session".into(),
        goal: "Tidy the queue".into(),
        description: None,
        structure: PlanStructure::Flat,
        markdown: String::new(),
        steps: vec![],
        process_uri: None,
        expires_at_ms: Some(1),
        never_expires: false,
        doc_path: None,
        derived_template_uri: None,
        persist_template: false,
        status: PlanStatus::Draft,
        revision: 0,
        created_at_ms: 1,
        updated_at_ms: 1,
    };
    harness.store.save_plan(&plan, 0).unwrap();
    let report = harness.registry.sweep(now_ms()).unwrap();
    assert_eq!(report.expired_plans, 1);
    let reloaded = harness.store.load_plan("mmd:plan/01P").unwrap();
    assert_eq!(reloaded.status, PlanStatus::Expired);
    // Expiry is idempotent: a second sweep changes nothing.
    let again = harness.registry.sweep(now_ms()).unwrap();
    assert_eq!(again.expired_plans, 0);
    let events = harness.events.events("plan-session", 1, None).unwrap();
    assert!(events
        .iter()
        .any(|event| event.event_type == EventType::InternalAction
            && event.data.get("action").and_then(|action| action.as_str())
                == Some("plan_expired")));
}

#[tokio::test]
async fn a_disabled_registry_refuses_new_work() {
    let harness = harness(vec![], false);
    let mut saved = template("mmd:process/D", ProcessType::LlmOperations, false);
    save_template(&harness, &mut saved);
    let error = harness
        .registry
        .start("mmd:process/D", None, data(), "tests", None)
        .unwrap_err();
    assert_eq!(error.code(), "PROCESS_DISABLED");
}

#[tokio::test]
async fn recovery_replays_a_journaled_step_without_rerunning_it() {
    // Only step 2 has a scripted reply: replaying step 1 from the journal is
    // the only way this run can complete.
    let harness = harness(vec![approved("two")], true);
    let mut saved = template("mmd:process/R", ProcessType::LlmOperations, false);
    save_template(&harness, &mut saved);
    let instance = harness
        .registry
        .start("mmd:process/R", None, data(), "tests", None)
        .unwrap();
    // Simulate a crash after journaling step 1 but before advancing.
    let short: String = instance
        .uri
        .rsplit('/')
        .next()
        .unwrap_or("x")
        .chars()
        .take(8)
        .collect::<String>()
        .to_ascii_lowercase();
    harness
        .store
        .save_execution(&StepExecution {
            execution_id: format!("{short}#1#1"),
            instance_uri: instance.uri.clone(),
            step_order: 1,
            step_uri: "mmd:process/R/s1".into(),
            attempt: 1,
            reply_digest: "digest-one".into(),
            bindings: BTreeMap::from([("reply".into(), "one".into())]),
            tokens_in: 1,
            tokens_out: 1,
            duration_ms: 5,
            at_ms: now_ms(),
            success: true,
            error: None,
        })
        .unwrap();
    let resumed = harness.registry.recover("owner-a").await.unwrap();
    assert!(resumed.contains(&instance.uri));
    let done = harness.registry.run(&instance.uri).await.unwrap();
    assert_eq!(done.state, InstanceState::Completed);
    assert_eq!(done.completed_steps, vec![1, 2]);
}

#[tokio::test]
async fn the_builder_produces_a_flat_plan_with_validated_steps() {
    let client: Arc<dyn LlmClient> = Arc::new(MockClient::script(vec![
        ScriptedResponse::text(
            r#"{"plan_type":"flat","complexity":"low","estimated_steps":2,"reasoning":"simple"}"#,
        ),
        ScriptedResponse::text("## One\nDo one.\n## Two\nDo two."),
        ScriptedResponse::text(
            r#"{"steps":[{"order":1,"title":"One"},{"order":2,"title":"Two","deps":[1]}]}"#,
        ),
        ScriptedResponse::text(r#"{"pass":true,"reasoning":"faithful","confidence":0.9}"#),
    ]));
    let builder = PlanBuilder::new(client, "mock-small", 50, 3, 5);
    let draft = builder.build("s", "do the thing", None).await.unwrap();
    assert_eq!(draft.plan_type, PlanType::Flat);
    assert_eq!(draft.steps.len(), 2);
}

#[test]
fn a_plan_compiles_to_a_savable_ephemeral_template() {
    let dir = tempfile::tempdir().unwrap();
    let store = ProcessStore::open(dir.path()).unwrap();
    let plan = Plan {
        id: "mmd:plan/01P".into(),
        session_id: "s".into(),
        goal: "Fix the auth test".into(),
        description: None,
        structure: PlanStructure::Flat,
        markdown: "## One\n## Two".into(),
        steps: vec![
            PlanStepDraft {
                order: 1,
                title: "Reproduce".into(),
                detail: None,
                depth: 0,
                deps: vec![],
            },
            PlanStepDraft {
                order: 2,
                title: "Fix".into(),
                detail: None,
                depth: 0,
                deps: vec![1],
            },
        ],
        process_uri: None,
        expires_at_ms: None,
        never_expires: false,
        doc_path: None,
        derived_template_uri: None,
        persist_template: false,
        status: PlanStatus::Draft,
        revision: 0,
        created_at_ms: 1,
        updated_at_ms: 1,
    };
    let mut template = compile_to_template(&plan, "mmd:process/01T", "tests", 2).unwrap();
    assert!(template.ephemeral);
    store.save_template(&mut template).unwrap();
    assert_eq!(template.version, 1);
    let loaded = store.load_template("mmd:process/01T", None).unwrap();
    assert_eq!(loaded.steps.len(), 2);
}
