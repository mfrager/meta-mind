//! Capability advertisement for agent-loop implementations.
//!
//! A loop advertises what it can do via [`AgentLoopCapabilities`]. Callers
//! state what they need via [`RequiredCapabilities`]. Resolution fails with a
//! structured "missing: [...]" error instead of silently degrading.

use serde::{Deserialize, Serialize};

/// What one loop implementation can do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentLoopCapabilities {
    /// Streams assistant deltas as they arrive.
    pub streaming: bool,
    /// Supports tool middleware (auth/logging wrappers around tool calls).
    pub tool_middleware: bool,
    /// Can execute independent tool calls concurrently.
    pub parallel_tools: bool,
    /// Accepts steering input while running.
    pub steering: bool,
    /// Can resume from a persisted checkpoint.
    pub resumable: bool,
    /// Can spawn sub-agents.
    pub sub_agents: bool,
    /// Refreshes dynamic context before each model request.
    pub context_refresh: bool,
    /// Upper bound on model requests per run, if the loop enforces its own.
    pub max_model_requests: Option<u32>,
}

impl Default for AgentLoopCapabilities {
    fn default() -> Self {
        Self {
            streaming: true,
            tool_middleware: true,
            parallel_tools: false,
            steering: false,
            resumable: false,
            sub_agents: false,
            context_refresh: true,
            max_model_requests: None,
        }
    }
}

impl AgentLoopCapabilities {
    /// The minimal viable loop: streaming + middleware + context refresh.
    pub fn minimal() -> Self {
        Self::default()
    }

    /// A loop that supports every optional behavior.
    pub fn full() -> Self {
        Self {
            streaming: true,
            tool_middleware: true,
            parallel_tools: true,
            steering: true,
            resumable: true,
            sub_agents: true,
            context_refresh: true,
            max_model_requests: None,
        }
    }

    /// Names of the required capabilities this implementation lacks.
    pub fn missing(&self, required: &RequiredCapabilities) -> Vec<String> {
        let mut missing = Vec::new();
        if required.streaming && !self.streaming {
            missing.push("streaming".to_owned());
        }
        if required.parallel_tools && !self.parallel_tools {
            missing.push("parallel_tools".to_owned());
        }
        if required.resumable && !self.resumable {
            missing.push("resumable".to_owned());
        }
        if required.sub_agents && !self.sub_agents {
            missing.push("sub_agents".to_owned());
        }
        if required.context_refresh && !self.context_refresh {
            missing.push("context_refresh".to_owned());
        }
        missing
    }

    /// Whether every required capability is present.
    pub fn satisfies(&self, required: &RequiredCapabilities) -> bool {
        self.missing(required).is_empty()
    }
}

/// What a run needs from its loop. Only set fields you actually need.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RequiredCapabilities {
    /// The run needs streamed deltas.
    pub streaming: bool,
    /// The run needs concurrent tool execution.
    pub parallel_tools: bool,
    /// The run needs checkpoint resume.
    pub resumable: bool,
    /// The run needs sub-agents.
    pub sub_agents: bool,
    /// The run needs per-request context refresh.
    pub context_refresh: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_loop_is_sequential_and_non_resumable() {
        let caps = AgentLoopCapabilities::default();
        assert!(caps.streaming);
        assert!(!caps.parallel_tools);
        assert!(!caps.resumable);
    }

    #[test]
    fn missing_reports_every_gap() {
        let caps = AgentLoopCapabilities::default();
        let required = RequiredCapabilities {
            parallel_tools: true,
            resumable: true,
            ..Default::default()
        };
        assert_eq!(
            missing_sorted(&caps, &required),
            vec!["parallel_tools", "resumable"]
        );
        assert!(!caps.satisfies(&required));
        assert!(AgentLoopCapabilities::full().satisfies(&required));
    }

    fn missing_sorted(caps: &AgentLoopCapabilities, req: &RequiredCapabilities) -> Vec<String> {
        let mut missing = caps.missing(req);
        missing.sort();
        missing
    }

    #[test]
    fn caps_round_trip_through_json() {
        let caps = AgentLoopCapabilities::full();
        let back: AgentLoopCapabilities =
            serde_json::from_value(serde_json::to_value(&caps).unwrap()).unwrap();
        assert_eq!(caps, back);
    }
}
