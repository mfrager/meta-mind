//! Process instances: one supervisor, leases, revision-checked writes.
//!
//! An instance pins the template version it starts on. State moves only
//! through the guarded transitions below; every mutation bumps `revision` so
//! staged Verify-style writes keep their preconditions.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::error::{ProcessError, Result};
use crate::template::InstanceConfig;

/// Instance lifecycle states.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstanceState {
    /// Validated but not started.
    Created,
    /// A step is executing or ready to execute.
    Running,
    /// A wait condition holds the instance.
    Waiting,
    /// Operator or supervisor paused execution.
    Paused,
    /// All steps completed.
    Completed,
    /// A step, wait, backend call, or control failed the instance.
    Failed,
}

impl InstanceState {
    /// The stored form.
    pub fn as_str(self) -> &'static str {
        match self {
            InstanceState::Created => "created",
            InstanceState::Running => "running",
            InstanceState::Waiting => "waiting",
            InstanceState::Paused => "paused",
            InstanceState::Completed => "completed",
            InstanceState::Failed => "failed",
        }
    }

    /// Whether the instance still has work to do.
    pub fn is_active(self) -> bool {
        matches!(
            self,
            InstanceState::Created | InstanceState::Running | InstanceState::Waiting
        )
    }

    /// Whether the instance is terminal.
    pub fn is_terminal(self) -> bool {
        matches!(self, InstanceState::Completed | InstanceState::Failed)
    }
}

/// One history entry on an instance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceEvent {
    /// Epoch milliseconds.
    pub at_ms: u64,
    /// Event kind (`created`, `step_completed`, `waiting`, …).
    pub kind: String,
    /// Human detail.
    pub detail: String,
}

/// One executed step, journaled by step execution id for replay safety.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepExecution {
    /// Step execution id (`<instance>/<order>/<attempt>`).
    pub execution_id: String,
    /// Instance URI.
    pub instance_uri: String,
    /// Step order.
    pub step_order: u32,
    /// Step URI.
    pub step_uri: String,
    /// Attempt number for this step (1-based).
    pub attempt: u32,
    /// Hex digest of the step reply.
    pub reply_digest: String,
    /// Bindings produced by this execution.
    #[serde(default)]
    pub bindings: BTreeMap<String, String>,
    /// Tokens in/out for the step.
    #[serde(default)]
    pub tokens_in: u32,
    #[serde(default)]
    pub tokens_out: u32,
    /// Wall time for the step.
    #[serde(default)]
    pub duration_ms: u64,
    /// Completion time.
    pub at_ms: u64,
    /// Whether the step succeeded.
    pub success: bool,
    /// Failure reason, when unsuccessful.
    #[serde(default)]
    pub error: Option<String>,
}

/// A running (or finished) copy of a template.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessInstance {
    /// Instance URI (`mmd:process/<template>/<instance>`).
    pub uri: String,
    /// Template URI.
    pub template_uri: String,
    /// Pinned template version.
    pub template_version: u32,
    /// Lifecycle state.
    pub state: InstanceState,
    /// Currently executing step order.
    pub current_step: u32,
    /// Completed step orders, in completion order.
    #[serde(default)]
    pub completed_steps: Vec<u32>,
    /// Per-step attempt counts.
    #[serde(default)]
    pub attempts: BTreeMap<u32, u32>,
    /// Bound process data.
    #[serde(default)]
    pub data: BTreeMap<String, String>,
    /// History, oldest first.
    #[serde(default)]
    pub history: Vec<InstanceEvent>,
    /// Agentstream session (`process/<template>/<instance>`).
    pub session: String,
    /// Optimistic-concurrency revision.
    pub revision: u64,
    /// Current lease owner, if any.
    #[serde(default)]
    pub lease_owner: Option<String>,
    /// Lease deadline, epoch milliseconds.
    #[serde(default)]
    pub lease_deadline_ms: u64,
    /// Execution tuning copied from the template.
    pub config: InstanceConfig,
    /// Nesting depth (0 for top-level; cap enforced by the engine).
    #[serde(default)]
    pub depth: u32,
    /// Ancestor template URIs for cycle detection.
    #[serde(default)]
    pub ancestors: Vec<String>,
    /// One outstanding prompt, when waiting for operator input.
    #[serde(default)]
    pub pending_prompt: Option<String>,
    /// Signal key the instance is waiting for, if any.
    #[serde(default)]
    pub waiting_for: Option<String>,
    /// Wait deadline, epoch milliseconds, when set.
    #[serde(default)]
    pub wait_deadline_ms: Option<u64>,
    /// Failure reason, when failed.
    #[serde(default)]
    pub failure: Option<String>,
    /// Creation time.
    pub created_at_ms: u64,
    /// Last activity time.
    pub updated_at_ms: u64,
    /// Completion time.
    #[serde(default)]
    pub completed_at_ms: Option<u64>,
    /// Inactivity expiry, epoch milliseconds, when set.
    #[serde(default)]
    pub expires_at_ms: Option<u64>,
}

