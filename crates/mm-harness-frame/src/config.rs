//! `HarnessConfig`: the P11 config block (§4 P11 Config).

use serde::{Deserialize, Serialize};

/// HarnessFrame tunables (host-set, model-read).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HarnessConfig {
    /// `harness.compose.correction_rounds` (default 2).
    pub correction_rounds: u32,
    /// `harness.max_ops` (default 8).
    pub max_ops: usize,
    /// `harness.compiler.strict` (default true).
    pub strict: bool,
    /// `harness.guards.enforced_host_side` (default true, never clearable).
    pub guards_enforced_host_side: bool,
    /// `harness.admission.min_delta` (default 0.0).
    pub admission_min_delta: f64,
}

impl Default for HarnessConfig {
    fn default() -> Self {
        Self {
            correction_rounds: 2,
            max_ops: 8,
            strict: true,
            guards_enforced_host_side: true,
            admission_min_delta: 0.0,
        }
    }
}
