//! The process engine: one supervisor per instance, durable queues, recovery.
//!
//! A step is not a second implementation of the turn loop: every
//! `llm_tool_loop` step calls the same `TurnPipeline` with a synthetic turn
//! whose turn id is the step execution id. Journaled executions make step
//! completion at-most-once: a crash between completion and advance replays
//! from the journal instead of double-running the step.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use mm_agentstream::EventStore;
use mm_cme::{TurnPipeline, TurnRequest, TurnResult};
use mm_core::{SessionId, TurnId};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::error::{ProcessError, Result};
use crate::instance::{InstanceState, ProcessInstance, StepExecution};
use crate::store::ProcessStore;
use crate::template::{InstanceConfig, ProcessTemplate, ProcessType, StepType};

/// Retention for ephemeral derived templates after completion.
pub const EPHEMERAL_RETENTION_MS: u64 = 7 * 24 * 3_600_000;
/// Sweep archives plans expired longer than this.
pub const PLAN_ARCHIVE_AFTER_MS: u64 = 24 * 3_600_000;
/// Supervisor lease heartbeat window.
pub const LEASE_MS: u64 = 60_000;

/// The process registry: templates, instances, queues, and one supervisor per
/// instance.
pub struct ProcessRegistry {
    store: Arc<ProcessStore>,
    pipeline: Arc<TurnPipeline>,
    events: Arc<EventStore>,
    config: crate::config::ProcessConfig,
    supervisors: Mutex<HashMap<String, String>>,
}

impl std::fmt::Debug for ProcessRegistry {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ProcessRegistry")
            .field("root", &self.store.root())
            .finish_non_exhaustive()
    }
}

/// Aggregate analytics (deterministic; no ML, no fabricated scores).
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Analytics {
    /// Instances by state.
    pub by_state: BTreeMap<String, u64>,
    /// Total instances.
    pub total: u64,
    /// Waiting instances.
    pub waiting: u64,
    /// Average step duration in milliseconds.
    pub avg_step_ms: u64,
    /// Oldest unfinished queue item age in milliseconds.
    pub oldest_queue_age_ms: u64,
    /// Unfinished queue items across all instances.
    pub queue_depth_total: u64,
    /// Deepest sub-process nesting observed.
    pub max_depth: u32,
    /// Instances holding an expired lease (awaiting reclaim).
    pub expired_leases: u64,
}

impl ProcessRegistry {
    /// Build a registry over one store, one turn pipeline, and one event log.
    pub fn new(
        store: Arc<ProcessStore>,
        pipeline: Arc<TurnPipeline>,
        events: Arc<EventStore>,
        config: crate::config::ProcessConfig,
    ) -> Self {
        Self {
            store,
            pipeline,
            events,
            config,
            supervisors: Mutex::new(HashMap::new()),
        }
    }

    /// Whether new work is accepted.
    pub fn enabled(&self) -> bool {
        crate::process_v1_enabled(&self.config)
    }

    fn require_enabled(&self) -> Result<()> {
        if self.enabled() {
            Ok(())
        } else {
            Err(ProcessError::Disabled(
                "the process pipeline is disabled (MM_PROCESS_V1)".into(),
            ))
        }
    }

    fn record(
        &self,
        session: &str,
        turn: Option<String>,
        action: &str,
        ok: bool,
        output: serde_json::Value,
    ) {
        let _ = self.events.append(mm_agentstream::internal_action(
            session,
            turn,
            "process.engine",
            action,
            ok,
            0,
            json!({}),
            output,
            None,
        ));
    }

    /// Save with the revision observed at load time.
    fn persist(&self, instance: &ProcessInstance, expected: u64) -> Result<()> {
        self.store.save_instance(instance, expected)
    }

    /// Instantiate a template: resolve variables, open a process session, and
    /// persist a `Created` instance.
    pub fn start(
        &self,
        template_uri: &str,
        template_version: Option<u32>,
        data: BTreeMap<String, String>,
        created_by: &str,
        instance_config: Option<InstanceConfig>,
    ) -> Result<ProcessInstance> {
        self.require_enabled()?;
        let template = self.store.load_template(template_uri, template_version)?;
        let iid = ulid::Ulid::from_datetime(std::time::SystemTime::now())
            .to_string()
            .to_ascii_lowercase();
        let short_template = template
            .uri
            .rsplit('/')
            .next()
            .unwrap_or("template")
            .to_ascii_lowercase();
        let uri = format!("{}/{iid}", template.uri);
        let session = format!("process-{short_template}-{iid}");
        let now = crate::now_ms();
        let config = instance_config.unwrap_or_else(|| InstanceConfig {
            parallel_enabled: template.parallel_enabled,
            batch: template.batch.clone(),
            max_parallel_items: self.config.process.default_max_parallel_items,
        });
        let expires_at_ms = match template.process_type {
            ProcessType::Conversational => {
                Some(now.saturating_add(self.config.process.conversational_inactivity_timeout_ms))
            }
            ProcessType::LlmOperations | ProcessType::BackendService => None,
        };
        let first = template
            .ordered_steps()
            .first()
            .map(|step| step.order)
            .unwrap_or(1);
        let mut instance = ProcessInstance {
            uri: uri.clone(),
            template_uri: template.uri.clone(),
            template_version: template.version,
            state: InstanceState::Created,
            current_step: first,
            completed_steps: vec![],
            attempts: BTreeMap::new(),
            data,
            history: vec![],
            session: session.clone(),
            revision: 0,
            lease_owner: None,
            lease_deadline_ms: 0,
            config,
            depth: 0,
            ancestors: vec![],
            pending_prompt: None,
            waiting_for: None,
            wait_deadline_ms: None,
            failure: None,
            created_at_ms: now,
            updated_at_ms: now,
            completed_at_ms: None,
            expires_at_ms,
        };
        instance.begin(now)?;
        self.events
            .ensure_session(&session, "operator", Some(template.label.clone()))?;
        self.persist(&instance, 0)?;
        self.record(
            &session,
            Some(uri.clone()),
            "process_started",
            true,
            json!({ "template": template.uri, "version": template.version, "by": created_by }),
        );
        Ok(instance)
    }

    /// Run an instance until it waits, pauses, or terminates.
    pub async fn run(&self, uri: &str) -> Result<ProcessInstance> {
        let owner = ulid::Ulid::from_datetime(std::time::SystemTime::now())
            .to_string()
            .to_ascii_lowercase();
        {
            let mut supervisors = self
                .supervisors
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if let Some(holder) = supervisors.get(uri) {
                if holder != &owner {
                    let loaded = self.store.load_instance(uri)?;
                    if !loaded.lease_expired(crate::now_ms()) && loaded.lease_owner.is_some() {
                        return Err(ProcessError::SupervisorBusy(format!(
                            "instance `{uri}` already has a supervisor"
                        )));
                    }
                }
            }
            supervisors.insert(uri.into(), owner.clone());
        }
        let result = self.run_inner(uri, &owner).await;
        {
            let mut supervisors = self
                .supervisors
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if supervisors.get(uri).is_some_and(|holder| holder == &owner) {
                supervisors.remove(uri);
            }
        }
        result
    }

