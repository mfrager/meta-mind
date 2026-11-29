//! Coordinator errors: setup failures only.
//!
//! Once the loop starts, every outcome — cancellation, budget exhaustion,
//! provider failure, tool failure — becomes a [`RunOutcome`][crate::RunOutcome] with a terminal
//! reason, never an `Err`. `Err` is reserved for failures *before* the run:
//! unresolvable loop/env, environment startup, and internal bugs.

use mm_runtime_environment::EnvironmentError;

/// What can go wrong before a run starts.
#[derive(Debug, thiserror::Error)]
pub enum CoordinatorError {
    /// Unknown loop/env id, missing capabilities, or scope mismatch.
    #[error("unsupported: {0}")]
    Unsupported(String),
    /// The environment failed to start or settle.
    #[error("environment error: {0}")]
    Env(#[from] EnvironmentError),
    /// The run panicked or the harness broke; never a run outcome.
    #[error("internal error: {0}")]
    Internal(String),
}

/// A run that produced an outcome even though the loop reported an error.
///
/// Kept next to the error type so the mapping rule is reviewed in one place:
/// every [`AgentLoopError`][mm_agent::AgentLoopError] raised *by the loop*
/// becomes a terminal reason; only `Unsupported`/`Internal` escape as `Err`.
pub fn outcome_for_loop_error(error: mm_agent::AgentLoopError, timed_out: bool) -> LoopFailure {
    use mm_agent::AgentLoopError as E;
    let reason = match &error {
        E::Cancelled if timed_out => mm_agent::TerminationReason::TimeBudgetExhausted,
        E::Cancelled => mm_agent::TerminationReason::Cancelled,
        E::BudgetExhausted(_) => mm_agent::TerminationReason::MaxIterations,
        E::Provider(_) => mm_agent::TerminationReason::ProviderFailure,
        E::Tool(_) => mm_agent::TerminationReason::ToolFailure,
        E::PolicyDenied(_) => mm_agent::TerminationReason::PolicyTerminated,
        E::Unsupported(message) | E::Internal(message) => {
            return LoopFailure::Setup(message.clone());
        }
        E::Context(message) => {
            return LoopFailure::Setup(format!("context service failed: {message}"));
        }
    };
    LoopFailure::Outcome(reason, error.to_string())
}

/// A loop failure classified as either a terminal run outcome or a setup
/// error that must surface as `Err`.
#[derive(Debug)]
pub enum LoopFailure {
    /// The run ended; record this reason with the detail attached.
    Outcome(mm_agent::TerminationReason, String),
    /// The run never meaningfully started; fail the `run()` call.
    Setup(String),
}

/// An empty terminal result used when the loop produced no messages
/// (it errored instead of returning).
pub fn empty_result(
    termination: mm_agent::TerminationReason,
    detail: &str,
) -> mm_agent::AgentRunResult {
    let _ = detail;
    mm_agent::AgentRunResult {
        messages: Vec::new(),
        termination,
        usage: mm_llm_usage_default(),
        tool_summary: mm_agent::ToolCallSummary::default(),
        artifacts: Vec::new(),
    }
}

fn mm_llm_usage_default() -> mm_llm::Usage {
    mm_llm::Usage::default()
}
