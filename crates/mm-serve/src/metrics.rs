//! Minimal in-process counters.
//!
//! The old metrics registry retired with the controller. These counters are
//! exposure-only and never drive behavior.

use std::sync::atomic::{AtomicU64, Ordering};

/// The counters the health route exposes.
///
/// Phase 3 adds the primitive rollout feed: `telemetry_dropped` (agentstream
/// append failures the run survived) and `primitive_denied_steps` (policy
/// denials, the denial-rate numerator). Both are exposure-only.
#[derive(Debug, Default)]
pub struct Metrics {
    turns_started: AtomicU64,
    turns_completed: AtomicU64,
    turns_failed: AtomicU64,
    runs_started: AtomicU64,
    runs_completed: AtomicU64,
    runs_failed: AtomicU64,
    plugin_ops: AtomicU64,
    telemetry_dropped: AtomicU64,
    primitive_denied: AtomicU64,
}

impl Metrics {
    /// Record a started turn.
    pub fn turn_started(&self) {
        self.turns_started.fetch_add(1, Ordering::Relaxed);
    }

    /// Record a completed turn.
    pub fn turn_completed(&self) {
        self.turns_completed.fetch_add(1, Ordering::Relaxed);
    }

    /// Record a failed turn.
    pub fn turn_failed(&self) {
        self.turns_failed.fetch_add(1, Ordering::Relaxed);
    }

    /// Turns started.
    pub fn started(&self) -> u64 {
        self.turns_started.load(Ordering::Relaxed)
    }

    /// Turns completed.
    pub fn completed(&self) -> u64 {
        self.turns_completed.load(Ordering::Relaxed)
    }

    /// Turns failed.
    pub fn failed(&self) -> u64 {
        self.turns_failed.load(Ordering::Relaxed)
    }

    /// Record a started coordinated run.
    pub fn run_started(&self) {
        self.runs_started.fetch_add(1, Ordering::Relaxed);
    }

    /// Record a coordinated run by terminal reason (completed vs failed).
    pub fn run_completed(&self, termination: mm_agent::TerminationReason) {
        use mm_agent::TerminationReason as Reason;
        let _ = match termination {
            Reason::Completed | Reason::ModelStop => {
                self.runs_completed.fetch_add(1, Ordering::Relaxed)
            }
            _ => self.runs_failed.fetch_add(1, Ordering::Relaxed),
        };
    }

    /// Record a coordinated run that never produced an outcome.
    pub fn run_failed(&self) {
        self.runs_failed.fetch_add(1, Ordering::Relaxed);
    }

    /// Coordinated runs started.
    pub fn runs_started_count(&self) -> u64 {
        self.runs_started.load(Ordering::Relaxed)
    }

    /// Coordinated runs completed.
    pub fn runs_completed_count(&self) -> u64 {
        self.runs_completed.load(Ordering::Relaxed)
    }

    /// Coordinated runs failed.
    pub fn runs_failed_count(&self) -> u64 {
        self.runs_failed.load(Ordering::Relaxed)
    }

    /// Record one operator plugin lifecycle call.
    pub fn plugin_op(&self) {
        self.plugin_ops.fetch_add(1, Ordering::Relaxed);
    }

    /// Operator plugin lifecycle calls served.
    pub fn plugin_ops_count(&self) -> u64 {
        self.plugin_ops.load(Ordering::Relaxed)
    }

    /// Record survived telemetry loss (append failures that never fail a run).
    pub fn record_telemetry_dropped(&self, count: u64) {
        self.telemetry_dropped.fetch_add(count, Ordering::Relaxed);
    }

    /// Survived telemetry append failures since boot.
    pub fn telemetry_dropped_count(&self) -> u64 {
        self.telemetry_dropped.load(Ordering::Relaxed)
    }

    /// Record policy-denied primitive steps (denial-rate numerator).
    pub fn record_primitive_denied(&self, count: u64) {
        self.primitive_denied.fetch_add(count, Ordering::Relaxed);
    }

    /// Policy-denied primitive steps since boot.
    pub fn primitive_denied_count(&self) -> u64 {
        self.primitive_denied.load(Ordering::Relaxed)
    }
}
