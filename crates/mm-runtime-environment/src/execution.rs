//! Execution requests, results, and the idempotency rule.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// One execution against an environment instance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutionRequest {
    /// Shell command or script.
    pub command: String,
    /// Working-directory override (scoped; rejected when escaping).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Environment variable delta for this execution.
    #[serde(default)]
    pub env_delta: HashMap<String, String>,
    /// Standard input, if the backend supports it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stdin: Option<String>,
    /// Timeout override in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    /// Output cap override in bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_limit_bytes: Option<usize>,
    /// Stable idempotency key, derived from run + tool-call ids.
    pub idempotency_key: String,
}

impl ExecutionRequest {
    /// Build a request with an explicit idempotency key.
    pub fn new(command: impl Into<String>, idempotency_key: impl Into<String>) -> Self {
        Self {
            command: command.into(),
            cwd: None,
            env_delta: HashMap::new(),
            stdin: None,
            timeout_ms: None,
            output_limit_bytes: None,
            idempotency_key: idempotency_key.into(),
        }
    }

    /// The derivation rule every backend must honor: `{run_id}:{tool_call_id}`.
    pub fn idempotency_key_for(run_id: &str, tool_call_id: &str) -> String {
        format!("{run_id}:{tool_call_id}")
    }
}

/// Whether and how output was truncated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TruncationInfo {
    /// Whether output was cut to fit the limit.
    pub truncated: bool,
    /// Bytes kept inline.
    pub bytes_kept: usize,
    /// Total bytes produced before truncation.
    pub bytes_total: usize,
}

/// Resource consumption of one execution plus session accumulators.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceUsage {
    /// Commands executed in the session so far.
    pub commands_used: u64,
    /// Output bytes produced in the session so far.
    pub output_bytes: u64,
    /// Wall-clock duration of this execution in milliseconds.
    pub duration_ms: u64,
}

/// The structured outcome of one execution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutionResult {
    /// Standard output (possibly truncated).
    pub stdout: String,
    /// Standard error (possibly truncated).
    pub stderr: String,
    /// Exit status.
    pub exit_status: i32,
    /// Truncation detail.
    pub truncated: TruncationInfo,
    /// Resource detail.
    pub resource_usage: ResourceUsage,
    /// Whether cancellation was requested.
    pub cancelled: bool,
    /// Whether execution actually stopped (never claim stop when it
    /// continued).
    pub stopped: bool,
}

impl ExecutionResult {
    /// Whether the command reported success.
    pub fn success(&self) -> bool {
        !self.cancelled && self.exit_status == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idempotency_keys_are_scoped_to_run_and_call() {
        assert_eq!(
            ExecutionRequest::idempotency_key_for("r1", "c1"),
            "r1:c1".to_owned()
        );
        assert_ne!(
            ExecutionRequest::idempotency_key_for("r1", "c1"),
            ExecutionRequest::idempotency_key_for("r2", "c1")
        );
    }
}
