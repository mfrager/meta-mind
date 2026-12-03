//! Coordinator properties: retention, fan-out budgets, idempotency,
//! wall-clock, checks, and the no-concrete-types source gates.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use mm_agent::{
    AgentLoop, AgentLoopRegistry, AgentModelResponse, AgentModelStream, AgentRunServices,
    ArtifactStore, ContextService, EnvRetention, MockArtifacts, MockContext, MockLoop, MockModel,
    MockPolicy, MockScript, PolicyGate, RunId, ToolCall,
};
use mm_agent_runtime::resolve::EnvironmentRegistry;
use mm_agent_runtime::{CompletionCheck, RunCoordinator, RunSpec};
use mm_core::SessionId;
use mm_runtime_bashkit::{BashkitEnvironment, BashkitManager};
use mm_runtime_environment::{
    EnvironmentHandle, EnvironmentManager, ExecutionRequest, ExecutionResult, MockEnvironment,
    MockManager, RuntimeEnvironment,
};
use tokio_util::sync::CancellationToken;

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

fn services() -> (
    Arc<dyn AgentModelStream>,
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

fn mock_envs(tenant: &str, project: &str) -> EnvironmentRegistry {
    let env = Arc::new(MockEnvironment::new());
    let mut registry = EnvironmentRegistry::new();
    registry.register("mock", Arc::new(MockManager::scoped(env, tenant, project)));
    registry
}

fn bashkit_envs(tenant: &str, project: &str) -> EnvironmentRegistry {
    let backend = Arc::new(BashkitEnvironment::new());
    let mut registry = EnvironmentRegistry::new();
    registry.register(
        "bashkit",
        Arc::new(BashkitManager::new(backend, tenant, project)),
    );
    registry
}

fn coordinator(loop_impl: Arc<dyn AgentLoop>, envs: EnvironmentRegistry) -> RunCoordinator {
    let (model, policy, context, artifacts) = services();
    RunCoordinator::new(loops(loop_impl), envs, model, policy, context, artifacts)
}

fn spec(run_tag: &str, session_tag: &str, loop_id: &str, backend: &str) -> RunSpec {
    RunSpec::new(
        RunId::new(format!("run-{run_tag}")),
        SessionId::new(format!("session-{session_tag}")),
        "t",
        "p",
        "Do the thing.",
        loop_id,
        backend,
    )
}

// ---------------------------------------------------------------------------
// Retention
// ---------------------------------------------------------------------------

#[tokio::test]
async fn ephemeral_environments_are_destroyed() {
    let env = Arc::new(MockEnvironment::new());
    let mut envs = EnvironmentRegistry::new();
    envs.register(
        "mock",
        Arc::new(MockManager::scoped(Arc::clone(&env), "t", "p")),
    );
    let coordinator = coordinator(Arc::new(MockLoop::script(MockScript::done())), envs);
    let outcome = coordinator
        .run(spec("eph", "eph", "mock", "mock"), CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(
        outcome.result.termination,
        mm_agent::TerminationReason::Completed
    );
    // The instance is gone: direct execution fails.
    let handle = EnvironmentHandle {
        backend: "mock".into(),
        instance: outcome
            .record
            .env_instance
            .as_deref()
            .map(mm_runtime_environment::EnvironmentId::new)
            .unwrap(),
        tenant: "t".into(),
        project: "p".into(),
        session_id: None,
        run_id: None,
        state: mm_runtime_environment::LifecycleState::Ready,
    };
    let error = env
        .execute(
            &handle,
            ExecutionRequest::new("echo hi", "probe"),
            CancellationToken::new(),
        )
        .await
        .unwrap_err();
    // Backends retire handles differently (bashkit removes the instance →
    // NotFound; the mock marks it stopped → Conflict). Either way the
    // handle is dead: no reuse after stop.
    assert!(
        matches!(
            error,
            mm_runtime_environment::EnvironmentError::NotFound(_)
                | mm_runtime_environment::EnvironmentError::Conflict(_)
        ),
        "{error}"
    );
}

#[tokio::test]
async fn session_environments_reuse_within_the_session() {
    let coordinator = coordinator(
        Arc::new(MockLoop::script(MockScript::done())),
        mock_envs("t", "p"),
    );
    // Seed the session cache with an explicit session run, then reuse it.
    let mut seed_spec = spec("seed", "same-session", "mock", "mock");
    seed_spec.env_sel = mm_agent_runtime::EnvSelection {
        backend: "mock".into(),
        retention: EnvRetention::Session,
    };
    let seed = coordinator
        .run(seed_spec, CancellationToken::new())
        .await
        .unwrap();
    let mut second_spec = spec("s2", "same-session", "mock", "mock");
    second_spec.env_sel = mm_agent_runtime::EnvSelection {
        backend: "mock".into(),
        retention: EnvRetention::Session,
    };
    let second = coordinator
        .run(second_spec, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(seed.record.env_instance, second.record.env_instance);

    // The session env survives between runs (mock exports persist).
    coordinator
        .cleanup_session("mock", "session-same-session")
        .await
        .unwrap();
}

#[tokio::test]
async fn named_workspaces_persist_across_runs() {
    let coordinator = coordinator(
        Arc::new(MockLoop::script(MockScript::done())),
        bashkit_envs("t", "p"),
    );
    let mut first_spec = spec("n1", "n1", "mock", "bashkit");
    first_spec.env_sel = mm_agent_runtime::EnvSelection {
        backend: "bashkit".into(),
        retention: EnvRetention::NamedWorkspace("ws-keep".into()),
    };
    let first = coordinator
        .run(first_spec, CancellationToken::new())
        .await
        .unwrap();
    let mut second_spec = spec("n2", "n2", "mock", "bashkit");
    second_spec.env_sel = mm_agent_runtime::EnvSelection {
        backend: "bashkit".into(),
        retention: EnvRetention::NamedWorkspace("ws-keep".into()),
    };
    let second = coordinator
        .run(second_spec, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(first.record.env_instance, second.record.env_instance);
}

#[tokio::test]
async fn cross_project_runs_are_denied_end_to_end() {
    // The bashkit manager enforces scope (the mock manager leniently
    // rewrites config scope to its own — mock-only behaviour).
    let coordinator = coordinator(
        Arc::new(MockLoop::script(MockScript::done())),
        bashkit_envs("t", "p"),
    );
    let mut run_spec = spec("x", "x", "mock", "bashkit");
    run_spec.project = "other".into();
    let error = coordinator
        .run(run_spec, CancellationToken::new())
        .await
        .unwrap_err();
    assert!(
        matches!(error, mm_agent_runtime::CoordinatorError::Env(_)),
        "{error}"
    );
    assert!(error.to_string().contains("Denied") || error.to_string().contains("denied"));
}

// ---------------------------------------------------------------------------
// Budget fan-out: many small calls still exhaust the session budget
// ---------------------------------------------------------------------------

#[tokio::test]
async fn fan_out_trips_the_session_budget() {
    // 100 tiny tool calls against a 40-command session budget: each
    // coordinator dispatch burns several interpreter commands (cd prefix +
    // the call itself), so the session budget — not the 200-call tool
    // budget — ends the run.
    let mut responses = Vec::new();
    for i in 0..100 {
        responses.push(AgentModelResponse {
            text: "working".into(),
            reasoning: None,
            tool_calls: vec![mm_agent::ModelToolCall {
                id: format!("c{i}"),
                name: "bash".into(),
                arguments: serde_json::json!({"command": "echo hi"}),
            }],
            finish_reason: "tool_calls".into(),
            tokens_in: 10,
            tokens_out: 5,
        });
    }
    let script = MockScript {
        model_responses: responses,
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
    let coordinator = coordinator(Arc::new(MockLoop::script(script)), bashkit_envs("t", "p"));
    let mut run_spec = spec("fanout", "fanout", "mock", "bashkit");
    run_spec.env_limits.max_session_commands = 40;
    let outcome = coordinator
        .run(run_spec, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(
        outcome.result.termination,
        mm_agent::TerminationReason::MaxIterations,
        "session exhaustion ends the run via the budget mapping"
    );
    assert!(
        outcome
            .record
            .failure_detail
            .as_deref()
            .unwrap_or("")
            .contains("session budget"),
        "record must name the session budget: {:?}",
        outcome.record.failure_detail
    );
}

// ---------------------------------------------------------------------------
// Idempotency: same key, single effect
// ---------------------------------------------------------------------------

/// An environment manager that counts dispatched executions.
#[derive(Debug)]
struct CountingManager {
    inner: Arc<dyn EnvironmentManager>,
    executions: AtomicU32,
}

#[async_trait::async_trait]
impl EnvironmentManager for CountingManager {
    async fn start(
        &self,
        config: mm_runtime_environment::EnvironmentConfig,
    ) -> Result<EnvironmentHandle, mm_runtime_environment::EnvironmentError> {
        self.inner.start(config).await
    }

    async fn execute(
        &self,
        handle: &EnvironmentHandle,
        request: ExecutionRequest,
        cancel: CancellationToken,
    ) -> Result<ExecutionResult, mm_runtime_environment::EnvironmentError> {
        self.executions.fetch_add(1, Ordering::SeqCst);
        self.inner.execute(handle, request, cancel).await
    }

    async fn read_file(
        &self,
        handle: &EnvironmentHandle,
        path: &mm_runtime_environment::EnvironmentPath,
    ) -> Result<mm_runtime_environment::FileContent, mm_runtime_environment::EnvironmentError> {
        self.inner.read_file(handle, path).await
    }

    async fn write_file(
        &self,
        handle: &EnvironmentHandle,
        path: &mm_runtime_environment::EnvironmentPath,
        content: mm_runtime_environment::FileContent,
    ) -> Result<(), mm_runtime_environment::EnvironmentError> {
        self.inner.write_file(handle, path, content).await
    }

    async fn snapshot(
        &self,
        handle: &EnvironmentHandle,
    ) -> Result<
        Option<mm_runtime_environment::EnvironmentSnapshot>,
        mm_runtime_environment::EnvironmentError,
    > {
        self.inner.snapshot(handle).await
    }

    async fn stop(
        &self,
        handle: EnvironmentHandle,
    ) -> Result<(), mm_runtime_environment::EnvironmentError> {
        self.inner.stop(handle).await
    }

    fn capabilities(&self) -> mm_runtime_environment::EnvironmentCapabilities {
        self.inner.capabilities()
    }

    fn isolation(&self) -> mm_runtime_environment::IsolationDescriptor {
        self.inner.isolation()
    }
}

#[tokio::test]
async fn retried_tool_calls_execute_once() {
    use mm_agent::ToolExecutor;

    let env = Arc::new(MockEnvironment::new());
    let inner: Arc<dyn EnvironmentManager> =
        Arc::new(MockManager::scoped(Arc::clone(&env), "t", "p"));
    let counting = Arc::new(CountingManager {
        inner,
        executions: AtomicU32::new(0),
    });
    let manager: Arc<dyn EnvironmentManager> = counting.clone();
    let config = mm_runtime_environment::EnvironmentConfig::hardened("mock", "t", "p");
    let handle = manager.start(config).await.unwrap();

    let executor = mm_agent_runtime::CoordinatorToolExecutor::new(
        manager,
        handle,
        Arc::new(MockPolicy::allow_all()),
        Arc::new(MockArtifacts::default()),
        64 * 1024,
    );
    let run = mm_agent::RunId::new("run-idem");
    let call = ToolCall::new(
        &run,
        "c1",
        "bash",
        serde_json::json!({"command": "echo hi"}),
    );
    let first = executor
        .execute(call.clone(), CancellationToken::new())
        .await
        .unwrap();
    assert!(first.ok);
    let second = executor
        .execute(call, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(first, second, "replay returns the cached result");
    assert_eq!(
        counting.executions.load(Ordering::SeqCst),
        1,
        "one effect for one idempotency key"
    );
}

// ---------------------------------------------------------------------------
// Wall-clock, checks, record shape
// ---------------------------------------------------------------------------

/// A loop slower than any reasonable test deadline.
#[derive(Debug)]
struct SlowLoop;

#[async_trait::async_trait]
impl AgentLoop for SlowLoop {
    fn id(&self) -> mm_agent::AgentLoopId {
        mm_agent::AgentLoopId::new("slow")
    }

    fn capabilities(&self) -> mm_agent::AgentLoopCapabilities {
        mm_agent::AgentLoopCapabilities::default()
    }

    async fn run(
        &self,
        _request: mm_agent::AgentRunRequest,
        _services: AgentRunServices,
        _events: mm_agent::AgentEventSink,
        cancel: CancellationToken,
    ) -> Result<mm_agent::AgentRunResult, mm_agent::AgentLoopError> {
        cancel.cancelled().await;
        Err(mm_agent::AgentLoopError::Cancelled)
    }
}

#[tokio::test]
async fn wall_clock_expiry_beats_slow_loops() {
    let (model, policy, context, artifacts) = services();
    let mut registry = AgentLoopRegistry::new();
    registry.register(Arc::new(SlowLoop));
    let coordinator = RunCoordinator::new(
        registry,
        mock_envs("t", "p"),
        model,
        policy,
        context,
        artifacts,
    );
    let mut run_spec = spec("slow", "slow", "slow", "mock");
    run_spec.limits.wall_clock_secs = 1;
    let outcome = coordinator
        .run(run_spec, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(
        outcome.result.termination,
        mm_agent::TerminationReason::TimeBudgetExhausted
    );
}

#[tokio::test]
async fn completion_checks_run_and_land_in_the_record() {
    let (model, policy, context, artifacts) = services();
    let coordinator = RunCoordinator::new(
        loops(Arc::new(MockLoop::script(MockScript::done()))),
        mock_envs("t", "p"),
        model,
        policy,
        context,
        artifacts,
    )
    .with_check(CompletionCheck::new("must-complete", |result| {
        if result.termination == mm_agent::TerminationReason::Completed {
            Ok(())
        } else {
            Err(format!("unexpected termination: {}", result.termination))
        }
    }))
    .with_check(CompletionCheck::new("always-fails", |_| {
        Err("intentional".into())
    }));
    let outcome = coordinator
        .run(
            spec("checks", "checks", "mock", "mock"),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(outcome.record.checks.len(), 2);
    assert!(outcome.record.checks[0].passed);
    assert!(!outcome.record.checks[1].passed);
}

#[tokio::test]
async fn run_records_serialize_without_secrets() {
    let coordinator = coordinator(
        Arc::new(MockLoop::script(MockScript::done())),
        mock_envs("t", "p"),
    );
    let outcome = coordinator
        .run(spec("rec", "rec", "mock", "mock"), CancellationToken::new())
        .await
        .unwrap();
    let value = serde_json::to_value(&outcome.record).unwrap();
    let text = serde_json::to_string(&value).unwrap();
    assert!(
        !text.contains("sk-"),
        "no credential-shaped strings in records"
    );
    assert_eq!(value["loop_id"], serde_json::json!("mock"));
    assert_eq!(value["termination"], serde_json::json!("completed"));
}

// ---------------------------------------------------------------------------
// Source gates: the coordinator must not name concrete backends,
// and completion must not touch the model.
// ---------------------------------------------------------------------------

fn crate_sources() -> Vec<(String, String)> {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut sources = Vec::new();
    for entry in std::fs::read_dir(&root).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|ext| ext == "rs") {
            sources.push((
                path.file_name().unwrap().to_string_lossy().into_owned(),
                std::fs::read_to_string(&path).unwrap(),
            ));
        }
    }
    sources
}

#[test]
fn no_concrete_backend_types_in_source() {
    for (file, source) in crate_sources() {
        for forbidden in [
            "yoagent::",
            "bashkit::",
            "mm_agent_yoagent",
            "mm_runtime_bashkit",
        ] {
            assert!(
                !source.contains(forbidden),
                "{file} must not reference concrete backends ({forbidden})"
            );
        }
    }
}

#[test]
fn completion_never_touches_the_model() {
    let (_, source) = crate_sources()
        .into_iter()
        .find(|(file, _)| file == "completion.rs")
        .unwrap();
    // Production code only: the test module legitimately builds results.
    let source = source.split("#[cfg(test)]").next().unwrap_or("");
    for forbidden in [
        "LlmClient",
        "AgentModelStream",
        "mm_llm",
        "mm_agentstream",
        "complete(",
    ] {
        assert!(
            !source.contains(forbidden),
            "completion.rs must not touch the model ({forbidden})"
        );
    }
}
