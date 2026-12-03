//! The behaviour matrix: every behaviour × every loop/env combo.
//!
//! Cells: `Yoagent+Bashkit` (the first supported production combo),
//! `Yoagent+Container` (Phase 7: same behaviours, OS-isolated backend),
//! `Yoagent+MockEnv`, `MockLoop+Bashkit`, `MockLoop+Container` (Phase 7),
//! `MockLoop+MockEnv` (the mock cells prove the coordinator depends on
//! neither concrete implementation).
//! The LLM is always scripted (`MockClient` behind a real `LlmGateway` —
//! real Agentstream journaling, no network).
//!
//! Phase 7 rule: adding the container cells changed no loop, no
//! coordinator core, and no bashkit file — only this test file, the new
//! backend crate, and serve routing.

use std::sync::Arc;

use mm_agent::{
    AgentLoop, AgentModelResponse, ArtifactStore, ContextService, MockArtifacts, MockContext,
    MockLoop, MockModel, MockPolicy, MockScript, ModelToolCall, PolicyGate, RequiredCapabilities,
    RunId,
};
use mm_agent_runtime::{LoopSelection, RunCoordinator, RunSpec};
use mm_agentstream::{EventStore, LlmGateway};
use mm_core::SessionId;
use mm_llm::{MockClient, ProviderToolCall, ScriptedResponse};
use mm_runtime_bashkit::{BashkitEnvironment, BashkitManager};
use mm_runtime_container::{ContainerEnvironment, ContainerManager, FakeContainerRuntime};
use mm_runtime_environment::{IsolationKind, MockEnvironment, MockManager};
use tokio_util::sync::CancellationToken;

use mm_agent::AgentLoopRegistry;
use mm_agent_runtime::resolve::EnvironmentRegistry;

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

fn mock_services() -> (
    Arc<dyn mm_agent::AgentModelStream>,
    Arc<dyn PolicyGate>,
    Arc<dyn ContextService>,
    Arc<dyn ArtifactStore>,
) {
    (
        Arc::new(MockModel::script(vec![])),
        Arc::new(MockPolicy::allow_all()),
        Arc::new(MockContext),
        Arc::new(MockArtifacts::default()),
    )
}

fn loops(loop_impl: Arc<dyn AgentLoop>) -> AgentLoopRegistry {
    let mut registry = AgentLoopRegistry::new();
    registry.register(loop_impl);
    registry
}

fn mock_envs(tenant: &str, project: &str) -> (EnvironmentRegistry, Arc<MockEnvironment>) {
    let env = Arc::new(MockEnvironment::new());
    let manager = Arc::new(MockManager::scoped(Arc::clone(&env), tenant, project));
    let mut registry = EnvironmentRegistry::new();
    registry.register("mock", manager);
    (registry, env)
}

fn bashkit_envs(tenant: &str, project: &str) -> EnvironmentRegistry {
    let backend = Arc::new(BashkitEnvironment::new());
    let manager = Arc::new(BashkitManager::new(backend, tenant, project));
    let mut registry = EnvironmentRegistry::new();
    registry.register("bashkit", manager);
    registry
}

/// Container cell: the fake runtime emulates the container lifecycle, so the
/// matrix proves registry routing + backend translation without a daemon.
/// The returned `_dir` must stay alive for the whole test (workspaces live
/// under it); `_runtime` exposes lifecycle assertions.
fn container_envs(
    tenant: &str,
    project: &str,
) -> (
    EnvironmentRegistry,
    Arc<FakeContainerRuntime>,
    tempfile::TempDir,
) {
    let dir = tempfile::TempDir::new().unwrap();
    let runtime = Arc::new(FakeContainerRuntime::new());
    let backend = Arc::new(ContainerEnvironment::new(
        runtime.clone(),
        "debian:stable-slim",
        dir.path().to_path_buf(),
    ));
    let manager = Arc::new(ContainerManager::new(backend, tenant, project));
    let mut registry = EnvironmentRegistry::new();
    registry.register("container", manager);
    (registry, runtime, dir)
}

