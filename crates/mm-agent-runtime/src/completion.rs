//! Completion: deterministic post-loop handling, never another model pass.
//!
//! [`run_checks`] evaluates the injected [`CompletionCheck`] hooks against
//! the terminal result — build/test/RDF/DB assertions supplied by the
//! project, as plain functions over [`AgentRunResult`]. [`settle_environment`]
//! then preserves, caches, or destroys the environment per its retention.
//! Neither function touches the model: this module must not gain model,
//! gateway, or provider dependencies (enforced by a source-grep test).
//!
//! [`AgentRunResult`]: mm_agent::AgentRunResult

use std::collections::HashMap;
use std::sync::Arc;

use mm_agent::AgentRunResult;
use mm_runtime_environment::{EnvironmentHandle, EnvironmentManager, RetentionPolicy};
use tokio::sync::Mutex;
use tracing::warn;

/// One deterministic postcondition.
pub struct CompletionCheck {
    /// Check name, recorded in the run record.
    pub name: String,
    /// The assertion: `Ok` passes, `Err(detail)` fails.
    pub check: Arc<dyn Fn(&AgentRunResult) -> Result<(), String> + Send + Sync>,
}

impl CompletionCheck {
    /// A named check around a plain function.
    pub fn new(
        name: impl Into<String>,
        check: impl Fn(&AgentRunResult) -> Result<(), String> + Send + Sync + 'static,
    ) -> Self {
        Self {
            name: name.into(),
            check: Arc::new(check),
        }
    }
}

impl std::fmt::Debug for CompletionCheck {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CompletionCheck")
            .field("name", &self.name)
            .finish()
    }
}

/// The outcome of one check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckOutcome {
    /// Check name.
    pub name: String,
    /// Whether it passed.
    pub passed: bool,
    /// Failure detail, when present.
    pub detail: Option<String>,
}

/// Evaluate every check; all run even when one fails.
pub fn run_checks(checks: &[CompletionCheck], result: &AgentRunResult) -> Vec<CheckOutcome> {
    checks
        .iter()
        .map(|check| match (check.check)(result) {
            Ok(()) => CheckOutcome {
                name: check.name.clone(),
                passed: true,
                detail: None,
            },
            Err(detail) => CheckOutcome {
                name: check.name.clone(),
                passed: false,
                detail: Some(detail),
            },
        })
        .collect()
}

/// Settle the environment after the run: destroy, cache, or leave live.
///
/// - `Ephemeral`: destroyed now; the handle is dead afterwards.
/// - `Session`: kept in the coordinator's session cache under
///   (`backend`, `session`) for the next run; cleaned by `cleanup_session`.
/// - `NamedWorkspace`: left live — the manager's name mapping owns reuse
///   (attach-or-create on the next start with the same name).
pub async fn settle_environment(
    manager: &Arc<dyn EnvironmentManager>,
    session_envs: &Mutex<HashMap<(String, String), EnvironmentHandle>>,
    backend: &str,
    session_id: &str,
    retention: &RetentionPolicy,
    handle: EnvironmentHandle,
) {
    match retention {
        RetentionPolicy::Ephemeral => {
            if let Err(error) = manager.stop(handle).await {
                warn!("ephemeral environment stop failed: {error}");
            }
        }
        RetentionPolicy::Session => {
            session_envs
                .lock()
                .await
                .insert((backend.to_owned(), session_id.to_owned()), handle);
        }
        RetentionPolicy::NamedWorkspace { .. } => {
            // Left live by design; reuse resolves through the manager.
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mm_agent::TerminationReason;

    fn result() -> AgentRunResult {
        AgentRunResult {
            messages: Vec::new(),
            termination: TerminationReason::ModelStop,
            usage: mm_llm::Usage::default(),
            tool_summary: mm_agent::ToolCallSummary::default(),
            artifacts: Vec::new(),
        }
    }

    #[test]
    fn all_checks_run_and_report_individually() {
        let checks = vec![
            CompletionCheck::new("always-passes", |_| Ok(())),
            CompletionCheck::new("always-fails", |_| Err("nope".into())),
        ];
        let outcomes = run_checks(&checks, &result());
        assert_eq!(outcomes.len(), 2);
        assert!(outcomes[0].passed);
        assert!(!outcomes[1].passed);
        assert_eq!(outcomes[1].detail.as_deref(), Some("nope"));
    }
}