    async fn run_inner(&self, uri: &str, owner: &str) -> Result<ProcessInstance> {
        let mut instance = self.store.load_instance(uri)?;
        if instance.state.is_terminal() || instance.state == InstanceState::Paused {
            return Ok(instance);
        }
        let now = crate::now_ms();
        let mut saved_rev = instance.revision;
        instance.acquire_lease(owner, now.saturating_add(LEASE_MS), now)?;
        self.persist(&instance, saved_rev)?;
        saved_rev = instance.revision;
        let outcome = self.drive(&mut instance, &mut saved_rev).await;
        instance.release_lease(owner);
        // Persist whatever the drive left behind, even on error, so a retry
        // resumes from the journal instead of re-running the step.
        if self.store.load_instance(uri).is_ok() {
            let _ = self.persist(&instance, saved_rev);
        }
        outcome?;
        self.store.load_instance(uri)
    }

    async fn drive(&self, instance: &mut ProcessInstance, saved_rev: &mut u64) -> Result<()> {
        if instance.state == InstanceState::Created {
            instance.begin(crate::now_ms())?;
            self.persist(instance, *saved_rev)?;
            *saved_rev = instance.revision;
        }
        if instance.state == InstanceState::Waiting && !self.poll_wait(instance)? {
            if self.wait_expired(instance, crate::now_ms())? {
                instance.fail(
                    crate::now_ms(),
                    "PROCESS_STEP_TIMEOUT: the wait condition timed out",
                );
                self.persist(instance, *saved_rev)?;
                *saved_rev = instance.revision;
            }
            return Ok(());
        }
        if instance.state == InstanceState::Waiting {
            instance.resume_wait(crate::now_ms(), "wait condition satisfied")?;
            self.persist(instance, *saved_rev)?;
            *saved_rev = instance.revision;
        }

        while instance.state == InstanceState::Running {
            let template = self
                .store
                .load_template(&instance.template_uri, Some(instance.template_version))?;
            let ready = self.ready_steps(&template, instance)?;
            if ready.is_empty() {
                let orders: BTreeSet<u32> = template
                    .ordered_steps()
                    .iter()
                    .map(|step| step.order)
                    .collect();
                if instance.steps_complete(&orders) {
                    break;
                }
                instance.fail(
                    crate::now_ms(),
                    "PROCESS_FAILED: no ready step but work remains",
                );
                self.persist(instance, *saved_rev)?;
                *saved_rev = instance.revision;
                break;
            }
            let batch = self.select_batch(&template, instance, &ready);
            if batch.len() > 1 {
                self.run_parallel(&template, instance, saved_rev, &batch)
                    .await?;
            } else {
                let order = batch[0];
                self.run_one_step(&template, instance, saved_rev, order)
                    .await?;
            }
            if instance.state != InstanceState::Running {
                break;
            }
        }
        Ok(())
    }

    /// Orders whose dependencies are all complete.
    fn ready_steps(
        &self,
        template: &ProcessTemplate,
        instance: &ProcessInstance,
    ) -> Result<Vec<u32>> {
        let by_uri: BTreeMap<&str, u32> = template
            .steps
            .iter()
            .map(|step| (step.uri.as_str(), step.order))
            .collect();
        let completed: BTreeSet<u32> = instance.completed_steps.iter().copied().collect();
        let mut ready = Vec::new();
        for step in &template.steps {
            if completed.contains(&step.order) {
                continue;
            }
            let mut satisfied = true;
            for dependency in &step.depends_on {
                match by_uri.get(dependency.as_str()) {
                    Some(order) if completed.contains(order) => {}
                    _ => {
                        satisfied = false;
                        break;
                    }
                }
            }
            if satisfied {
                ready.push(step.order);
            }
        }
        ready.sort_unstable();
        Ok(ready)
    }

    /// Pick the next execution set: one parallel group together, else the
    /// lowest ready order.
    fn select_batch(
        &self,
        template: &ProcessTemplate,
        instance: &ProcessInstance,
        ready: &[u32],
    ) -> Vec<u32> {
        if template.parallel_enabled && instance.config.parallel_enabled && ready.len() > 1 {
            let by_order: BTreeMap<u32, &crate::template::ProcessStep> = template
                .steps
                .iter()
                .map(|step| (step.order, step))
                .collect();
            if let Some(group) = ready.iter().find_map(|order| {
                by_order
                    .get(order)
                    .and_then(|step| step.parallel_group.clone())
            }) {
                let grouped: Vec<u32> = ready
                    .iter()
                    .copied()
                    .filter(|order| {
                        by_order
                            .get(order)
                            .and_then(|step| step.parallel_group.clone())
                            .as_deref()
                            == Some(group.as_str())
                    })
                    .collect();
                if grouped.len() > 1 {
                    return grouped;
                }
            }
        }
        vec![ready[0]]
    }

    /// Run one step to a terminal per-step outcome.
    async fn run_one_step(
        &self,
        template: &ProcessTemplate,
        instance: &mut ProcessInstance,
        saved_rev: &mut u64,
        order: u32,
    ) -> Result<()> {
        instance.current_step = order;
        let step = template
            .ordered_steps()
            .into_iter()
            .find(|step| step.order == order)
            .ok_or_else(|| ProcessError::NotFound(format!("step order {order}")))?
            .clone();
        self.record(
            &instance.session,
            Some(format!("{}#{order}", instance.uri)),
            "step_started",
            true,
            json!({ "order": order, "uri": step.uri }),
        );
        match step.step_type {
            StepType::LlmToolLoop => {
                self.run_llm_step(template, instance, saved_rev, &step)
                    .await?;
            }
            StepType::WaitCondition => {
                let satisfied = self.eval_wait(instance, step.wait.as_ref())?;
                if satisfied {
                    self.advance(instance, saved_rev, order)?;
                } else {
                    self.enter_wait(instance, saved_rev, &step, crate::now_ms())?;
                }
            }
            StepType::UserInput => {
                instance.pending_prompt = Some(step.label.clone());
                instance.wait(crate::now_ms(), "waiting for operator input")?;
                self.persist(instance, *saved_rev)?;
                *saved_rev = instance.revision;
            }
            StepType::BackendCall => {
                let execution = self.journal_attempt(instance, &step, saved_rev)?;
                let failed = StepExecution {
                    success: false,
                    error: Some("backend_unavailable: no backend service runtime".into()),
                    ..execution
                };
                self.store.save_execution(&failed)?;
                instance.fail(
                    crate::now_ms(),
                    "backend_unavailable: no backend service runtime exists",
                );
                self.persist(instance, *saved_rev)?;
                *saved_rev = instance.revision;
            }
            StepType::Subprocess => {
                self.run_subprocess_step(instance, saved_rev, &step).await?;
            }
        }
        Ok(())
    }

