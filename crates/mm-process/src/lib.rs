//! `mm-process` — the durable process pipeline (Phase 5).
//!
//! Reusable process templates run as versioned instances with durable queues,
//! one supervisor per instance, step execution through the `mm-cme` turn
//! pipeline, wait conditions, sub-processes, and plan-to-process compilation.
//! Nothing here is on by default: `ProcessRegistry::start` refuses new work
//! unless `[process] enabled` (or `MM_PROCESS_V1`) is set.
//!
//! Slim adaptations, recorded here so they are deliberate rather than drift:
//!
//! - Storage is JSON files under a data root (`process/templates`,
//!   `process/instances`, `process/queues`, `process/steps`, `process/plans`).
//!   The full plan names an RDF named graph via `mm-data`; that store does not
//!   exist in this workspace, so JSON is authoritative instead.
//! - The instance state machine is hand-rolled (`Created`, `Running`,
//!   `Waiting`, `Paused`, `Completed`, `Failed`). The full plan reuses `mm-sm`
//!   snapshots; that crate is archived here.
//! - Step tools are the retained conversation-state tools. There is no
//!   `agent.run`, `data.*`, or `metamind.*` tool in this workspace, so steps
//!   cannot reach them; the scope check is still enforced per step.
//! - There is intentionally no backend-service runtime beyond the honest
//!   `backend_unavailable` stub (a plan non-goal), and no template
//!   marketplace (also a non-goal).

#![forbid(unsafe_code)]

pub mod config;
pub mod engine;
pub mod error;
pub mod instance;
pub mod plan;
pub mod plan_builder;
pub mod queue;
pub mod store;
pub mod template;

pub use config::ProcessConfig;
pub use engine::{Analytics, ProcessRegistry};
pub use error::{ProcessError, Result};
pub use instance::{InstanceState, ProcessInstance, StepExecution};
pub use plan::{compile_to_template, Plan, PlanStatus, PlanStructure};
pub use plan_builder::{PlanBuilder, PlanDraft, PlanType};
pub use queue::{InstanceQueue, QueueItem, QueueItemState};
pub use store::ProcessStore;
pub use template::{
    BatchConfig, InstanceConfig, ProcessStep, ProcessTemplate, ProcessType, StepType, WaitCondition,
};

/// Epoch milliseconds.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

/// Whether the process pipeline accepts new work.
///
/// The flag defaults to off; `[process] enabled = true` or `MM_PROCESS_V1=1`
/// turns it on. Disabling stops new starts; running instances pause.
pub fn process_v1_enabled(config: &ProcessConfig) -> bool {
    if let Ok(value) = std::env::var("MM_PROCESS_V1") {
        let value = value.trim().to_ascii_lowercase();
        return value == "1" || value == "true" || value == "yes" || value == "on";
    }
    config.process.enabled
}
