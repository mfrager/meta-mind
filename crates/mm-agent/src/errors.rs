//! The agent-loop error taxonomy.
//!
//! Variants stay distinct on purpose: unknown tools, invalid arguments,
//! denied operations, missing environments, execution failures, and
//! cancellations must never collapse into one ambiguous error.

/// What can go wrong in or around an agent loop.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AgentLoopError {
    /// A required capability or operation is not supported.
    #[error("unsupported: {0}")]
    Unsupported(String),
    /// A run budget was exhausted.
    #[error("budget exhausted: {0}")]
    BudgetExhausted(String),
    /// The run was cancelled.
    #[error("cancelled")]
    Cancelled,
    /// The model gateway reported a failure.
    #[error("provider error: {0}")]
    Provider(String),
    /// Tool execution failed.
    #[error("tool error: {0}")]
    Tool(String),
    /// Policy denied the operation.
    #[error("policy denied: {0}")]
    PolicyDenied(String),
    /// Context refresh failed.
    #[error("context error: {0}")]
    Context(String),
    /// Anything else. Never a relabelled variant of the above.
    #[error("internal: {0}")]
    Internal(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_variant_has_a_distinct_display() {
        let variants = [
            AgentLoopError::Unsupported("x".into()),
            AgentLoopError::BudgetExhausted("x".into()),
            AgentLoopError::Cancelled,
            AgentLoopError::Provider("x".into()),
            AgentLoopError::Tool("x".into()),
            AgentLoopError::PolicyDenied("x".into()),
            AgentLoopError::Context("x".into()),
            AgentLoopError::Internal("x".into()),
        ];
        let mut displays: Vec<String> = variants.iter().map(ToString::to_string).collect();
        displays.sort();
        displays.dedup();
        assert_eq!(displays.len(), variants.len());
    }
}