impl ProcessInstance {
    /// Record history and bump activity/revision.
    fn touch(&mut self, at_ms: u64, kind: &str, detail: &str) {
        self.history.push(InstanceEvent {
            at_ms,
            kind: kind.into(),
            detail: detail.into(),
        });
        self.updated_at_ms = at_ms;
        self.revision = self.revision.saturating_add(1);
    }

    /// Move `Created` to `Running`.
    pub fn begin(&mut self, at_ms: u64) -> Result<()> {
        if self.state != InstanceState::Created {
            return Err(ProcessError::Failed(format!(
                "cannot begin an instance in state {}",
                self.state.as_str()
            )));
        }
        self.state = InstanceState::Running;
        self.touch(at_ms, "started", "instance started");
        Ok(())
    }

    /// Mark one step complete and move to the next order.
    pub fn complete_step(&mut self, at_ms: u64, order: u32, next: Option<u32>) -> Result<()> {
        if self.state != InstanceState::Running {
            return Err(ProcessError::Failed(format!(
                "cannot complete a step while {}",
                self.state.as_str()
            )));
        }
        if !self.completed_steps.contains(&order) {
            self.completed_steps.push(order);
        }
        match next {
            Some(order) => {
                self.current_step = order;
                self.touch(
                    at_ms,
                    "step_completed",
                    &format!("advanced to step {order}"),
                );
            }
            None => {
                self.state = InstanceState::Completed;
                self.completed_at_ms = Some(at_ms);
                self.touch(at_ms, "completed", "all steps completed");
            }
        }
        Ok(())
    }

    /// Enter `Waiting` with a reason.
    pub fn wait(&mut self, at_ms: u64, reason: &str) -> Result<()> {
        if self.state != InstanceState::Running {
            return Err(ProcessError::Failed(format!(
                "cannot wait while {}",
                self.state.as_str()
            )));
        }
        self.state = InstanceState::Waiting;
        self.touch(at_ms, "waiting", reason);
        Ok(())
    }

    /// Leave `Waiting` for `Running`.
    pub fn resume_wait(&mut self, at_ms: u64, detail: &str) -> Result<()> {
        if self.state != InstanceState::Waiting {
            return Err(ProcessError::Failed(format!(
                "cannot resume a {} instance",
                self.state.as_str()
            )));
        }
        self.state = InstanceState::Running;
        self.pending_prompt = None;
        self.waiting_for = None;
        self.wait_deadline_ms = None;
        self.touch(at_ms, "resumed", detail);
        Ok(())
    }

    /// Pause a `Running` or `Waiting` instance.
    pub fn pause(&mut self, at_ms: u64) -> Result<()> {
        match self.state {
            InstanceState::Running | InstanceState::Waiting => {
                self.state = InstanceState::Paused;
                self.touch(at_ms, "paused", "instance paused");
                Ok(())
            }
            other => Err(ProcessError::Failed(format!(
                "cannot pause a {} instance",
                other.as_str()
            ))),
        }
    }

    /// Resume a `Paused` instance.
    pub fn resume(&mut self, at_ms: u64) -> Result<()> {
        if self.state != InstanceState::Paused {
            return Err(ProcessError::Failed(format!(
                "cannot resume a {} instance",
                self.state.as_str()
            )));
        }
        self.state = InstanceState::Running;
        self.touch(at_ms, "resumed", "instance resumed");
        Ok(())
    }

    /// Fail the instance with a reason.
    pub fn fail(&mut self, at_ms: u64, reason: &str) {
        if !self.state.is_terminal() {
            self.state = InstanceState::Failed;
            self.failure = Some(reason.into());
            self.completed_at_ms = Some(at_ms);
            self.touch(at_ms, "failed", reason);
        }
    }

    /// Retry one step: reset it to `Running` and clear a failure.
    pub fn retry_step(&mut self, at_ms: u64, order: u32) -> Result<()> {
        if self.state != InstanceState::Failed && self.state != InstanceState::Waiting {
            return Err(ProcessError::Failed(format!(
                "can only retry a failed or waiting instance, not {}",
                self.state.as_str()
            )));
        }
        self.completed_steps.retain(|completed| completed != &order);
        self.current_step = order;
        self.state = InstanceState::Running;
        self.failure = None;
        self.touch(at_ms, "retry_step", &format!("retrying step {order}"));
        Ok(())
    }