fn yoagent_loop(script: Vec<ScriptedResponse>) -> (Arc<dyn AgentLoop>, tempfile::TempDir) {
    let dir = tempfile::TempDir::new().unwrap();
    let store = Arc::new(EventStore::new(dir.path()).unwrap());
    let gateway = Arc::new(LlmGateway::new(Arc::new(MockClient::script(script)), store));
    (Arc::new(mm_agent_yoagent::YoagentLoop::new(gateway)), dir)
}

fn mock_loop(script: MockScript) -> Arc<dyn AgentLoop> {
    Arc::new(MockLoop::script(script))
}

fn spec(run_tag: &str, session_tag: &str, loop_id: &str, backend: &str) -> RunSpec {
    let mut spec = RunSpec::new(
        RunId::new(format!("run-{run_tag}")),
        SessionId::new(format!("session-{session_tag}")),
        "t",
        "p",
        "Do the thing.",
        loop_id,
        backend,
    );
    // The container boundary is a mounted workspace; memory backing has no
    // reviewed adapter there and the backend refuses it.
    if backend == "container" {
        spec.filesystem.kind = mm_runtime_environment::FilesystemKind::Mounted;
    }
    spec
}

fn coordinator(loop_impl: Arc<dyn AgentLoop>, envs: EnvironmentRegistry) -> RunCoordinator {
    let (model, policy, context, artifacts) = mock_services();
    RunCoordinator::new(loops(loop_impl), envs, model, policy, context, artifacts)
}

