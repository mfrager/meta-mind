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

/// Input JSON Schema for the `bash` tool (Freehand Appendix B, frozen).
/// `bash(command: string, timeout_s?: integer)`: `command` runs via
/// `bash -lc`; `timeout_s` is model-set, 1–86400 s, default 120 s.
/// Replying without invoking `bash` ends the turn cleanly.
pub fn bash_tool_json_schema() -> serde_json::Value {
    serde_json::json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "type": "object",
        "properties": {
            "command": {"type": "string", "description": "Shell command or script to execute via bash -lc."},
            "timeout_s": {"type": "integer", "minimum": 1, "maximum": 86400, "description": "Model-set execution timeout in seconds (1-86400, default 120)."}
        },
        "required": ["command"],
        "additionalProperties": false
    })
}

/// Default per-call timeout in seconds when `timeout_s` is omitted.
pub const BASH_DEFAULT_TIMEOUT_S: u64 = 120;

/// Maximum model-set timeout in seconds (Freehand Appendix B).
pub const BASH_MAX_TIMEOUT_S: u64 = 86_400;

/// The `bash` tool definition: single general primitive. Model sets its own
/// timeout per command; replying without a call ends the turn cleanly.
pub fn bash_tool_def() -> RuntimeToolDef {
    RuntimeToolDef {
        name: "bash".into(),
        description: "Execute command via bash -lc inside the task working directory and return combined stdout/stderr with the exit code. \
            Omit timeout_s for the 120-second default; set 1-86400 seconds per workload. \
            Replying without invoking bash ends the turn cleanly."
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
        assert_eq!(
            schema["properties"]["timeout_s"]["type"],
            serde_json::Value::String("integer".into())
        );
        assert_eq!(
            schema["properties"]["timeout_s"]["minimum"],
            serde_json::json!(1)
        );
        assert_eq!(
            schema["properties"]["timeout_s"]["maximum"],
            serde_json::json!(86400)
        );
        assert!(schema["required"]
            .as_array()
            .unwrap()
            .contains(&serde_json::Value::String("command".into())));
        assert_eq!(
            schema["additionalProperties"],
            serde_json::Value::Bool(false)
        );
        // Frozen Freehand shape: exactly command + timeout_s.
        let props = schema["properties"].as_object().unwrap();
        assert_eq!(
            props.len(),
            2,
            "bash schema is exactly (command, timeout_s)"
        );
    }
}
