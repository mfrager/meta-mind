//! Configuration for selecting and tuning agent loops.
//!
//! Mirrors the `[agent]` table from the implementation plan. Loop selection
//! and environment selection stay independent: nothing here names a runtime
//! environment backend.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

use crate::errors::AgentLoopError;
use crate::ids::AgentLoopId;

/// Per-implementation tuning knobs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LoopTableConfig {
    /// Tool execution strategy understood by the loop (`"sequential"` v1).
    pub tool_execution: String,
    /// Whether the loop reports repetition / stalls.
    pub loop_detection: bool,
}

impl Default for LoopTableConfig {
    fn default() -> Self {
        Self {
            tool_execution: "sequential".into(),
            loop_detection: true,
        }
    }
}

/// The `[agent]` configuration table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AgentConfig {
    /// Default loop id (e.g. `"yoagent"`).
    pub default_loop: String,
    /// Default iteration budget.
    pub max_iterations: u32,
    /// Default output-token budget.
    pub max_tokens: u32,
    /// Default wall-clock budget in seconds.
    pub timeout_seconds: u64,
    /// Per-implementation tables, keyed by loop id.
    pub loops: HashMap<String, LoopTableConfig>,
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            default_loop: "yoagent".into(),
            max_iterations: 40,
            max_tokens: 32_000,
            timeout_seconds: 900,
            loops: HashMap::new(),
        }
    }
}

impl AgentConfig {
    /// Parse `[agent]` TOML. Unknown top-level keys are rejected loudly.
    pub fn from_toml_str(text: &str) -> Result<Self, AgentLoopError> {
        toml::from_str(text).map_err(|error| AgentLoopError::Internal(error.to_string()))
    }

    /// Validate cross-field invariants. Returns the default loop id.
    pub fn validate(&self) -> Result<AgentLoopId, AgentLoopError> {
        if self.default_loop.trim().is_empty() {
            return Err(AgentLoopError::Internal(
                "agent.default_loop must not be empty".into(),
            ));
        }
        if self.max_iterations == 0 {
            return Err(AgentLoopError::Internal(
                "agent.max_iterations must be > 0".into(),
            ));
        }
        for (name, table) in &self.loops {
            if table.tool_execution != "sequential" {
                return Err(AgentLoopError::Unsupported(format!(
                    "agent loop `{name}` requests tool_execution `{}`: only `sequential` is supported in v1",
                    table.tool_execution
                )));
            }
        }
        Ok(AgentLoopId::new(self.default_loop.clone()))
    }

    /// Tuning for one loop, or the defaults when unconfigured.
    pub fn loop_config(&self, id: &AgentLoopId) -> LoopTableConfig {
        self.loops.get(id.as_str()).cloned().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_config_parses_and_validates() {
        let config = AgentConfig::from_toml_str(
            r#"
default_loop = "yoagent"
max_iterations = 40
max_tokens = 32000
timeout_seconds = 900

[loops.yoagent]
tool_execution = "sequential"
loop_detection = true
"#,
        )
        .unwrap();
        assert_eq!(config.validate().unwrap().as_str(), "yoagent");
        assert!(
            config
                .loop_config(&AgentLoopId::new("yoagent"))
                .loop_detection
        );
    }

    #[test]
    fn empty_default_loop_is_rejected() {
        let config = AgentConfig {
            default_loop: String::new(),
            ..AgentConfig::default()
        };
        assert!(config.validate().is_err());
    }

    #[test]
    fn non_sequential_execution_is_unsupported_in_v1() {
        let mut config = AgentConfig::default();
        config.loops.insert(
            "yoagent".into(),
            LoopTableConfig {
                tool_execution: "parallel".into(),
                loop_detection: true,
            },
        );
        let error = config.validate().unwrap_err();
        assert!(matches!(error, AgentLoopError::Unsupported(_)));
    }
}
