//! The run coordinator: resolve, build, run, complete, settle.
//!
//! [`RunCoordinator`] implements the Phase 4 run flow in exactly the
//! plan's order: resolve loop + environment independently, build the
//! run-scoped tool set, assemble the prompt, build the request, hand the
//! loop its services, enforce wall-clock, drain events, run completion
//! checks, settle the environment, and record everything.
//!
//! No cross-construction: the loop never builds an environment and the
//! environment never builds a loop — both arrive as trait objects through
//! the registries, and the coordinator's constructors take them (plus the
//! Meta-Mind services) explicitly. There are no default globals.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use mm_agent::{
    AgentEventSink, AgentLoopRegistry, AgentModelStream, AgentRunRequest, AgentRunResult,
    AgentRunServices, ArtifactStore, ContextService, EnvAttachment, PolicyGate,
};
use mm_runtime_environment::{
    EnvironmentConfig, EnvironmentHandle, EnvironmentManager, RetentionPolicy,
};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

use crate::budgets::run_bounded;
use crate::completion::{run_checks, settle_environment, CheckOutcome, CompletionCheck};
use crate::errors::{empty_result, outcome_for_loop_error, CoordinatorError, LoopFailure};
use crate::events::drain_events_with_tap;
use crate::observability::{build_record, RunRecord};
use crate::prompt_ctx::assemble_prompt;
use crate::resolve::EnvironmentRegistry;
use crate::spec::RunSpec;
use crate::tool_exec::CoordinatorToolExecutor;
use crate::tools_registry::build_tool_set;

/// The outcome of one coordinated run: terminal result, audit record, and
/// the drained event log.
#[derive(Debug)]
pub struct RunOutcome {
    /// The terminal run result (always present, even on loop error).
    pub result: AgentRunResult,
    /// The auditable run record.
    pub record: RunRecord,
    /// Every event the loop emitted, in arrival order.
    pub events: Vec<mm_agent::AgentEvent>,
}

/// Owns loops, environments, and Meta-Mind services for one scope.
pub struct RunCoordinator {
    loops: AgentLoopRegistry,
    envs: EnvironmentRegistry,
    model: Arc<dyn AgentModelStream>,
    policy: Arc<dyn PolicyGate>,
    context: Arc<dyn ContextService>,
    artifacts: Arc<dyn ArtifactStore>,
    checks: Vec<CompletionCheck>,
    session_envs: Mutex<HashMap<(String, String), EnvironmentHandle>>,
    substrate: Option<Arc<mm_substrate::ToolRouter>>,
}

impl RunCoordinator {
    /// Assemble a coordinator from its registries and services. No globals,
    /// no hidden construction: every capability the runs need is a parameter.
    pub fn new(
        loops: AgentLoopRegistry,
        envs: EnvironmentRegistry,
        model: Arc<dyn AgentModelStream>,
        policy: Arc<dyn PolicyGate>,
        context: Arc<dyn ContextService>,
        artifacts: Arc<dyn ArtifactStore>,
    ) -> Self {
        Self {
            loops,
            envs,
            model,
            policy,
            context,
            artifacts,
            checks: Vec::new(),
            session_envs: Mutex::new(HashMap::new()),
            substrate: None,
        }
    }

    /// Attach the substrate router (Phase 5 substrate dispatch). When absent,
    /// substrate tools report unavailable instead of executing.
    pub fn with_substrate(mut self, router: Arc<mm_substrate::ToolRouter>) -> Self {
        self.substrate = Some(router);
        self
    }

    /// Add a deterministic completion check (runs on every run).
    pub fn with_check(mut self, check: CompletionCheck) -> Self {
        self.checks.push(check);
        self
    }

    /// Stop and forget every `Session` environment held for `session_id`.
    /// Named workspaces stay live (the manager owns their reuse); ephemeral
    /// environments are already gone.
    pub async fn cleanup_session(
        &self,
        backend: &str,
        session_id: &str,
    ) -> Result<(), CoordinatorError> {
        let manager = self.envs.resolve(backend)?;
        let mut sessions = self.session_envs.lock().await;
        let keys: Vec<(String, String)> = sessions
            .keys()
            .filter(|(b, s)| b == backend && s == session_id)
            .cloned()
            .collect();
        for key in keys {
            if let Some(handle) = sessions.remove(&key) {
                if let Err(error) = manager.stop(handle).await {
                    warn!("session cleanup stop failed: {error}");
                }
            }
        }
        Ok(())
    }

