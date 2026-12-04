//! DevFrame configuration (§4 P6 config block).

/// DevFrame configuration with plan defaults.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DevConfig {
    /// Component granularity (`file` default; `module`/`package` allowed).
    pub granularity: String,
    /// Max activated components per task.
    pub max_activated: usize,
    /// Revision budget `B`.
    pub revision_budget: u32,
    /// Parallel edits to the same snapshot (1 = serialized).
    pub parallel_edits: usize,
    /// Held-out tests are hidden from the model (`hidden`).
    pub holdout_tests: String,
    /// Per-command timeout for build/test/lint/repro (ms).
    pub command_timeout_ms: u64,
}

impl Default for DevConfig {
    fn default() -> Self {
        Self {
            granularity: "file".into(),
            max_activated: 24,
            revision_budget: 3,
            parallel_edits: 1,
            holdout_tests: "hidden".into(),
            command_timeout_ms: 120_000,
        }
    }
}
