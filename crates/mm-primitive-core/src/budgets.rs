//! Budgets and accounting (§2.6). Every frame returns a `UsageRecord`;
//! the coordinator enforces ceilings before each model call and execution.

/// Per-invocation budget.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct InvocationBudget {
    /// Max model calls.
    pub model_calls: u64,
    /// Max input tokens.
    pub input_tokens: u64,
    /// Max output tokens.
    pub output_tokens: u64,
    /// Max wall time (ms).
    pub wall_ms: u64,
    /// Max executions.
    pub executions: u64,
    /// Max cost (micro-dollars).
    pub cost_micros: u64,
}

impl Default for InvocationBudget {
    fn default() -> Self {
        Self {
            model_calls: 4,
            input_tokens: 8_000,
            output_tokens: 2_000,
            wall_ms: 60_000,
            executions: 4,
            cost_micros: 50_000,
        }
    }
}

/// Metered cost of one invocation. Assessment cost is attributed to
/// composition, execution cost to execution (§2.6).
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UsageRecord {
    /// Model calls.
    pub model_calls: u64,
    /// Input tokens.
    pub input_tokens: u64,
    /// Output tokens.
    pub output_tokens: u64,
    /// Cost (micro-dollars).
    pub cost_micros: u64,
    /// Wall time (ms).
    pub wall_ms: u64,
    /// Executions run.
    pub executions: u64,
}

impl UsageRecord {
    /// Add two records (composition + execution rollups).
    #[must_use]
    pub fn saturating_add(&self, other: &Self) -> Self {
        Self {
            model_calls: self.model_calls.saturating_add(other.model_calls),
            input_tokens: self.input_tokens.saturating_add(other.input_tokens),
            output_tokens: self.output_tokens.saturating_add(other.output_tokens),
            cost_micros: self.cost_micros.saturating_add(other.cost_micros),
            wall_ms: self.wall_ms.saturating_add(other.wall_ms),
            executions: self.executions.saturating_add(other.executions),
        }
    }
}