    /// Drive one [`RunSpec`] to a terminal [`RunOutcome`].
    ///
    /// Fails only before the loop starts (unresolvable loop/env, environment
    /// startup). Everything after — including loop errors, cancellation, and
    /// budget exhaustion — becomes an outcome with a terminal reason.
    pub async fn run(
        &self,
        spec: RunSpec,
        cancel: CancellationToken,
    ) -> Result<RunOutcome, CoordinatorError> {
        self.run_with_tap(spec, cancel, None).await
    }

    /// Drive one [`RunSpec`], forwarding each loop event to `tap` live (in
    /// arrival order) while still collecting the full outcome. The serve
    /// layer uses this to persist `run.tool_*` interleaved with `llm.*`.
    pub async fn run_with_tap(
        &self,
        spec: RunSpec,
        cancel: CancellationToken,
        tap: Option<std::sync::Arc<dyn Fn(&mm_agent::AgentEvent) + Send + Sync>>,
    ) -> Result<RunOutcome, CoordinatorError> {
        let started = Instant::now();
        // 1. Resolve loop + environment independently.
        let implementation = self
            .loops
            .resolve(
                &mm_agent::AgentLoopId::new(&spec.loop_sel.loop_id),
                &spec.loop_sel.required,
            )
            .map_err(|error| CoordinatorError::Unsupported(error.to_string()))?;
        let manager = self.envs.resolve(&spec.env_sel.backend)?;

        // 2. Start or reuse the environment (never inferred from the loop).
        let pair = spec.env_sel.retention_pair();
        let handle = self.resolve_env(&manager, &spec, &pair.policy).await?;
        let caps = manager.capabilities();
        let isolation = manager.isolation();

        // 3. Build the run-scoped tool set.
        let (tools, tool_registry_revision) = build_tool_set(&caps, &spec.extra_tools);

        // 4. Assemble the prompt.
        let prompt = assemble_prompt(
            &spec.system_prompt_base,
            &spec.task,
            &tools,
            &caps,
            &isolation,
        );

        // 5. Build the request and services; the loop drives model↔tool.
        // History first: prior turns as a normal user/assistant conversation,
        // then the current task as the closing user message.
        let mut messages = spec.history.clone();
        messages.push(mm_agent::AgentMessage::user(&spec.task));
        let request = AgentRunRequest {
            run_id: spec.run_id.clone(),
            session_id: spec.session_id.clone(),
            turn_id: spec.turn_id.clone(),
            messages,
            model: spec.model.clone(),
            system_prompt: prompt.system_prompt.clone(),
            prompt_ref: Some(prompt.prompt_ref.clone()),
            limits: spec.limits.clone(),
            tools,
            env: EnvAttachment {
                backend: spec.env_sel.backend.clone(),
                handle_id: Some(handle.instance.as_str().to_owned()),
                retention: pair.attachment.clone(),
            },
            context_refresh: spec.context_refresh,
            metadata: spec.metadata.clone(),
        };
        let mut executor = CoordinatorToolExecutor::new(
            Arc::clone(&manager),
            handle.clone(),
            Arc::clone(&self.policy),
            Arc::clone(&self.artifacts),
            spec.limits.max_tool_output_bytes,
        );
        // Phase 5: substrate dispatch carries the run's ids for journaling.
        if let Some(router) = self.substrate.clone() {
            executor = executor.with_substrate(
                router,
                spec.session_id.as_str(),
                spec.turn_id.as_ref().map(|turn| turn.as_str()),
                spec.run_id.as_str(),
            );
        }
        let executor = Arc::new(executor);
        let services = AgentRunServices {
            model: Arc::clone(&self.model),
            tools: executor,
            policy: Arc::clone(&self.policy),
            context: Arc::clone(&self.context),
            artifacts: Arc::clone(&self.artifacts),
            env_handle_id: Some(handle.instance.as_str().to_owned()),
        };

        // 6. Run under the wall-clock budget with the event drain attached.
        // The optional tap forwards each loop event live so the caller can
        // persist tool verdicts interleaved with the gateway's `llm.*` rows.
        let (sink, receiver) = AgentEventSink::new(1024);
        let drain = tokio::spawn(drain_events_with_tap(receiver, tap));
        let run_cancel = cancel.clone();
        let run_future = async move {
            let result = implementation
                .run(request, services, sink, run_cancel)
                .await;
            result
        };
        let run_task = tokio::spawn(run_future);
        let (join_output, timed_out) =
            run_bounded(spec.limits.wall_clock_secs, cancel.clone(), run_task).await;
        // The loop owned the only sink sender: its return drops it and the
        // drain finishes. (The run cancellation above fired the loop's
        // token on deadline expiry; user cancellation arrives the same way.)
        let events = drain.await.map_err(|error| {
            CoordinatorError::Internal(format!("event drain panicked: {error}"))
        })?;
        let joined = join_output
            .ok_or_else(|| CoordinatorError::Internal("run task vanished".into()))?
            .map_err(|error| CoordinatorError::Internal(format!("run task panicked: {error}")))?;

        // 7. Map to an outcome, run checks, settle, record.
        let (mut result, failure_detail) = match joined {
            Ok(result) => (result, None),
            Err(error) => match outcome_for_loop_error(error, timed_out) {
                LoopFailure::Outcome(reason, detail) => {
                    info!(reason = %reason, "loop ended in error; recording outcome");
                    (empty_result(reason, &detail), Some(detail))
                }
                LoopFailure::Setup(message) => {
                    settle_environment(
                        &manager,
                        &self.session_envs,
                        &spec.env_sel.backend,
                        spec.session_id.as_str(),
                        &pair.policy,
                        handle.clone(),
                    )
                    .await;
                    return Err(CoordinatorError::Unsupported(message));
                }
            },
        };
        if timed_out {
            // The deadline won: the loop's own Cancelled becomes the more
            // precise wall-clock reason.
            result.termination = mm_agent::TerminationReason::TimeBudgetExhausted;
        }
        let check_outcomes: Vec<CheckOutcome> = run_checks(&self.checks, &result);
        settle_environment(
            &manager,
            &self.session_envs,
            &spec.env_sel.backend,
            spec.session_id.as_str(),
            &pair.policy,
            handle.clone(),
        )
        .await;
        let model_profile = spec
            .model
            .profile_name()
            .unwrap_or("agentstream-handle")
            .to_owned();
        let record = build_record(
            spec.run_id.as_str(),
            &spec.session_id,
            &spec.loop_sel.loop_id,
            &handle,
            isolation,
            &spec.agent_profile,
            &model_profile,
            &prompt.prompt_ref,
            &tool_registry_revision,
            &result,
            &check_outcomes,
            &events,
            started.elapsed().as_millis().min(u64::MAX as u128) as u64,
            failure_detail,
        );
        info!(
            run = %spec.run_id.as_str(),
            termination = %result.termination,
            events = events.len(),
            "run finished"
        );
        Ok(RunOutcome {
            result,
            record,
            events,
        })
    }

    /// Resolve the environment for one run per its retention policy.
    async fn resolve_env(
        &self,
        manager: &Arc<dyn EnvironmentManager>,
        spec: &RunSpec,
        retention: &RetentionPolicy,
    ) -> Result<EnvironmentHandle, CoordinatorError> {
        if matches!(retention, RetentionPolicy::Session) {
            let key = (
                spec.env_sel.backend.clone(),
                spec.session_id.as_str().to_owned(),
            );
            if let Some(handle) = self.session_envs.lock().await.get(&key).cloned() {
                return Ok(handle);
            }
        }
        let config = EnvironmentConfig {
            backend: spec.env_sel.backend.clone(),
            profile: "hardened".into(),
            retention: retention.clone(),
            limits: spec.env_limits.clone(),
            network: spec.network.clone(),
            filesystem: spec.filesystem.clone(),
            working_dir: spec.working_dir.clone(),
            identity: spec.agent_profile.clone(),
            tenant: spec.tenant.clone(),
            project: spec.project.clone(),
        };
        let handle = manager.start(config).await?;
        Ok(handle)
    }
}

impl std::fmt::Debug for RunCoordinator {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RunCoordinator")
            .field("checks", &self.checks)
            .finish_non_exhaustive()
    }
}
