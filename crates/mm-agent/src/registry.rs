//! The [`AgentLoop`] trait and [`AgentLoopRegistry`].
//!
//! The registry resolves the configured implementation per agent profile,
//! project, or run, validates that its required capabilities are available,
//! and constructs failures as explicit [`crate::errors::AgentLoopError`]s
//! instead of silently ignoring unsupported configuration.

use std::collections::HashMap;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

use crate::capabilities::{AgentLoopCapabilities, RequiredCapabilities};
use crate::errors::AgentLoopError;
use crate::events::AgentEventSink;
use crate::ids::AgentLoopId;
use crate::request::AgentRunRequest;
use crate::result::AgentRunResult;
use crate::services::AgentRunServices;

/// One complete, bounded agent run.
///
/// The loop owns reasoning mechanics only: when to request another model
/// response, when to execute tools, and when the model-driven run has ended.
/// Prompt construction, conversation history, tool authorization, policy
/// enforcement, verification, and completion handling belong to Meta-Mind
/// services passed in via `services`.
#[async_trait::async_trait]
pub trait AgentLoop: Send + Sync + std::fmt::Debug {
    /// Stable implementation id (`"yoagent"`, `"native"`, ...).
    fn id(&self) -> AgentLoopId;

    /// What this implementation can do.
    fn capabilities(&self) -> AgentLoopCapabilities;

    /// Drive one run to a terminal result.
    async fn run(
        &self,
        request: AgentRunRequest,
        services: AgentRunServices,
        events: AgentEventSink,
        cancel: CancellationToken,
    ) -> Result<AgentRunResult, AgentLoopError>;
}

/// Resolves loop implementations by stable id and validates capabilities.
#[derive(Debug, Clone, Default)]
pub struct AgentLoopRegistry {
    loops: HashMap<String, Arc<dyn AgentLoop>>,
}

impl AgentLoopRegistry {
    /// An empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Register one implementation under its [`AgentLoop::id`].
    pub fn register(&mut self, implementation: Arc<dyn AgentLoop>) {
        self.loops
            .insert(implementation.id().as_str().to_owned(), implementation);
    }

    /// Implementation ids currently registered, sorted.
    pub fn ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.loops.keys().cloned().collect();
        ids.sort();
        ids
    }

    /// Resolve `id`, requiring `required` capabilities.
    ///
    /// Unknown ids and missing capabilities are explicit errors: the caller
    /// must pick another loop or relax its requirements.
    pub fn resolve(
        &self,
        id: &AgentLoopId,
        required: &RequiredCapabilities,
    ) -> Result<Arc<dyn AgentLoop>, AgentLoopError> {
        let implementation = self
            .loops
            .get(id.as_str())
            .ok_or_else(|| AgentLoopError::Unsupported(format!("unknown agent loop `{id}`")))?;
        let missing = implementation.capabilities().missing(required);
        if missing.is_empty() {
            Ok(Arc::clone(implementation))
        } else {
            Err(AgentLoopError::Unsupported(format!(
                "agent loop `{id}` is missing required capabilities: [{}]",
                missing.join(", ")
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::MockLoop;

    #[test]
    fn resolve_rejects_unknown_ids() {
        let registry = AgentLoopRegistry::new();
        let error = registry
            .resolve(&AgentLoopId::new("nope"), &RequiredCapabilities::default())
            .unwrap_err();
        assert!(matches!(error, AgentLoopError::Unsupported(_)));
        assert!(error.to_string().contains("nope"));
    }

    #[test]
    fn resolve_rejects_missing_capabilities_explicitly() {
        let mut registry = AgentLoopRegistry::new();
        registry.register(Arc::new(MockLoop::script(crate::mock::MockScript::done())));
        let required = RequiredCapabilities {
            parallel_tools: true,
            ..Default::default()
        };
        // MockLoop is sequential: the error must name the gap.
        if MockLoop::script(Default::default())
            .capabilities()
            .parallel_tools
        {
            return;
        }
        let error = registry
            .resolve(&AgentLoopId::new("mock"), &required)
            .unwrap_err();
        assert!(error.to_string().contains("parallel_tools"));
    }

    #[test]
    fn resolve_hands_out_the_registered_implementation() {
        let mut registry = AgentLoopRegistry::new();
        registry.register(Arc::new(MockLoop::script(crate::mock::MockScript::done())));
        let resolved = registry
            .resolve(&AgentLoopId::new("mock"), &RequiredCapabilities::default())
            .unwrap();
        assert_eq!(resolved.id().as_str(), "mock");
        assert_eq!(registry.ids(), vec!["mock".to_owned()]);
    }
}
