//! `MathConfig`: the P10 config block (§4 P10 Config).

use serde::{Deserialize, Serialize};

/// MathFrame tunables (host-set, model-read).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MathConfig {
    /// `math.max_compilations`: Lean budget per proof (default 10).
    pub max_compilations: u32,
    /// `math.runoff_top`: runoff window (default 10).
    pub runoff_top: usize,
    /// `math.selection.batch`: advertisement chunk size (default 16).
    pub selection_batch: usize,
    /// `math.forbid_sorry`: always true; kept explicit for audit.
    pub forbid_sorry: bool,
    /// `math.allowed_axioms`: kernel axioms beyond the default set.
    pub allowed_axioms: Vec<String>,
    /// Per-compilation host timeout (ms).
    pub compile_timeout_ms: u64,
}

impl Default for MathConfig {
    fn default() -> Self {
        Self {
            max_compilations: 10,
            runoff_top: 10,
            selection_batch: 16,
            forbid_sorry: true,
            allowed_axioms: vec![
                "propext".into(),
                "Classical.choice".into(),
                "Quot.sound".into(),
            ],
            compile_timeout_ms: 120_000,
        }
    }
}