    /// Bind one data key.
    pub fn bind(&mut self, at_ms: u64, key: &str, value: &str) {
        self.data.insert(key.into(), value.into());
        self.touch(at_ms, "data", &format!("{key} bound"));
    }

    /// Acquire the supervisor lease.
    pub fn acquire_lease(&mut self, owner: &str, deadline_ms: u64, now_ms: u64) -> Result<()> {
        let held = self.lease_owner.is_some() && self.lease_deadline_ms > now_ms;
        if held && self.lease_owner.as_deref() != Some(owner) {
            return Err(ProcessError::SupervisorBusy(format!(
                "instance {} is leased",
                self.uri
            )));
        }
        self.lease_owner = Some(owner.into());
        self.lease_deadline_ms = deadline_ms;
        self.updated_at_ms = now_ms;
        Ok(())
    }

    /// Release the supervisor lease.
    pub fn release_lease(&mut self, owner: &str) {
        if self.lease_owner.as_deref() == Some(owner) {
            self.lease_owner = None;
            self.lease_deadline_ms = 0;
        }
    }

    /// Whether the lease has expired.
    pub fn lease_expired(&self, now_ms: u64) -> bool {
        self.lease_owner.is_some() && self.lease_deadline_ms <= now_ms
    }

    /// Whether every template step has completed.
    pub fn steps_complete(&self, orders: &BTreeSet<u32>) -> bool {
        let completed: BTreeSet<u32> = self.completed_steps.iter().copied().collect();
        orders.is_subset(&completed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::template::InstanceConfig;

    fn instance() -> ProcessInstance {
        ProcessInstance {
            uri: "mmd:process/T/I".into(),
            template_uri: "mmd:process/T".into(),
            template_version: 1,
            state: InstanceState::Created,
            current_step: 1,
            completed_steps: vec![],
            attempts: BTreeMap::new(),
            data: BTreeMap::new(),
            history: vec![],
            session: "process/T/I".into(),
            revision: 0,
            lease_owner: None,
            lease_deadline_ms: 0,
            config: InstanceConfig::default(),
            depth: 0,
            ancestors: vec![],
            pending_prompt: None,
            waiting_for: None,
            wait_deadline_ms: None,
            failure: None,
            created_at_ms: 10,
            updated_at_ms: 10,
            completed_at_ms: None,
            expires_at_ms: None,
        }
    }

    #[test]
    fn lifecycle_moves_through_guarded_transitions() {
        let mut instance = instance();
        assert!(instance.begin(11).is_ok());
        assert_eq!(instance.state, InstanceState::Running);
        assert!(instance.begin(12).is_err());
        assert!(instance.complete_step(13, 1, Some(2)).is_ok());
        assert_eq!(instance.current_step, 2);
        assert!(instance.wait(14, "user input").is_ok());
        assert_eq!(instance.state, InstanceState::Waiting);
        assert!(instance.resume_wait(15, "input arrived").is_ok());
        assert_eq!(instance.state, InstanceState::Running);
        assert!(instance.pause(16).is_ok());
        assert!(instance.resume(17).is_ok());
        assert!(instance.complete_step(18, 2, None).is_ok());
        assert_eq!(instance.state, InstanceState::Completed);
    }

    #[test]
    fn pause_is_refused_outside_running_states() {
        let mut instance = instance();
        assert!(instance.pause(11).is_err());
        instance.state = InstanceState::Failed;
        assert!(instance.pause(11).is_err());
    }

    #[test]
    fn leases_reject_a_second_owner_until_expiry() {
        let mut instance = instance();
        assert!(instance.acquire_lease("a", 100, 10).is_ok());
        assert!(instance.acquire_lease("b", 200, 50).is_err());
        assert!(!instance.lease_expired(50));
        assert!(instance.lease_expired(150));
        assert!(instance.acquire_lease("b", 200, 100).is_ok());
        instance.release_lease("b");
        assert!(instance.acquire_lease("c", 300, 100).is_ok());
    }

    #[test]
    fn retry_resets_one_step_and_clears_failure() {
        let mut instance = instance();
        instance.begin(11).unwrap();
        instance.fail(12, "boom");
        assert!(instance.retry_step(13, 1).is_ok());
        assert_eq!(instance.state, InstanceState::Running);
        assert!(instance.failure.is_none());
    }
}