    /// Evaluate a wait condition against instance data (no model call).
    fn eval_wait(
        &self,
        instance: &ProcessInstance,
        wait: Option<&crate::template::WaitCondition>,
    ) -> Result<bool> {
        let Some(wait) = wait else {
            return Ok(true);
        };
        match wait {
            crate::template::WaitCondition::ToolResult { required_keys } => Ok(required_keys
                .iter()
                .all(|key| instance.data.contains_key(key))),
            crate::template::WaitCondition::UserInput => Ok(false),
            crate::template::WaitCondition::ExternalSignal { signal } => {
                Ok(instance.data.contains_key(signal))
            }
            crate::template::WaitCondition::Timeout { .. } => Ok(false),
        }
    }

    /// Enter a wait: persist the deadline/prompt and leave `Running`.
    fn enter_wait(
        &self,
        instance: &mut ProcessInstance,
        saved_rev: &mut u64,
        step: &crate::template::ProcessStep,
        now: u64,
    ) -> Result<()> {
        match step.wait.as_ref() {
            Some(crate::template::WaitCondition::Timeout { deadline_ms }) => {
                instance.wait_deadline_ms = Some(now.saturating_add(*deadline_ms));
                instance.wait(now, "waiting with a deadline")?;
            }
            Some(crate::template::WaitCondition::ExternalSignal { signal }) => {
                instance.waiting_for = Some(signal.clone());
                instance.wait(now, &format!("waiting for signal {signal}"))?;
            }
            Some(crate::template::WaitCondition::UserInput) => {
                instance.pending_prompt = Some(step.label.clone());
                instance.wait(now, "waiting for operator input")?;
            }
            Some(crate::template::WaitCondition::ToolResult { .. }) | None => {
                instance.wait(now, "wait condition not satisfied")?;
            }
        }
        self.persist(instance, *saved_rev)?;
        *saved_rev = instance.revision;
        Ok(())
    }

