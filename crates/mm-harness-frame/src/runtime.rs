//! Runtime plane for P11 (§14.17): harness ops execute through the shell;
//! no new backend. Seed fallback is recorded, not silent.

use serde::{Deserialize, Serialize};

/// How one op ran (shell command, exit, effect).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpExecution {
    /// Op id.
    pub op: String,
    /// Shell command run.
    pub command: String,
    /// Exit code.
    pub exit_code: i32,
    /// Human-readable effect.
    pub effect: String,
}

/// A task run: executions plus whether the seed fallback was taken.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessRun {
    /// Task id.
    pub task: String,
    /// Per-op executions, in order.
    pub executions: Vec<OpExecution>,
    /// Seed fallback taken (with reason).
    pub fallback: Option<String>,
    /// Composition cost in the same unit as one actor attempt (permille).
    pub composition_permille: u64,
}

impl HarnessRun {
    /// Composition cost as a fraction of one actor attempt.
    #[must_use]
    pub fn composition_share(&self) -> f64 {
        f64::from(self.composition_permille as u32) / 1000.0
    }
}
