//! Graph configuration (§4 P5 config block).

/// Graph/scheduler configuration with plan defaults.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct GraphConfig {
    /// Max nodes per graph.
    pub max_nodes: usize,
    /// Max nodes executed concurrently.
    pub max_parallel: usize,
    /// Max rounds per run.
    pub max_rounds: u32,
    /// Revision budget `B` (Eq. 6).
    pub revision_budget: u32,
    /// Max executions of one node before it is retired.
    pub max_attempts_per_node: u32,
    /// Per-node execution timeout (ms).
    pub node_timeout_ms: u64,
    /// Same-round delivery of messages (O5).
    pub same_round_delivery: bool,
    /// Graphs must declare an entry point.
    pub requires_entry_point: bool,
    /// Max rationale chars (v5.1 explainability).
    pub rationale_max_chars: usize,
    /// Composition helper runs dry-run by default.
    pub dry_run: bool,
    /// Composition is never automatic (O12): nothing composes unless the
    /// model or a host policy for a declared task class asks.
    pub auto: bool,
}

impl Default for GraphConfig {
    fn default() -> Self {
        Self {
            max_nodes: 32,
            max_parallel: 4,
            max_rounds: 8,
            revision_budget: 3,
            max_attempts_per_node: 3,
            node_timeout_ms: 60_000,
            same_round_delivery: true,
            requires_entry_point: true,
            rationale_max_chars: 280,
            dry_run: true,
            auto: false,
        }
    }
}
