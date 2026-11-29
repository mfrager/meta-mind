//! Runtime-provided tool definitions.
//!
//! Backends contribute tools (first: `bash`) through this shape. The run
//! coordinator (Phase 4) turns them into model-visible tools and routes
//! execution through Meta-Mind authorization, logging, and the environment
//! manager — never directly to the backend.

use serde::{Deserialize, Serialize};

/// What a state-changing tool may affect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolClassification {
    /// Reads only.
    ReadOnly,
    /// Mutates environment state.
    Mutating,
    /// Touches systems beyond the environment.
    ExternalEffect,
}

/// Whether a tool may run concurrently with others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConcurrencyClass {
    /// Must run alone, in order. The v1 default.
    SequentialOnly,
    /// Explicitly safe to run concurrently.
    ParallelSafe,
}

/// One tool contributed by a runtime environment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeToolDef {
    /// Tool name as the model sees it.
    pub name: String,
    /// One-paragraph description, generated from capabilities/config.
    pub description: String,
    /// Draft 2020-12 JSON Schema for the tool input.
    pub parameters: serde_json::Value,
    /// Whether invoking it requires a live environment handle.
    pub requires_env: bool,
    /// State-change classification.
    pub classification: ToolClassification,
    /// Concurrency classification.
    pub concurrency: ConcurrencyClass,
}

/// Input JSON Schema for the v1 `bash` tool. Frozen as v1: changes need an ADR.
pub fn bash_tool_json_schema() -> serde_json::Value {
    serde_json::json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "type": "object",
        "properties": {
            "command": {"type": "string", "description": "Shell command or script to execute."},
            "cwd": {"type": "string", "description": "Working-directory override within the environment scope."},
            "timeout_ms": {"type": "integer", "minimum": 1, "description": "Timeout override in milliseconds."}
        },
        "required": ["command"],
        "additionalProperties": false
    })
}

/// The v1 `bash` tool definition: structured stdout/stderr/exit-status
/// results with truncation metadata. Never exposes backend internals.
pub fn bash_tool_def() -> RuntimeToolDef {
    RuntimeToolDef {
        name: "bash".into(),
        description: "Execute a shell command in the run's isolated virtual-shell environment. \
            Returns stdout, stderr, exit status, and truncation metadata. One command per call; \
            state (cwd, variables, files) persists across calls in the same environment."
            .into(),
        parameters: bash_tool_json_schema(),
        requires_env: true,
        classification: ToolClassification::Mutating,
        concurrency: ConcurrencyClass::SequentialOnly,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bash_tool_shape_is_v1_stable() {
        let def = bash_tool_def();
        assert_eq!(def.name, "bash");
        assert!(def.requires_env);
        assert_eq!(def.classification, ToolClassification::Mutating);
        assert_eq!(def.concurrency, ConcurrencyClass::SequentialOnly);
        let schema = &def.parameters;
        assert_eq!(
            schema["properties"]["command"]["type"],
            serde_json::Value::String("string".into())
        );
        assert!(schema["required"]
            .as_array()
            .unwrap()
            .contains(&serde_json::Value::String("command".into())));
        assert_eq!(
            schema["additionalProperties"],
            serde_json::Value::Bool(false)
        );
    }
}