fn yoagent_tool_call(id: &str, command: &str) -> ScriptedResponse {
    ScriptedResponse::text("working").with_tool_calls(vec![ProviderToolCall {
        id: id.into(),
        name: "bash".into(),
        arguments: format!(r#"{{"command":{command:?}}}"#),
    }])
}

fn mock_tool_call(id: &str, command: &str) -> AgentModelResponse {
    AgentModelResponse {
        text: "working".into(),
        reasoning: None,
        tool_calls: vec![ModelToolCall {
            id: id.into(),
            name: "bash".into(),
            arguments: serde_json::json!({"command": command}),
        }],
        finish_reason: "tool_calls".into(),
        tokens_in: 10,
        tokens_out: 5,
    }
}

// ---------------------------------------------------------------------------
// Coordinator-owned invariants (must hold in every cell)
// ---------------------------------------------------------------------------

fn assert_record_sound(
    outcome: &mm_agent_runtime::RunOutcome,
    loop_id: &str,
    backend: &str,
    expected_isolation: IsolationKind,
) {
    let record = &outcome.record;
    assert_eq!(record.loop_id, loop_id);
    assert_eq!(record.env_backend, backend);
    assert!(record.env_instance.is_some());
    assert_eq!(record.isolation.kind, expected_isolation);
    assert!(record.prompt_ref.starts_with("mm-agent-runtime:v1:"));
    assert_eq!(record.tool_registry_revision, "v1:bash:1");
    assert!(
        !record.model_request_ids.is_empty(),
        "trace must join model calls"
    );
    // Monotonic seq from 0.
    for (index, event) in outcome.events.iter().enumerate() {
        assert_eq!(event.seq, index as u64, "event seq must be monotonic");
    }
    // Correlation present where the vocabulary requires it.
    for event in &outcome.events {
        use mm_agent::AgentEventKind as K;
        match event.kind {
            K::ToolCallRequested
            | K::ToolCallAuthorized
            | K::ToolCallDenied
            | K::ToolCallStarted
            | K::ToolCallProgress
            | K::ToolCallCompleted
            | K::ToolCallFailed => assert!(
                event.tool_call_id.is_some(),
                "{:?} needs a tool_call_id",
                event.kind
            ),
            K::ModelRequestStarted | K::AssistantMessage => assert!(
                event.model_request_id.is_some(),
                "{:?} needs a model_request_id",
                event.kind
            ),
            _ => {}
        }
    }
}

// ---------------------------------------------------------------------------
// Behaviours (each runs against every cell)
// ---------------------------------------------------------------------------

async fn behaviour_normal_completion(
    loop_impl: Arc<dyn AgentLoop>,
    envs: EnvironmentRegistry,
    loop_id: &str,
    backend: &str,
) {
    let yoagent = loop_id == "yoagent";
    let tag = format!("normal-{loop_id}-{backend}");
    let coordinator = coordinator(loop_impl, envs);
    let outcome = coordinator
        .run(spec(&tag, &tag, loop_id, backend), CancellationToken::new())
        .await
        .unwrap();
    if yoagent {
        assert_eq!(
            outcome.result.termination,
            mm_agent::TerminationReason::ModelStop
        );
    } else {
        assert_eq!(
            outcome.result.termination,
            mm_agent::TerminationReason::Completed
        );
    }
    // Both backends are shell-capable: same contract, different boundary.
    let expected_isolation = if backend == "container" {
        IsolationKind::Container
    } else {
        IsolationKind::InProcessVirtual
    };
    assert_record_sound(&outcome, loop_id, backend, expected_isolation);
}

async fn behaviour_multi_iteration_tool_use(
    loop_impl: Arc<dyn AgentLoop>,
    envs: EnvironmentRegistry,
    yoagent: bool,
    backend: &str,
) {
    let coordinator = coordinator(loop_impl, envs);
    let mut run_spec = spec(
        &format!("multi-{backend}"),
        &format!("multi-{backend}"),
        if yoagent { "yoagent" } else { "mock" },
        backend,
    );
    run_spec.task = "List files twice.".into();
    let outcome = coordinator
        .run(run_spec, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(
        outcome.result.tool_summary.total, 2,
        "two tool calls expected"
    );
    assert_eq!(outcome.result.tool_summary.succeeded, 2);
    assert_eq!(outcome.result.tool_summary.failed, 0);
}

async fn behaviour_mixed_text_and_tool(
    loop_impl: Arc<dyn AgentLoop>,
    envs: EnvironmentRegistry,
    yoagent: bool,
    backend: &str,
) {
    let coordinator = coordinator(loop_impl, envs);
    let mut run_spec = spec(
        &format!("mixed-{backend}"),
        &format!("mixed-{backend}"),
        if yoagent { "yoagent" } else { "mock" },
        backend,
    );
    run_spec.task = "Say hi and list.".into();
    let outcome = coordinator
        .run(run_spec, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(outcome.result.tool_summary.total, 1);
    assert_eq!(outcome.result.tool_summary.succeeded, 1);
    // The assistant text around the tool call survives.
    let has_text = outcome
        .result
        .messages
        .iter()
        .any(|message| !message.text_content(false).is_empty());
    assert!(has_text, "mixed text must survive the round trip");
}

async fn behaviour_unknown_tool(
    loop_impl: Arc<dyn AgentLoop>,
    envs: EnvironmentRegistry,
    yoagent: bool,
    backend: &str,
) {
    let coordinator = coordinator(loop_impl, envs);
    let mut run_spec = spec(
        &format!("unknown-{backend}"),
        &format!("unknown-{backend}"),
        if yoagent { "yoagent" } else { "mock" },
        backend,
    );
    run_spec.task = "Use the nope tool.".into();
    let outcome = coordinator
        .run(run_spec, CancellationToken::new())
        .await
        .unwrap();
    // Unknown tools are model-visible failures; the run continues.
    assert_eq!(
        outcome.result.tool_summary.failed, 1,
        "unknown tool must fail distinctly"
    );
    assert_eq!(outcome.result.tool_summary.succeeded, 0);
}

async fn behaviour_denied_tool(
    loop_impl: Arc<dyn AgentLoop>,
    envs: EnvironmentRegistry,
    backend: &str,
    loop_id: &str,
) {
    let (model, _, context, artifacts) = mock_services();
    let policy: Arc<dyn PolicyGate> = Arc::new(MockPolicy::deny(vec!["bash".into()]));
    let coordinator =
        RunCoordinator::new(loops(loop_impl), envs, model, policy, context, artifacts);
    let outcome = coordinator
        .run(
            spec(
                &format!("denied-{backend}"),
                &format!("denied-{backend}"),
                loop_id,
                backend,
            ),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    // Both scripted calls are denied and counted; the run continues past
    // each denial instead of aborting.
    assert_eq!(
        outcome.result.tool_summary.denied, 2,
        "denials must be counted"
    );
    assert_eq!(outcome.result.tool_summary.succeeded, 0);
}

async fn behaviour_iteration_budget(
    loop_impl: Arc<dyn AgentLoop>,
    envs: EnvironmentRegistry,
    yoagent: bool,
    backend: &str,
) {
    let coordinator = coordinator(loop_impl, envs);
    let mut run_spec = spec(
        &format!("budget-{backend}"),
        &format!("budget-{backend}"),
        if yoagent { "yoagent" } else { "mock" },
        backend,
    );
    run_spec.limits.max_iterations = 1;
    let outcome = coordinator
        .run(run_spec, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(
        outcome.result.termination,
        mm_agent::TerminationReason::MaxIterations
    );
}

async fn behaviour_pre_cancelled(
    loop_impl: Arc<dyn AgentLoop>,
    envs: EnvironmentRegistry,
    yoagent: bool,
    backend: &str,
) {
    let coordinator = coordinator(loop_impl, envs);
    let cancel = CancellationToken::new();
    cancel.cancel();
    let outcome = coordinator
        .run(
            spec(
                &format!("cancel-{backend}"),
                &format!("cancel-{backend}"),
                if yoagent { "yoagent" } else { "mock" },
                backend,
            ),
            cancel,
        )
        .await
        .unwrap();
    assert_eq!(
        outcome.result.termination,
        mm_agent::TerminationReason::Cancelled
    );
}

// ---------------------------------------------------------------------------
// Cells
// ---------------------------------------------------------------------------

/// Build the script pair for a behaviour: (yoagent script, mock script).
fn three_iteration_scripts() -> (Vec<ScriptedResponse>, MockScript) {
    let yoagent = vec![
        yoagent_tool_call("c1", "echo one"),
        yoagent_tool_call("c2", "echo two"),
        ScriptedResponse::text("all done"),
    ];
    let mock = MockScript {
        model_responses: vec![
            mock_tool_call("c1", "echo one"),
            mock_tool_call("c2", "echo two"),
            AgentModelResponse::text("all done"),
        ],
        tool_results: Default::default(),
        default_tool_result: mm_agent::ToolResult {
            tool_call_id: String::new(),
            ok: true,
            payload: serde_json::json!({"stdout": "", "exit_status": 0}),
            error: None,
            log: None,
        },
        termination: mm_agent::TerminationReason::Completed,
    };
    (yoagent, mock)
}

fn mixed_scripts() -> (Vec<ScriptedResponse>, MockScript) {
    let yoagent = vec![
        yoagent_tool_call("c1", "echo hi"),
        ScriptedResponse::text("done"),
    ];
    let mock = {
        let mut response = mock_tool_call("c1", "echo hi");
        response.text = "saying hi and listing".into();
        MockScript {
            model_responses: vec![response, AgentModelResponse::text("done")],
            tool_results: Default::default(),
            default_tool_result: mm_agent::ToolResult {
                tool_call_id: String::new(),
                ok: true,
                payload: serde_json::json!({"stdout": "", "exit_status": 0}),
                error: None,
                log: None,
            },
            termination: mm_agent::TerminationReason::Completed,
        }
    };
    (yoagent, mock)
}

fn unknown_tool_scripts() -> (Vec<ScriptedResponse>, MockScript) {
    let yoagent = vec![
        ScriptedResponse::text("using nope").with_tool_calls(vec![ProviderToolCall {
            id: "c1".into(),
            name: "nope".into(),
            arguments: r#"{}"#.into(),
        }]),
        ScriptedResponse::text("done"),
    ];
    let mock = MockScript {
        model_responses: vec![
            AgentModelResponse {
                text: "using nope".into(),
                reasoning: None,
                tool_calls: vec![ModelToolCall {
                    id: "c1".into(),
                    name: "nope".into(),
                    arguments: serde_json::json!({}),
                }],
                finish_reason: "tool_calls".into(),
                tokens_in: 10,
                tokens_out: 5,
            },
            AgentModelResponse::text("done"),
        ],
        tool_results: Default::default(),
        default_tool_result: mm_agent::ToolResult {
            tool_call_id: String::new(),
            ok: true,
            payload: serde_json::json!({}),
            error: None,
            log: None,
        },
        termination: mm_agent::TerminationReason::Completed,
    };
    (yoagent, mock)
}

// -- Cell: MockLoop + MockEnv --

#[tokio::test]
async fn mock_loop_mock_env_normal_completion() {
    let (envs, _env) = mock_envs("t", "p");
    behaviour_normal_completion(mock_loop(MockScript::done()), envs, "mock", "mock").await;
}

#[tokio::test]
async fn mock_loop_mock_env_multi_iteration() {
    let (_, mock) = three_iteration_scripts();
    let (envs, _env) = mock_envs("t", "p");
    behaviour_multi_iteration_tool_use(mock_loop(mock), envs, false, "mock").await;
}

#[tokio::test]
async fn mock_loop_mock_env_mixed_text_and_tool() {
    let (_, mock) = mixed_scripts();
    let (envs, _env) = mock_envs("t", "p");
    behaviour_mixed_text_and_tool(mock_loop(mock), envs, false, "mock").await;
}

#[tokio::test]
async fn mock_loop_mock_env_unknown_tool() {
    let (_, mock) = unknown_tool_scripts();
    let (envs, _env) = mock_envs("t", "p");
    behaviour_unknown_tool(mock_loop(mock), envs, false, "mock").await;
}

#[tokio::test]
async fn mock_loop_mock_env_denied_tool() {
    let (_, mock) = three_iteration_scripts();
    let (envs, _env) = mock_envs("t", "p");
    behaviour_denied_tool(mock_loop(mock), envs, "mock", "mock").await;
}

#[tokio::test]
async fn mock_loop_mock_env_iteration_budget() {
    let (_, mock) = three_iteration_scripts();
    let (envs, _env) = mock_envs("t", "p");
    behaviour_iteration_budget(mock_loop(mock), envs, false, "mock").await;
}

#[tokio::test]
async fn mock_loop_mock_env_pre_cancelled() {
    let (envs, _env) = mock_envs("t", "p");
    behaviour_pre_cancelled(mock_loop(MockScript::done()), envs, false, "mock").await;
}

// -- Cell: MockLoop + Bashkit --

#[tokio::test]
async fn mock_loop_bashkit_normal_completion() {
    behaviour_normal_completion(
        mock_loop(MockScript::done()),
        bashkit_envs("t", "p"),
        "mock",
        "bashkit",
    )
    .await;
}

#[tokio::test]
async fn mock_loop_bashkit_multi_iteration() {
    let (_, mock) = three_iteration_scripts();
    behaviour_multi_iteration_tool_use(mock_loop(mock), bashkit_envs("t", "p"), false, "bashkit")
        .await;
}

#[tokio::test]
async fn mock_loop_bashkit_mixed_text_and_tool() {
    let (_, mock) = mixed_scripts();
    behaviour_mixed_text_and_tool(mock_loop(mock), bashkit_envs("t", "p"), false, "bashkit").await;
}

#[tokio::test]
async fn mock_loop_bashkit_unknown_tool() {
    let (_, mock) = unknown_tool_scripts();
    behaviour_unknown_tool(mock_loop(mock), bashkit_envs("t", "p"), false, "bashkit").await;
}

#[tokio::test]
async fn mock_loop_bashkit_denied_tool() {
    let (_, mock) = three_iteration_scripts();
    behaviour_denied_tool(mock_loop(mock), bashkit_envs("t", "p"), "bashkit", "mock").await;
}

#[tokio::test]
async fn mock_loop_bashkit_iteration_budget() {
    let (_, mock) = three_iteration_scripts();
    behaviour_iteration_budget(mock_loop(mock), bashkit_envs("t", "p"), false, "bashkit").await;
}

#[tokio::test]
async fn mock_loop_bashkit_pre_cancelled() {
    behaviour_pre_cancelled(
        mock_loop(MockScript::done()),
        bashkit_envs("t", "p"),
        false,
        "bashkit",
    )
    .await;
}

// -- Cell: Yoagent + MockEnv --

#[tokio::test]
async fn yoagent_mock_env_normal_completion() {
    let (yoagent, _dir) = yoagent_loop(vec![ScriptedResponse::text("done")]);
    let (envs, _env) = mock_envs("t", "p");
    behaviour_normal_completion(yoagent, envs, "yoagent", "mock").await;
}

#[tokio::test]
async fn yoagent_mock_env_multi_iteration() {
    let (yoagent_script, _) = three_iteration_scripts();
    let (yoagent, _dir) = yoagent_loop(yoagent_script);
    let (envs, _env) = mock_envs("t", "p");
    behaviour_multi_iteration_tool_use(yoagent, envs, true, "mock").await;
}

#[tokio::test]
async fn yoagent_mock_env_mixed_text_and_tool() {
    let (yoagent_script, _) = mixed_scripts();
    let (yoagent, _dir) = yoagent_loop(yoagent_script);
    let (envs, _env) = mock_envs("t", "p");
    behaviour_mixed_text_and_tool(yoagent, envs, true, "mock").await;
}

#[tokio::test]
async fn yoagent_mock_env_unknown_tool() {
    let (yoagent_script, _) = unknown_tool_scripts();
    let (yoagent, _dir) = yoagent_loop(yoagent_script);
    let (envs, _env) = mock_envs("t", "p");
    behaviour_unknown_tool(yoagent, envs, true, "mock").await;
}

#[tokio::test]
async fn yoagent_mock_env_denied_tool() {
    let (yoagent_script, _) = three_iteration_scripts();
    let (yoagent, _dir) = yoagent_loop(yoagent_script);
    let (envs, _env) = mock_envs("t", "p");
    behaviour_denied_tool(yoagent, envs, "mock", "yoagent").await;
}

#[tokio::test]
async fn yoagent_mock_env_iteration_budget() {
    let (yoagent_script, _) = three_iteration_scripts();
    let (yoagent, _dir) = yoagent_loop(yoagent_script);
    let (envs, _env) = mock_envs("t", "p");
    behaviour_iteration_budget(yoagent, envs, true, "mock").await;
}

#[tokio::test]
async fn yoagent_mock_env_pre_cancelled() {
    let (yoagent, _dir) = yoagent_loop(vec![ScriptedResponse::text("done")]);
    let (envs, _env) = mock_envs("t", "p");
    behaviour_pre_cancelled(yoagent, envs, true, "mock").await;
}

#[tokio::test]
async fn yoagent_mock_env_provider_failure() {
    let (yoagent, _dir) = yoagent_loop(vec![ScriptedResponse::failing("gateway is down")]);
    let (envs, _env) = mock_envs("t", "p");
    let coordinator = coordinator(yoagent, envs);
    let outcome = coordinator
        .run(
            spec("provider", "provider", "yoagent", "mock"),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    // The loop maps provider errors to its own terminal result, so the
    // coordinator records the reason without an error detail.
    assert_eq!(
        outcome.result.termination,
        mm_agent::TerminationReason::ProviderFailure
    );
}

// -- Cell: MockLoop + Container (Phase 7: registry routing proof) --

#[tokio::test]
async fn mock_loop_container_normal_completion() {
    let (envs, _runtime, _dir) = container_envs("t", "p");
    behaviour_normal_completion(mock_loop(MockScript::done()), envs, "mock", "container").await;
}

#[tokio::test]
async fn mock_loop_container_multi_iteration() {
    let (_, mock) = three_iteration_scripts();
    let (envs, _runtime, _dir) = container_envs("t", "p");
    behaviour_multi_iteration_tool_use(mock_loop(mock), envs, false, "container").await;
}

#[tokio::test]
async fn mock_loop_container_mixed_text_and_tool() {
    let (_, mock) = mixed_scripts();
    let (envs, _runtime, _dir) = container_envs("t", "p");
    behaviour_mixed_text_and_tool(mock_loop(mock), envs, false, "container").await;
}

#[tokio::test]
async fn mock_loop_container_unknown_tool() {
    let (_, mock) = unknown_tool_scripts();
    let (envs, _runtime, _dir) = container_envs("t", "p");
    behaviour_unknown_tool(mock_loop(mock), envs, false, "container").await;
}

#[tokio::test]
async fn mock_loop_container_denied_tool() {
    let (_, mock) = three_iteration_scripts();
    let (envs, _runtime, _dir) = container_envs("t", "p");
    behaviour_denied_tool(mock_loop(mock), envs, "container", "mock").await;
}

#[tokio::test]
async fn mock_loop_container_iteration_budget() {
    let (_, mock) = three_iteration_scripts();
    let (envs, _runtime, _dir) = container_envs("t", "p");
    behaviour_iteration_budget(mock_loop(mock), envs, false, "container").await;
}

#[tokio::test]
async fn mock_loop_container_pre_cancelled() {
    let (envs, _runtime, _dir) = container_envs("t", "p");
    behaviour_pre_cancelled(mock_loop(MockScript::done()), envs, false, "container").await;
}

// -- Cell: Yoagent + Bashkit (first supported production combo) --

#[tokio::test]
async fn yoagent_bashkit_normal_completion() {
    let (yoagent, _dir) = yoagent_loop(vec![ScriptedResponse::text("done")]);
    behaviour_normal_completion(yoagent, bashkit_envs("t", "p"), "yoagent", "bashkit").await;
}

#[tokio::test]
async fn yoagent_bashkit_multi_iteration() {
    let (yoagent_script, _) = three_iteration_scripts();
    let (yoagent, _dir) = yoagent_loop(yoagent_script);
    behaviour_multi_iteration_tool_use(yoagent, bashkit_envs("t", "p"), true, "bashkit").await;
}

#[tokio::test]
async fn yoagent_bashkit_mixed_text_and_tool() {
    let (yoagent_script, _) = mixed_scripts();
    let (yoagent, _dir) = yoagent_loop(yoagent_script);
    behaviour_mixed_text_and_tool(yoagent, bashkit_envs("t", "p"), true, "bashkit").await;
}

#[tokio::test]
async fn yoagent_bashkit_unknown_tool() {
    let (yoagent_script, _) = unknown_tool_scripts();
    let (yoagent, _dir) = yoagent_loop(yoagent_script);
    behaviour_unknown_tool(yoagent, bashkit_envs("t", "p"), true, "bashkit").await;
}

#[tokio::test]
async fn yoagent_bashkit_denied_tool() {
    let (yoagent_script, _) = three_iteration_scripts();
    let (yoagent, _dir) = yoagent_loop(yoagent_script);
    behaviour_denied_tool(yoagent, bashkit_envs("t", "p"), "bashkit", "yoagent").await;
}

#[tokio::test]
async fn yoagent_bashkit_iteration_budget() {
    let (yoagent_script, _) = three_iteration_scripts();
    let (yoagent, _dir) = yoagent_loop(yoagent_script);
    behaviour_iteration_budget(yoagent, bashkit_envs("t", "p"), true, "bashkit").await;
}

#[tokio::test]
async fn yoagent_bashkit_pre_cancelled() {
    let (yoagent, _dir) = yoagent_loop(vec![ScriptedResponse::text("done")]);
    behaviour_pre_cancelled(yoagent, bashkit_envs("t", "p"), true, "bashkit").await;
}

// -- Cell: Yoagent + Container (Phase 7: same behaviours, OS boundary) --

#[tokio::test]
async fn yoagent_container_normal_completion() {
    let (yoagent, _dir) = yoagent_loop(vec![ScriptedResponse::text("done")]);
    let (envs, _runtime, _container_dir) = container_envs("t", "p");
    behaviour_normal_completion(yoagent, envs, "yoagent", "container").await;
}

#[tokio::test]
async fn yoagent_container_multi_iteration() {
    let (yoagent_script, _) = three_iteration_scripts();
    let (yoagent, _dir) = yoagent_loop(yoagent_script);
    let (envs, _runtime, _container_dir) = container_envs("t", "p");
    behaviour_multi_iteration_tool_use(yoagent, envs, true, "container").await;
}

#[tokio::test]
async fn yoagent_container_mixed_text_and_tool() {
    let (yoagent_script, _) = mixed_scripts();
    let (yoagent, _dir) = yoagent_loop(yoagent_script);
    let (envs, _runtime, _container_dir) = container_envs("t", "p");
    behaviour_mixed_text_and_tool(yoagent, envs, true, "container").await;
}

#[tokio::test]
async fn yoagent_container_unknown_tool() {
    let (yoagent_script, _) = unknown_tool_scripts();
    let (yoagent, _dir) = yoagent_loop(yoagent_script);
    let (envs, _runtime, _container_dir) = container_envs("t", "p");
    behaviour_unknown_tool(yoagent, envs, true, "container").await;
}

#[tokio::test]
async fn yoagent_container_denied_tool() {
    let (yoagent_script, _) = three_iteration_scripts();
    let (yoagent, _dir) = yoagent_loop(yoagent_script);
    let (envs, _runtime, _container_dir) = container_envs("t", "p");
    behaviour_denied_tool(yoagent, envs, "container", "yoagent").await;
}

#[tokio::test]
async fn yoagent_container_iteration_budget() {
    let (yoagent_script, _) = three_iteration_scripts();
    let (yoagent, _dir) = yoagent_loop(yoagent_script);
    let (envs, _runtime, _container_dir) = container_envs("t", "p");
    behaviour_iteration_budget(yoagent, envs, true, "container").await;
}

#[tokio::test]
async fn yoagent_container_pre_cancelled() {
    let (yoagent, _dir) = yoagent_loop(vec![ScriptedResponse::text("done")]);
    let (envs, _runtime, _container_dir) = container_envs("t", "p");
    behaviour_pre_cancelled(yoagent, envs, true, "container").await;
}

#[tokio::test]
async fn yoagent_container_provider_failure() {
    let (yoagent, _dir) = yoagent_loop(vec![ScriptedResponse::failing("gateway is down")]);
    let (envs, _runtime, _container_dir) = container_envs("t", "p");
    let coordinator = coordinator(yoagent, envs);
    let outcome = coordinator
        .run(
            spec("provider", "provider", "yoagent", "container"),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(
        outcome.result.termination,
        mm_agent::TerminationReason::ProviderFailure
    );
}

#[tokio::test]
async fn container_lifecycle_is_emulated_not_daemon() {
    // The matrix cells above prove routing; this pins what the fake is:
    // lifecycle calls recorded, OS isolation honestly disclaimed.
    let (yoagent, _dir) = yoagent_loop(vec![ScriptedResponse::text("done")]);
    let (envs, runtime, _container_dir) = container_envs("t", "p");
    let coordinator = coordinator(yoagent, envs);
    let outcome = coordinator
        .run(
            spec("lifecycle", "lifecycle", "yoagent", "container"),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(runtime.created_count(), 1);
    assert!(runtime.all_network_none());
    assert_eq!(outcome.record.isolation.kind, IsolationKind::Container);
    assert!(outcome.record.isolation.audit_note.contains("fake-test"));
}

#[tokio::test]
async fn yoagent_bashkit_provider_failure() {
    let (yoagent, _dir) = yoagent_loop(vec![ScriptedResponse::failing("gateway is down")]);
    let coordinator = coordinator(yoagent, bashkit_envs("t", "p"));
    let outcome = coordinator
        .run(
            spec("provider", "provider", "yoagent", "bashkit"),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(
        outcome.result.termination,
        mm_agent::TerminationReason::ProviderFailure
    );
}

// ---------------------------------------------------------------------------
// Capability matrix: unsupported combos fail explicitly
// ---------------------------------------------------------------------------

#[tokio::test]
async fn unknown_loop_id_is_unsupported() {
    let (envs, _env) = mock_envs("t", "p");
    let coordinator = coordinator(mock_loop(MockScript::done()), envs);
    let mut run_spec = spec("x", "x", "nope", "mock");
    run_spec.loop_sel = LoopSelection {
        loop_id: "nope".into(),
        required: RequiredCapabilities::default(),
    };
    let error = coordinator
        .run(run_spec, CancellationToken::new())
        .await
        .unwrap_err();
    assert!(matches!(
        error,
        mm_agent_runtime::CoordinatorError::Unsupported(_)
    ));
    assert!(error.to_string().contains("nope"));
}

#[tokio::test]
async fn unknown_backend_is_unsupported() {
    let (envs, _env) = mock_envs("t", "p");
    let coordinator = coordinator(mock_loop(MockScript::done()), envs);
    let error = coordinator
        .run(
            spec("x", "x", "mock", "container"),
            CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(matches!(
        error,
        mm_agent_runtime::CoordinatorError::Unsupported(_)
    ));
}

#[tokio::test]
async fn parallel_requirement_rejects_sequential_loops() {
    let (envs, _env) = mock_envs("t", "p");
    let coordinator = coordinator(mock_loop(MockScript::done()), envs);
    let mut run_spec = spec("x", "x", "mock", "mock");
    run_spec.loop_sel.required.parallel_tools = true;
    let error = coordinator
        .run(run_spec, CancellationToken::new())
        .await
        .unwrap_err();
    assert!(matches!(
        error,
        mm_agent_runtime::CoordinatorError::Unsupported(_)
    ));
    assert!(error.to_string().contains("parallel_tools"));
}