    /// Whether a waiting instance's deadline has passed.
    fn wait_expired(&self, instance: &ProcessInstance, now: u64) -> Result<bool> {
        if let Some(deadline) = instance.wait_deadline_ms {
            if now >= deadline {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether a waiting instance may resume without operator input.
    fn poll_wait(&self, instance: &ProcessInstance) -> Result<bool> {
        if instance.state != InstanceState::Waiting {
            return Ok(false);
        }
        if instance.pending_prompt.is_some()
            || instance
                .waiting_for
                .as_ref()
                .is_some_and(|wait| wait.starts_with("child:"))
        {
            return Ok(false);
        }
        if let Some(waiting_for) = instance.waiting_for.as_deref() {
            return Ok(instance.data.contains_key(waiting_for));
        }
        let template = self
            .store
            .load_template(&instance.template_uri, Some(instance.template_version))?;
        let Some(step) = template
            .ordered_steps()
            .into_iter()
            .find(|step| step.order == instance.current_step)
        else {
            return Ok(false);
        };
        self.eval_wait(instance, step.wait.as_ref())
    }

    /// Advance past one completed step.
    fn advance(
        &self,
        instance: &mut ProcessInstance,
        saved_rev: &mut u64,
        order: u32,
    ) -> Result<()> {
        let template = self
            .store
            .load_template(&instance.template_uri, Some(instance.template_version))?;
        let mut remaining: Vec<u32> = template
            .ordered_steps()
            .iter()
            .map(|step| step.order)
            .filter(|candidate| {
                *candidate != order && !instance.completed_steps.contains(candidate)
            })
            .collect();
        remaining.sort_unstable();
        let next = remaining.into_iter().next();
        let now = crate::now_ms();
        instance.complete_step(now, order, next)?;
        self.record(
            &instance.session,
            Some(format!("{}#{order}", instance.uri)),
            "step_completed",
            true,
            json!({ "order": order, "next": next }),
        );
        if instance.state == InstanceState::Running {
            self.refresh_expiry(instance, now);
        }
        if instance.state == InstanceState::Completed {
            self.record(
                &instance.session,
                Some(instance.uri.clone()),
                "process_completed",
                true,
                json!({}),
            );
        }
        self.persist(instance, *saved_rev)?;
        *saved_rev = instance.revision;
        Ok(())
    }

    /// Refresh the inactivity expiry for conversational instances.
    fn refresh_expiry(&self, instance: &mut ProcessInstance, now: u64) {
        if instance.expires_at_ms.is_some() {
            instance.expires_at_ms =
                Some(now.saturating_add(self.config.process.conversational_inactivity_timeout_ms));
        }
    }

    /// Journal a new attempt id for replay safety. Comparing attempt counts
    /// would confuse replays, so the id is stable per attempt and the caller
    /// keeps going with the updated revision.
    fn journal_attempt(
        &self,
        instance: &mut ProcessInstance,
        step: &crate::template::ProcessStep,
        saved_rev: &mut u64,
    ) -> Result<StepExecution> {
        let attempt = instance.attempts.get(&step.order).copied().unwrap_or(0) + 1;
        instance.attempts.insert(step.order, attempt);
        self.persist(instance, *saved_rev)?;
        *saved_rev = instance.revision;
        Ok(StepExecution {
            execution_id: format!("{}#{}#{}", short_id(&instance.uri), step.order, attempt),
            instance_uri: instance.uri.clone(),
            step_order: step.order,
            step_uri: step.uri.clone(),
            attempt,
            reply_digest: String::new(),
            bindings: BTreeMap::new(),
            tokens_in: 0,
            tokens_out: 0,
            duration_ms: 0,
            at_ms: crate::now_ms(),
            success: false,
            error: None,
        })
    }

    /// Run one `llm_tool_loop` step through the shared turn pipeline.
    async fn run_llm_step(
        &self,
        _template: &ProcessTemplate,
        instance: &mut ProcessInstance,
        saved_rev: &mut u64,
        step: &crate::template::ProcessStep,
    ) -> Result<()> {
        // Replay safety: a journaled success is never re-run.
        let attempt = instance.attempts.get(&step.order).copied().unwrap_or(0) + 1;
        let execution_id = format!("{}#{}#{}", short_id(&instance.uri), step.order, attempt);
        if let Some(journaled) = self.store.load_execution(&instance.uri, &execution_id)? {
            if journaled.success {
                self.apply_bindings(instance, step, &journaled.bindings)?;
                self.advance(instance, saved_rev, step.order)?;
                return Ok(());
            }
        }
        let execution = self.journal_attempt(instance, step, saved_rev)?;
        let input = crate::template::render_instructions(
            &step.instructions_template,
            &instance.uri,
            instance.data.get("target_path").map(String::as_str),
            &instance.data,
        );
        let request = TurnRequest {
            session_id: SessionId::new(instance.session.clone()),
            turn_id: TurnId::new(execution_id.clone()),
            user_input: input,
        };
        let timeout_ms = step
            .timeout_ms
            .unwrap_or(self.config.process.default_step_timeout_ms);
        let started = crate::now_ms();
        let outcome: Result<TurnResult> = match tokio::time::timeout(
            std::time::Duration::from_millis(timeout_ms),
            self.pipeline.run(request),
        )
        .await
        {
            Ok(Ok(result)) => Ok(result),
            Ok(Err(error)) => Err(ProcessError::Turn(error)),
            Err(_) => Err(ProcessError::StepTimeout(format!(
                "step {} exceeded {timeout_ms} ms",
                step.order
            ))),
        };
        let result = match outcome {
            Ok(result) => result,
            Err(error) => {
                let failed = StepExecution {
                    reply_digest: String::new(),
                    tokens_in: 0,
                    tokens_out: 0,
                    duration_ms: crate::now_ms().saturating_sub(started),
                    at_ms: crate::now_ms(),
                    success: false,
                    error: Some(error.to_string()),
                    ..execution
                };
                self.store.save_execution(&failed)?;
                let code = error.code();
                instance.fail(
                    crate::now_ms(),
                    &format!(
                        "{code}: {}",
                        failed.error.as_deref().unwrap_or("step failed")
                    ),
                );
                self.record(
                    &instance.session,
                    Some(execution_id),
                    "step_failed",
                    false,
                    json!({ "order": step.order, "error": failed.error }),
                );
                self.persist(instance, *saved_rev)?;
                *saved_rev = instance.revision;
                return Ok(());
            }
        };
        let digest = hex_digest(&result.reply);
        let mut bindings = BTreeMap::new();
        bindings.insert("reply".into(), result.reply.clone());
        for binding in &step.output_bindings {
            if binding == "reply" {
                continue;
            }
            match instance.data.get(binding) {
                Some(value) => {
                    bindings.insert(binding.clone(), value.clone());
                }
                None => {
                    let failed = StepExecution {
                        reply_digest: digest.clone(),
                        tokens_in: result.usage.tokens_in,
                        tokens_out: result.usage.tokens_out,
                        duration_ms: result.duration_ms,
                        at_ms: crate::now_ms(),
                        success: false,
                        error: Some(format!("binding `{binding}` missing")),
                        ..execution
                    };
                    self.store.save_execution(&failed)?;
                    instance.fail(
                        crate::now_ms(),
                        &format!(
                            "PROCESS_BINDING_MISSING: step {} produced no `{binding}`",
                            step.order
                        ),
                    );
                    self.persist(instance, *saved_rev)?;
                    *saved_rev = instance.revision;
                    return Ok(());
                }
            }
        }
        instance
            .data
            .insert(format!("_reply_{}", step.order), digest.clone());
        instance.data.insert("_reply_last".into(), digest.clone());
        self.apply_bindings(instance, step, &bindings)?;
        let completed = StepExecution {
            reply_digest: digest,
            bindings,
            tokens_in: result.usage.tokens_in,
            tokens_out: result.usage.tokens_out,
            duration_ms: result.duration_ms,
            at_ms: crate::now_ms(),
            success: true,
            error: None,
            ..execution
        };
        self.store.save_execution(&completed)?;
        self.record(
            &instance.session,
            Some(execution_id),
            "step_completed",
            true,
            json!({ "order": step.order }),
        );
        self.advance(instance, saved_rev, step.order)?;
        Ok(())
    }

    /// Apply resolved bindings into instance data.
    fn apply_bindings(
        &self,
        instance: &mut ProcessInstance,
        step: &crate::template::ProcessStep,
        bindings: &BTreeMap<String, String>,
    ) -> Result<()> {
        for binding in &step.output_bindings {
            if let Some(value) = bindings.get(binding) {
                if binding != "reply" {
                    instance.data.insert(binding.clone(), value.clone());
                }
            }
        }
        Ok(())
    }

    /// Run one parallel group together, merging in declaration order.
    /// Bindings resolve against data as of each member's merge turn, so an
    /// earlier-declared member's outputs are visible to later ones.
    async fn run_parallel(
        &self,
        template: &ProcessTemplate,
        instance: &mut ProcessInstance,
        saved_rev: &mut u64,
        orders: &[u32],
    ) -> Result<()> {
        let semaphore = Arc::new(tokio::sync::Semaphore::new(
            instance.config.max_parallel_items.max(1),
        ));
        let mut handles = Vec::with_capacity(orders.len());
        for order in orders {
            let step = template
                .ordered_steps()
                .into_iter()
                .find(|step| step.order == *order)
                .ok_or_else(|| ProcessError::NotFound(format!("step order {order}")))?
                .clone();
            // Journal the attempt up front so every member has a stable id.
            let execution = self.journal_attempt(instance, &step, saved_rev)?;
            let input = crate::template::render_instructions(
                &step.instructions_template,
                &instance.uri,
                instance.data.get("target_path").map(String::as_str),
                &instance.data,
            );
            let pipeline = Arc::clone(&self.pipeline);
            let session = instance.session.clone();
            let uri = instance.uri.clone();
            let timeout_ms = step
                .timeout_ms
                .unwrap_or(self.config.process.default_step_timeout_ms);
            let semaphore = Arc::clone(&semaphore);
            let execution_id = execution.execution_id.clone();
            handles.push((
                step.order,
                tokio::spawn(async move {
                    let _permit = semaphore.acquire_owned().await;
                    let request = TurnRequest {
                        session_id: SessionId::new(session),
                        turn_id: TurnId::new(execution_id),
                        user_input: input,
                    };
                    let started = crate::now_ms();
                    match tokio::time::timeout(
                        std::time::Duration::from_millis(timeout_ms),
                        pipeline.run(request),
                    )
                    .await
                    {
                        Ok(Ok(result)) => (
                            step.order,
                            Ok::<_, String>((result, crate::now_ms().saturating_sub(started), uri)),
                        ),
                        Ok(Err(error)) => (step.order, Err(error.to_string())),
                        Err(_) => (step.order, Err(format!("step {} timed out", step.order))),
                    }
                }),
            ));
        }
        // Merge in declaration order for determinism.
        let mut outcomes: Vec<(u32, std::result::Result<(TurnResult, u64, String), String>)> =
            Vec::with_capacity(handles.len());
        for (order, handle) in handles {
            match handle.await {
                Ok((_, outcome)) => outcomes.push((order, outcome)),
                Err(error) => outcomes.push((order, Err(format!("task failed: {error}")))),
            }
        }
        outcomes.sort_by_key(|(order, _)| *order);
        for (order, outcome) in outcomes {
            let step = template
                .ordered_steps()
                .into_iter()
                .find(|step| step.order == order)
                .ok_or_else(|| ProcessError::NotFound(format!("step order {order}")))?
                .clone();
            match outcome {
                Ok((result, duration_ms, _)) => {
                    let digest = hex_digest(&result.reply);
                    let mut bindings = BTreeMap::new();
                    bindings.insert("reply".into(), result.reply.clone());
                    let mut missing: Option<String> = None;
                    for binding in &step.output_bindings {
                        if binding == "reply" {
                            continue;
                        }
                        match instance.data.get(binding) {
                            Some(value) => {
                                bindings.insert(binding.clone(), value.clone());
                            }
                            None => {
                                missing = Some(binding.clone());
                                break;
                            }
                        }
                    }
                    if let Some(binding) = missing {
                        let failed = StepExecution {
                            execution_id: format!(
                                "{}#{}#{}",
                                short_id(&instance.uri),
                                order,
                                instance.attempts.get(&order).copied().unwrap_or(1)
                            ),
                            instance_uri: instance.uri.clone(),
                            step_order: order,
                            step_uri: step.uri.clone(),
                            attempt: instance.attempts.get(&order).copied().unwrap_or(1),
                            reply_digest: digest,
                            bindings: BTreeMap::new(),
                            tokens_in: result.usage.tokens_in,
                            tokens_out: result.usage.tokens_out,
                            duration_ms,
                            at_ms: crate::now_ms(),
                            success: false,
                            error: Some(format!("binding `{binding}` missing")),
                        };
                        self.store.save_execution(&failed)?;
                        instance.fail(
                            crate::now_ms(),
                            &format!(
                                "PROCESS_BINDING_MISSING: step {order} produced no `{binding}`"
                            ),
                        );
                        self.persist(instance, *saved_rev)?;
                        *saved_rev = instance.revision;
                        return Ok(());
                    }
                    instance
                        .data
                        .insert(format!("_reply_{order}"), digest.clone());
                    self.apply_bindings(instance, &step, &bindings)?;
                    let completed = StepExecution {
                        execution_id: format!(
                            "{}#{}#{}",
                            short_id(&instance.uri),
                            order,
                            instance.attempts.get(&order).copied().unwrap_or(1)
                        ),
                        instance_uri: instance.uri.clone(),
                        step_order: order,
                        step_uri: step.uri.clone(),
                        attempt: instance.attempts.get(&order).copied().unwrap_or(1),
                        reply_digest: digest,
                        bindings,
                        tokens_in: result.usage.tokens_in,
                        tokens_out: result.usage.tokens_out,
                        duration_ms,
                        at_ms: crate::now_ms(),
                        success: true,
                        error: None,
                    };
                    self.store.save_execution(&completed)?;
                    self.advance(instance, saved_rev, order)?;
                    if instance.state != InstanceState::Running {
                        return Ok(());
                    }
                }
                Err(error) => {
                    instance.fail(crate::now_ms(), &format!("PROCESS_FAILED: {error}"));
                    self.persist(instance, *saved_rev)?;
                    *saved_rev = instance.revision;
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    /// Pause a running or waiting instance.
    pub fn pause(&self, uri: &str) -> Result<ProcessInstance> {
        let mut instance = self.store.load_instance(uri)?;
        let saved = instance.revision;
        instance.pause(crate::now_ms())?;
        self.store.save_instance(&instance, saved)?;
        Ok(instance)
    }

    /// Resume a paused instance.
    pub fn resume_instance(&self, uri: &str) -> Result<ProcessInstance> {
        let mut instance = self.store.load_instance(uri)?;
        let saved = instance.revision;
        instance.resume(crate::now_ms())?;
        self.store.save_instance(&instance, saved)?;
        Ok(instance)
    }

    /// Cancel an active instance.
    pub fn cancel(&self, uri: &str) -> Result<ProcessInstance> {
        let mut instance = self.store.load_instance(uri)?;
        let saved = instance.revision;
        if instance.state.is_terminal() {
            return Err(ProcessError::Failed(format!(
                "cannot cancel a {} instance",
                instance.state.as_str()
            )));
        }
        instance.fail(crate::now_ms(), "cancelled by the operator");
        self.record(
            &instance.session,
            Some(instance.uri.clone()),
            "process_failed",
            false,
            json!({ "reason": "cancelled" }),
        );
        self.store.save_instance(&instance, saved)?;
        Ok(instance)
    }

    /// Retry one step of a failed or waiting instance.
    pub fn retry_step(&self, uri: &str, order: u32) -> Result<ProcessInstance> {
        let mut instance = self.store.load_instance(uri)?;
        let saved = instance.revision;
        instance.retry_step(crate::now_ms(), order)?;
        self.store.save_instance(&instance, saved)?;
        Ok(instance)
    }

    /// Walk down `child:` markers to the instance actually waiting.
    /// Ancestor tracking makes cycles impossible, so this always terminates.
    fn descend_to_waiter(&self, uri: &str) -> Result<String> {
        let mut target = uri.to_owned();
        loop {
            let instance = self.store.load_instance(&target)?;
            match child_waiting(&instance) {
                Some(child) => target = child,
                None => return Ok(target),
            }
        }
    }

    /// Resume a `user_input` wait with the operator's message. A parent
    /// waiting on a child forwards to the deepest waiter, then re-runs the
    /// parent so a completed child merges without another call.
    pub async fn resume_input(&self, uri: &str, input: &str) -> Result<ProcessInstance> {
        let target = self.descend_to_waiter(uri)?;
        let mut instance = self.store.load_instance(&target)?;
        if instance.state != InstanceState::Waiting || instance.pending_prompt.is_none() {
            return Err(ProcessError::Failed(format!(
                "instance `{target}` is not waiting for input"
            )));
        }
        let template = self
            .store
            .load_template(&instance.template_uri, Some(instance.template_version))?;
        let step = template
            .ordered_steps()
            .into_iter()
            .find(|step| step.order == instance.current_step)
            .ok_or_else(|| {
                ProcessError::NotFound(format!("step order {}", instance.current_step))
            })?;
        let key = step
            .output_bindings
            .first()
            .cloned()
            .unwrap_or_else(|| "user_input".into());
        // The operator's message completes the input step itself: bind it,
        // leave the wait, and advance past the step so the loop cannot
        // re-enter it.
        let order = instance.current_step;
        let mut saved = instance.revision;
        instance.bind(crate::now_ms(), &key, input.trim());
        instance.resume_wait(crate::now_ms(), "operator input arrived")?;
        self.store.save_instance(&instance, saved)?;
        saved = instance.revision;
        self.advance(&mut instance, &mut saved, order)?;
        if target == uri {
            self.run(uri).await
        } else {
            // Refresh the parent's prompt marker from the still-waiting child
            // (or re-run the parent when the child just completed).
            let child = self.store.load_instance(&target)?;
            if child.state == InstanceState::Completed {
                self.run(uri).await
            } else {
                let mut parent = self.store.load_instance(uri)?;
                parent.pending_prompt = child.pending_prompt.clone();
                let saved = parent.revision;
                self.store.save_instance(&parent, saved)?;
                Ok(parent)
            }
        }
    }

    /// Deliver an external signal to a waiting instance, forwarding through
    /// `child:` markers first. Authorized when the instance holds an explicit
    /// `waiting_for` marker for the key, or when its current step is a
    /// `ToolResult` wait requiring the key. The drive loop re-polls after
    /// the bind, so a still-unsatisfied wait stays parked.
    pub async fn signal(&self, uri: &str, key: &str, value: &str) -> Result<ProcessInstance> {
        let target = self.descend_to_waiter(uri)?;
        let mut instance = self.store.load_instance(&target)?;
        if instance.state != InstanceState::Waiting {
            return Err(ProcessError::Failed(format!(
                "instance `{target}` is not waiting for signal `{key}`"
            )));
        }
        let mut authorized = instance.waiting_for.as_deref() == Some(key);
        if !authorized {
            let template = self
                .store
                .load_template(&instance.template_uri, Some(instance.template_version))?;
            authorized = template
                .ordered_steps()
                .into_iter()
                .find(|step| step.order == instance.current_step)
                .is_some_and(|step| {
                    matches!(&step.wait, Some(crate::template::WaitCondition::ToolResult { required_keys }) if required_keys.iter().any(|required| required == key))
                });
        }
        if !authorized {
            return Err(ProcessError::Failed(format!(
                "instance `{target}` is not waiting for signal `{key}`"
            )));
        }
        let saved = instance.revision;
        instance.bind(crate::now_ms(), key, value);
        self.store.save_instance(&instance, saved)?;
        self.run(uri).await
    }

    /// Run one `subprocess` step: spawn the child on first entry, poll it on
    /// re-entry. A completed child merges its declared bindings; a waiting
    /// child parks the parent with a `child:<uri>` marker so `resume_input`
    /// and `signal` forward to the child first; a failed child fails the
    /// parent (fail_fast, the only policy in this workspace).
    async fn run_subprocess_step(
        &self,
        instance: &mut ProcessInstance,
        saved_rev: &mut u64,
        step: &crate::template::ProcessStep,
    ) -> Result<()> {
        match self.poll_child(instance, saved_rev, step).await? {
            ChildStatus::Completed { reply, data } => {
                // Clear the stale wait markers before merging.
                instance.waiting_for = None;
                instance.pending_prompt = None;
                let mut missing: Option<String> = None;
                for binding in &step.output_bindings {
                    let value = if binding == "reply" {
                        reply.clone()
                    } else {
                        data.get(binding).cloned()
                    };
                    match value {
                        Some(value) => {
                            if binding != "reply" {
                                instance.data.insert(binding.clone(), value);
                            }
                        }
                        None => {
                            missing = Some(binding.clone());
                            break;
                        }
                    }
                }
                if let Some(binding) = missing {
                    instance.fail(
                        crate::now_ms(),
                        &format!("PROCESS_BINDING_MISSING: sub-process produced no `{binding}`"),
                    );
                    self.persist(instance, *saved_rev)?;
                    *saved_rev = instance.revision;
                    return Ok(());
                }
                self.advance(instance, saved_rev, step.order)?;
            }
            ChildStatus::Waiting { child_uri, prompt } => {
                instance.waiting_for = Some(format!("child:{child_uri}"));
                instance.pending_prompt = prompt;
                instance.wait(crate::now_ms(), "waiting on a sub-process")?;
                self.persist(instance, *saved_rev)?;
                *saved_rev = instance.revision;
            }
            ChildStatus::Failed { reason } => {
                instance.fail(crate::now_ms(), &reason);
                self.record(
                    &instance.session,
                    Some(format!("{}#{}", instance.uri, step.order)),
                    "step_failed",
                    false,
                    json!({ "order": step.order, "error": reason }),
                );
                self.persist(instance, *saved_rev)?;
                *saved_rev = instance.revision;
            }
        }
        Ok(())
    }

    /// Spawn the child on first entry, otherwise load and settle it.
    async fn poll_child(
        &self,
        instance: &mut ProcessInstance,
        saved_rev: &mut u64,
        step: &crate::template::ProcessStep,
    ) -> Result<ChildStatus> {
        let child_key = format!("_child_{}", step.order);
        let child_uri = match instance.data.get(&child_key).cloned() {
            Some(uri) => uri,
            None => {
                let child_template_uri = step.subprocess_template.as_deref().ok_or_else(|| {
                    ProcessError::TemplateInvalid("sub-process step needs a template URI".into())
                })?;
                if instance.depth + 1 > self.config.process.max_subprocess_depth {
                    return Ok(ChildStatus::Failed {
                        reason: format!(
                            "PROCESS_FAILED: sub-process depth exceeds {}",
                            self.config.process.max_subprocess_depth
                        ),
                    });
                }
                if instance.ancestors.contains(&child_template_uri.to_owned())
                    || instance.template_uri == child_template_uri
                {
                    return Ok(ChildStatus::Failed {
                        reason: format!(
                            "PLAN_STRUCTURE_INVALID: sub-process cycle at `{child_template_uri}`"
                        ),
                    });
                }
                let child_template = self.store.load_template(child_template_uri, None)?;
                let child_uri = format!("{}/sub{}", instance.uri, step.order);
                let session = format!("process-sub-{}", short_id(&child_uri));
                let now = crate::now_ms();
                let mut ancestors = instance.ancestors.clone();
                ancestors.push(instance.template_uri.clone());
                let mut child = ProcessInstance {
                    uri: child_uri.clone(),
                    template_uri: child_template.uri.clone(),
                    template_version: child_template.version,
                    state: InstanceState::Created,
                    current_step: child_template
                        .ordered_steps()
                        .first()
                        .map(|step| step.order)
                        .unwrap_or(1),
                    completed_steps: vec![],
                    attempts: BTreeMap::new(),
                    data: instance.data.clone(),
                    history: vec![],
                    session: session.clone(),
                    revision: 0,
                    lease_owner: None,
                    lease_deadline_ms: 0,
                    config: InstanceConfig {
                        parallel_enabled: child_template.parallel_enabled,
                        batch: child_template.batch.clone(),
                        max_parallel_items: instance.config.max_parallel_items,
                    },
                    depth: instance.depth + 1,
                    ancestors,
                    pending_prompt: None,
                    waiting_for: None,
                    wait_deadline_ms: None,
                    failure: None,
                    created_at_ms: now,
                    updated_at_ms: now,
                    completed_at_ms: None,
                    expires_at_ms: None,
                };
                child.begin(now)?;
                self.events.ensure_session(
                    &session,
                    "operator",
                    Some(format!("sub step {}", step.order)),
                )?;
                self.store.save_instance(&child, 0)?;
                instance.data.insert(child_key, child_uri.clone());
                self.persist(instance, *saved_rev)?;
                *saved_rev = instance.revision;
                child_uri
            }
        };
        // Box the re-entrant call: settling a child drives the same loop.
        let child = Box::pin(self.run(&child_uri)).await?;
        self.classify_child(&child)
    }

    /// Classify a settled (or still waiting) child.
    fn classify_child(&self, child: &ProcessInstance) -> Result<ChildStatus> {
        match child.state {
            InstanceState::Completed => Ok(ChildStatus::Completed {
                reply: last_reply(&self.store, &child.uri)?,
                data: child.data.clone(),
            }),
            InstanceState::Failed => Ok(ChildStatus::Failed {
                reason: format!(
                    "PROCESS_FAILED: sub-process {} failed: {}",
                    child.uri,
                    child.failure.as_deref().unwrap_or("unknown")
                ),
            }),
            InstanceState::Waiting | InstanceState::Paused => Ok(ChildStatus::Waiting {
                child_uri: child.uri.clone(),
                prompt: child.pending_prompt.clone(),
            }),
            InstanceState::Created | InstanceState::Running => Ok(ChildStatus::Waiting {
                child_uri: child.uri.clone(),
                prompt: None,
            }),
        }
    }

    /// Consume one instance queue: lease a batch, run each item as a synthetic
    /// turn, journal the execution, and complete the item. Skips items that
    /// already have a journaled execution (at-most-once).
    pub async fn pump_queue(&self, uri: &str, owner: &str) -> Result<usize> {
        self.require_enabled()?;
        let instance = self.store.load_instance(uri)?;
        let mut queue = self.store.load_queue(uri)?;
        let max = instance
            .config
            .batch
            .as_ref()
            .map_or(1, |batch| batch.max_size.clamp(1, 100));
        let batch = queue.lease_batch(
            crate::now_ms(),
            owner,
            LEASE_MS,
            crate::queue::DEFAULT_PRIORITY_AGE_MS,
            if instance.config.parallel_enabled {
                max
            } else {
                1
            },
        );
        if batch.is_empty() {
            return Ok(0);
        }
        self.store.save_queue(uri, &queue)?;
        let semaphore = Arc::new(tokio::sync::Semaphore::new(
            instance.config.max_parallel_items.max(1),
        ));
        let mut handles = Vec::with_capacity(batch.len());
        for item in batch {
            if self
                .store
                .load_execution(uri, &item.id)?
                .is_some_and(|execution| execution.success)
            {
                queue.complete(&item.id, owner)?;
                continue;
            }
            let pipeline = Arc::clone(&self.pipeline);
            let session = instance.session.clone();
            let semaphore = Arc::clone(&semaphore);
            let input = item
                .payload
                .get("input")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .to_owned();
            handles.push((
                item.id.clone(),
                tokio::spawn(async move {
                    let _permit = semaphore.acquire_owned().await;
                    let request = TurnRequest {
                        session_id: SessionId::new(session),
                        turn_id: TurnId::new(item.id.clone()),
                        user_input: input,
                    };
                    pipeline
                        .run(request)
                        .await
                        .map_err(|error| error.to_string())
                }),
            ));
        }
        let mut completed = 0usize;
        for (id, handle) in handles {
            match handle.await {
                Ok(Ok(result)) => {
                    let execution = StepExecution {
                        execution_id: id.clone(),
                        instance_uri: uri.into(),
                        step_order: instance.current_step,
                        step_uri: format!("{uri}/queue"),
                        attempt: 1,
                        reply_digest: hex_digest(&result.reply),
                        bindings: BTreeMap::from([("reply".into(), result.reply.clone())]),
                        tokens_in: result.usage.tokens_in,
                        tokens_out: result.usage.tokens_out,
                        duration_ms: result.duration_ms,
                        at_ms: crate::now_ms(),
                        success: true,
                        error: None,
                    };
                    self.store.save_execution(&execution)?;
                    queue.complete(&id, owner)?;
                    completed += 1;
                }
                Ok(Err(error)) => {
                    let execution = StepExecution {
                        execution_id: id.clone(),
                        instance_uri: uri.into(),
                        step_order: instance.current_step,
                        step_uri: format!("{uri}/queue"),
                        attempt: 1,
                        reply_digest: String::new(),
                        bindings: BTreeMap::new(),
                        tokens_in: 0,
                        tokens_out: 0,
                        duration_ms: 0,
                        at_ms: crate::now_ms(),
                        success: false,
                        error: Some(error),
                    };
                    self.store.save_execution(&execution)?;
                    queue.release(&id, owner);
                }
                Err(error) => {
                    queue.release(&id, owner);
                    let _ = error;
                }
            }
        }
        self.store.save_queue(uri, &queue)?;
        Ok(completed)
    }

    /// Crash recovery: reclaim expired leases and replay-safe advance steps
    /// whose execution is already journaled.
    pub async fn recover(&self, owner: &str) -> Result<Vec<String>> {
        let mut resumed = Vec::new();
        for mut instance in self.store.list_instances()? {
            if !instance.state.is_active() {
                continue;
            }
            if instance.lease_owner.is_some() && !instance.lease_expired(crate::now_ms()) {
                continue;
            }
            let saved = instance.revision;
            instance.acquire_lease(
                owner,
                crate::now_ms().saturating_add(LEASE_MS),
                crate::now_ms(),
            )?;
            // Replay-safe: a journaled success advances without re-running.
            let order = instance.current_step;
            let attempt = instance.attempts.get(&order).copied().unwrap_or(0).max(1);
            let execution_id = format!("{}#{order}#{attempt}", short_id(&instance.uri));
            if let Some(journaled) = self.store.load_execution(&instance.uri, &execution_id)? {
                if journaled.success && instance.state == InstanceState::Running {
                    let template = self
                        .store
                        .load_template(&instance.template_uri, Some(instance.template_version))?;
                    let step = template
                        .ordered_steps()
                        .into_iter()
                        .find(|step| step.order == order)
                        .cloned();
                    if let Some(step) = step {
                        instance
                            .data
                            .insert(format!("_reply_{order}"), journaled.reply_digest.clone());
                        instance
                            .data
                            .insert("_reply_last".into(), journaled.reply_digest.clone());
                        self.apply_bindings(&mut instance, &step, &journaled.bindings)?;
                        let mut remaining: Vec<u32> = template
                            .ordered_steps()
                            .iter()
                            .map(|step| step.order)
                            .filter(|candidate| {
                                *candidate != order && !instance.completed_steps.contains(candidate)
                            })
                            .collect();
                        remaining.sort_unstable();
                        let next = remaining.into_iter().next();
                        instance.complete_step(crate::now_ms(), order, next)?;
                    }
                }
            }
            // Hold the lease only for the replay itself so a supervisor can
            // pick the instance up right away.
            instance.release_lease(owner);
            self.store.save_instance(&instance, saved)?;
            resumed.push(instance.uri.clone());
        }
        Ok(resumed)
    }

    /// Sweep expiries: fail active instances past their deadline, delete
    /// ephemeral templates 7 days after completion, expire then archive plans.
    pub fn sweep(&self, now_ms: u64) -> Result<SweepReport> {
        let mut report = SweepReport::default();
        for mut instance in self.store.list_instances()? {
            let saved = instance.revision;
            let expired = instance
                .expires_at_ms
                .is_some_and(|deadline| now_ms >= deadline && instance.state.is_active());
            let wait_timed_out = instance.state == InstanceState::Waiting
                && instance
                    .wait_deadline_ms
                    .is_some_and(|deadline| now_ms >= deadline);
            if expired || wait_timed_out {
                let reason = if wait_timed_out {
                    "PROCESS_STEP_TIMEOUT: the wait condition timed out"
                } else {
                    "expired: the instance passed its inactivity deadline"
                };
                instance.fail(now_ms, reason);
                // A racing execution wins; the sweep retries next tick.
                match self.store.save_instance(&instance, saved) {
                    Ok(()) => {
                        self.record(
                            &instance.session,
                            Some(instance.uri.clone()),
                            "process_expired",
                            false,
                            json!({ "reason": reason }),
                        );
                        report.expired_instances += 1;
                    }
                    Err(error) if error.code() == "REVISION_CONFLICT" => continue,
                    Err(error) => return Err(error),
                }
            }
        }
        // Ephemeral templates: retained 7 days after every linked instance
        // reaches a terminal state.
        let instances = self.store.list_instances()?;
        for template in self.store.list_templates()? {
            if !template.ephemeral {
                continue;
            }
            let linked: Vec<&ProcessInstance> = instances
                .iter()
                .filter(|instance| instance.template_uri == template.uri)
                .collect();
            if linked.is_empty() || linked.iter().any(|instance| !instance.state.is_terminal()) {
                continue;
            }
            let done_at = linked
                .iter()
                .filter_map(|instance| instance.completed_at_ms)
                .max();
            if done_at
                .is_some_and(|done_at| now_ms.saturating_sub(done_at) >= EPHEMERAL_RETENTION_MS)
            {
                delete_template_files(&self.store, &template)?;
                report.deleted_templates += 1;
            }
        }
        for mut plan in self.store.list_plans()? {
            let saved = plan.revision;
            if plan.mark_expired(now_ms) {
                match self.store.save_plan(&plan, saved) {
                    Ok(()) => {
                        self.record(
                            &plan.session_id,
                            Some(plan.id.clone()),
                            "plan_expired",
                            true,
                            json!({}),
                        );
                        report.expired_plans += 1;
                    }
                    Err(error) if error.code() == "REVISION_CONFLICT" => continue,
                    Err(error) => return Err(error),
                }
            } else if plan.status == crate::plan::PlanStatus::Expired
                && now_ms.saturating_sub(plan.updated_at_ms) >= PLAN_ARCHIVE_AFTER_MS
            {
                plan.mark_archived(now_ms);
                match self.store.save_plan(&plan, saved) {
                    Ok(()) => {
                        self.record(
                            &plan.session_id,
                            Some(plan.id.clone()),
                            "plan_archived",
                            true,
                            json!({}),
                        );
                        report.archived_plans += 1;
                    }
                    Err(error) if error.code() == "REVISION_CONFLICT" => continue,
                    Err(error) => return Err(error),
                }
            }
        }
        Ok(report)
    }

    /// Deterministic analytics over instances, queues, and step executions.
    pub fn analytics(&self, now_ms: u64) -> Result<Analytics> {
        let mut analytics = Analytics::default();
        let mut step_ms_total = 0u64;
        let mut step_count = 0u64;
        for instance in self.store.list_instances()? {
            *analytics
                .by_state
                .entry(instance.state.as_str().into())
                .or_insert(0) += 1;
            analytics.total += 1;
            if instance.state == InstanceState::Waiting {
                analytics.waiting += 1;
            }
            let queue = self.store.load_queue(&instance.uri)?;
            analytics.oldest_queue_age_ms = analytics
                .oldest_queue_age_ms
                .max(queue.oldest_age_ms(now_ms));
            analytics.queue_depth_total += queue.depth() as u64;
            analytics.max_depth = analytics.max_depth.max(instance.depth);
            if instance.lease_expired(now_ms) {
                analytics.expired_leases += 1;
            }
            for execution in self.store.list_executions(&instance.uri)? {
                if execution.success {
                    step_ms_total += execution.duration_ms;
                    step_count += 1;
                }
            }
        }
        analytics.avg_step_ms = step_ms_total.checked_div(step_count).unwrap_or(0);
        Ok(analytics)
    }
}

/// A settled (or still waiting) child instance.
#[derive(Debug, Clone)]
enum ChildStatus {
    /// The child completed; merge these bindings.
    Completed {
        /// The child's final reply text, when a step produced one.
        reply: Option<String>,
        /// The child's bound data.
        data: BTreeMap<String, String>,
    },
    /// The child is waiting; park the parent on it.
    Waiting {
        /// The child instance URI.
        child_uri: String,
        /// The child's pending prompt, if any.
        prompt: Option<String>,
    },
    /// The child failed; fail the parent with this reason.
    Failed {
        /// The failure reason.
        reason: String,
    },
}

/// A sweep report.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SweepReport {
    /// Instances failed by expiry or wait timeout.
    pub expired_instances: u64,
    /// Ephemeral templates deleted.
    pub deleted_templates: u64,
    /// Plans moved to expired.
    pub expired_plans: u64,
    /// Plans moved to archived.
    pub archived_plans: u64,
}

/// The short id suffix used in execution ids and sessions.
fn short_id(uri: &str) -> String {
    uri.rsplit('/')
        .next()
        .unwrap_or(uri)
        .chars()
        .take(8)
        .collect::<String>()
        .to_ascii_lowercase()
}

/// Hex digest of a reply.
fn hex_digest(reply: &str) -> String {
    let digest = Sha256::digest(reply.as_bytes());
    format!("{digest:x}")
}

/// The final reply digest of the latest successful execution, if any.
fn last_reply(store: &ProcessStore, instance_uri: &str) -> Result<Option<String>> {
    let mut executions = store.list_executions(instance_uri)?;
    executions.retain(|execution| execution.success);
    Ok(executions
        .into_iter()
        .max_by_key(|execution| (execution.step_order, execution.attempt))
        .and_then(|execution| execution.bindings.get("reply").cloned()))
}

/// A parent waiting on a child records `waiting_for = "child:<uri>"`.
fn child_waiting(instance: &ProcessInstance) -> Option<String> {
    instance
        .waiting_for
        .as_deref()
        .and_then(|waiting| waiting.strip_prefix("child:"))
        .map(str::to_owned)
}

/// Delete every version file of a template.
fn delete_template_files(store: &ProcessStore, template: &ProcessTemplate) -> Result<()> {
    let safe: String = template
        .uri
        .chars()
        .map(|char| {
            if char.is_ascii_alphanumeric() || char == '-' || char == '_' {
                char
            } else {
                '_'
            }
        })
        .collect();
    for entry in std::fs::read_dir(store.root().join("templates"))? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(&format!("{safe}.v")) && name.ends_with(".json") {
            std::fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}
