//! The normalized run result.
//!
//! A loop reports how the model run ended via [`TerminationReason`]. Deciding
//! whether the user's objective was achieved is **not** the loop's job: a
//! model's stop finish reason only ends the current assistant response. The
//! coordinator (Phase 4) inspects the terminal result plus required
//! postconditions before marking a task complete.

use serde::{Deserialize, Serialize};
use std::fmt;

use crate::request::AgentMessage;

/// Why a run ended. Exactly one applies; loops must not report success merely
/// because they returned without an exception.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminationReason {
    /// The loop finished normally and believes the task is done.
    Completed,
    /// The model stopped without tool calls; the coordinator still decides
    /// whether the task is complete.
    ModelStop,
    /// The model explicitly handed off (to a user, approver, or sub-agent).
    Handoff,
    /// Iteration or model-request budget exhausted.
    MaxIterations,
    /// Token budget exhausted.
    TokenBudgetExhausted,
    /// Wall-clock budget exhausted.
    TimeBudgetExhausted,
    /// The run was cancelled.
    Cancelled,
    /// The model gateway failed terminally.
    ProviderFailure,
    /// A tool failure ended the run.
    ToolFailure,
    /// Policy terminated the run.
    PolicyTerminated,
}

impl fmt::Display for TerminationReason {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::Completed => "completed",
            Self::ModelStop => "model_stop",
            Self::Handoff => "handoff",
            Self::MaxIterations => "max_iterations",
            Self::TokenBudgetExhausted => "token_budget_exhausted",
            Self::TimeBudgetExhausted => "time_budget_exhausted",
            Self::Cancelled => "cancelled",
            Self::ProviderFailure => "provider_failure",
            Self::ToolFailure => "tool_failure",
            Self::PolicyTerminated => "policy_terminated",
        };
        formatter.write_str(name)
    }
}

/// Aggregate tool activity for a run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCallSummary {
    /// Total tool calls issued.
    pub total: u32,
    /// Calls that completed successfully.
    pub succeeded: u32,
    /// Calls that failed during execution.
    pub failed: u32,
    /// Calls refused by policy.
    pub denied: u32,
}

/// The terminal output of one run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentRunResult {
    /// Final assistant messages.
    pub messages: Vec<AgentMessage>,
    /// Exactly why the run ended.
    pub termination: TerminationReason,
    /// Aggregate model usage.
    pub usage: mm_llm::Usage,
    /// Aggregate tool activity.
    pub tool_summary: ToolCallSummary,
    /// References to produced artifacts.
    #[serde(default)]
    pub artifacts: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Adding a variant without handling it here must fail this test after the
    /// author updates the list below: every reason needs a stable rendering.
    #[test]
    fn every_termination_reason_has_a_stable_name() {
        let reasons = vec![
            (TerminationReason::Completed, "completed"),
            (TerminationReason::ModelStop, "model_stop"),
            (TerminationReason::Handoff, "handoff"),
            (TerminationReason::MaxIterations, "max_iterations"),
            (
                TerminationReason::TokenBudgetExhausted,
                "token_budget_exhausted",
            ),
            (
                TerminationReason::TimeBudgetExhausted,
                "time_budget_exhausted",
            ),
            (TerminationReason::Cancelled, "cancelled"),
            (TerminationReason::ProviderFailure, "provider_failure"),
            (TerminationReason::ToolFailure, "tool_failure"),
            (TerminationReason::PolicyTerminated, "policy_terminated"),
        ];
        // If a variant is added, this length must be updated alongside it.
        assert_eq!(reasons.len(), 10);
        for (reason, name) in reasons {
            assert_eq!(reason.to_string(), name);
            assert_eq!(
                serde_json::to_value(reason).unwrap(),
                serde_json::Value::String(name.into())
            );
        }
    }
}
