//! The `bash` tool adapter: argument validation and result rendering over the
//! frozen v1 contract.
//!
//! The definition itself lives in Phase 1's contracts
//! ([`RuntimeToolDef`], [`bash_tool_def`]) and is reused verbatim — this
//! crate must never fork the schema. What this module owns is the backend
//! side: strict argument validation (distinct errors that never reach the
//! interpreter), request building with the run idempotency rule, and result
//! rendering with exact truncation metadata.
//!
//! Backend policy (not schema): commands are capped at 256 KiB and timeout
//! overrides at 300 s before they reach the interpreter; the effective
//! timeout additionally tightens to the environment timeout, and bashkit's
//! own input gate backstops both as `LimitExceeded`.

use mm_runtime_environment::{EnvironmentError, ExecutionRequest, ExecutionResult};

pub use mm_runtime_environment::{bash_tool_def, RuntimeToolDef};

/// Tool name exposed to loops (mirrors the frozen contract).
pub const BASH_TOOL_NAME: &str = "bash";

/// Maximum accepted command size in bytes (backend input gate).
pub const MAX_COMMAND_BYTES: usize = 256 * 1024;

/// Maximum per-call timeout a tool call may request (Freehand Appendix B:
/// the model sets 1-86400 s per command; the outer wall-clock stays the
/// only host kill).
pub const MAX_TIMEOUT_MS: u64 = 86_400_000;

/// Validated `bash` tool arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BashToolArgs {
    /// Shell command or script.
    pub command: String,
    /// Scoped working-directory override.
    pub cwd: Option<String>,
    /// Per-call timeout override in milliseconds.
    pub timeout_ms: Option<u64>,
}

/// Why tool arguments were rejected. Distinct from execution failures: these
/// never reach the backend.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BashToolArgError {
    /// The payload is not a JSON object.
    #[error("bash arguments must be an object")]
    NotAnObject,
    /// `command` is missing or not a string.
    #[error("bash `command` is required and must be a string")]
    MissingCommand,
    /// `command` is empty or whitespace-only.
    #[error("bash `command` must not be empty")]
    EmptyCommand,
    /// `command` exceeds [`MAX_COMMAND_BYTES`].
    #[error("bash `command` exceeds 262144 bytes")]
    CommandTooLong,
    /// An unexpected property is present (schema is closed).
    #[error("unexpected bash argument: `{0}`")]
    UnexpectedProperty(String),
    /// `cwd` is present but not a string.
    #[error("bash `cwd` must be a string")]
    BadCwd,
    /// `timeout_s`/`timeout_ms` is out of range or not an integer.
    #[error(
        "bash `timeout_s` must be an integer in 1..=86400 (or legacy `timeout_ms` in 1..=86400000)"
    )]
    BadTimeout,
}

/// Validate raw tool arguments into [`BashToolArgs`].
pub fn parse_bash_args(value: &serde_json::Value) -> Result<BashToolArgs, BashToolArgError> {
    use BashToolArgError as E;
    let object = value.as_object().ok_or(E::NotAnObject)?;
    for key in object.keys() {
        if !matches!(key.as_str(), "command" | "cwd" | "timeout_ms" | "timeout_s") {
            return Err(E::UnexpectedProperty(key.clone()));
        }
    }
    let command = object
        .get("command")
        .and_then(|value| value.as_str())
        .ok_or(E::MissingCommand)?;
    if command.trim().is_empty() {
        return Err(E::EmptyCommand);
    }
    if command.len() > MAX_COMMAND_BYTES {
        return Err(E::CommandTooLong);
    }
    let cwd = object
        .get("cwd")
        .map(|value| value.as_str().ok_or(E::BadCwd))
        .transpose()?
        .map(str::to_owned);
    // Freehand Appendix B: the model sets `timeout_s` (1-86400 s). The
    // legacy millisecond spelling stays as a deprecated alias; `timeout_s`
    // wins when both are present.
    let timeout_s = object
        .get("timeout_s")
        .map(|value| {
            value
                .as_u64()
                .filter(|secs| (1..=86_400).contains(secs))
                .ok_or(E::BadTimeout)
        })
        .transpose()?;
    let legacy_ms = object
        .get("timeout_ms")
        .map(|value| {
            value
                .as_u64()
                .filter(|ms| (1..=MAX_TIMEOUT_MS).contains(ms))
                .ok_or(E::BadTimeout)
        })
        .transpose()?;
    let timeout_ms = timeout_s
        .and_then(|secs| secs.checked_mul(1_000))
        .or(legacy_ms);
    Ok(BashToolArgs {
        command: command.to_owned(),
        cwd,
        timeout_ms,
    })
}

/// Build the backend execution request for validated args.
///
/// The idempotency key follows the run rule `{run_id}:{tool_call_id}` so a
/// retried tool call maps to the same execution.
pub fn request_for_args(run_id: &str, tool_call_id: &str, args: &BashToolArgs) -> ExecutionRequest {
    ExecutionRequest {
        command: args.command.clone(),
        cwd: args.cwd.clone(),
        env_delta: std::collections::HashMap::new(),
        stdin: None,
        timeout_ms: args.timeout_ms,
        output_limit_bytes: None,
        idempotency_key: ExecutionRequest::idempotency_key_for(run_id, tool_call_id),
    }
}

/// Render an [`ExecutionResult`] as the tool output payload.
///
/// Carries exact truncation totals plus the coordinator inputs
/// (`truncated.bytes_kept`/`bytes_total`) for the artifact-spillover
/// decision. No backend types cross this boundary.
pub fn payload_for_result(result: &ExecutionResult, args: &BashToolArgs) -> serde_json::Value {
    serde_json::json!({
        "stdout": result.stdout,
        "stderr": result.stderr,
        "exit_status": result.exit_status,
        "truncated": {
            "truncated": result.truncated.truncated,
            "bytes_kept": result.truncated.bytes_kept,
            "bytes_total": result.truncated.bytes_total,
        },
        "duration_ms": result.resource_usage.duration_ms,
        "exec_meta": {
            "tool": BASH_TOOL_NAME,
            "cwd": args.cwd,
            "timeout_ms": args.timeout_ms,
            "cancelled": result.cancelled,
            "stopped": result.stopped,
        },
    })
}

/// Render an execution failure as the tool error string (for `ok: false`
/// results and logs). Cancellation stays distinct from other failures.
pub fn error_for_env_error(error: &EnvironmentError) -> String {
    error.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contract_def_is_reused_verbatim() {
        // The frozen v1 definition is the contract's, not a fork: same name,
        // closed schema, command required.
        let def = bash_tool_def();
        assert_eq!(def.name, BASH_TOOL_NAME);
        assert_eq!(
            def.classification,
            mm_runtime_environment::ToolClassification::Mutating
        );
        assert_eq!(
            def.concurrency,
            mm_runtime_environment::ConcurrencyClass::SequentialOnly
        );
        assert!(def.requires_env);
        assert_eq!(
            def.parameters["additionalProperties"],
            serde_json::Value::Bool(false)
        );
    }

    #[test]
    fn valid_args_parse() {
        let args = parse_bash_args(&serde_json::json!({
            "command": "echo hi",
            "cwd": "sub/dir",
            "timeout_ms": 5_000,
        }))
        .unwrap();
        assert_eq!(args.command, "echo hi");
        assert_eq!(args.cwd.as_deref(), Some("sub/dir"));
        assert_eq!(args.timeout_ms, Some(5_000));
    }

    #[test]
    fn malformed_args_are_distinct() {
        use BashToolArgError as E;
        assert_eq!(
            parse_bash_args(&serde_json::json!([])).unwrap_err(),
            E::NotAnObject
        );
        assert_eq!(
            parse_bash_args(&serde_json::json!({})).unwrap_err(),
            E::MissingCommand
        );
        assert_eq!(
            parse_bash_args(&serde_json::json!({"command": 1})).unwrap_err(),
            E::MissingCommand
        );
        assert_eq!(
            parse_bash_args(&serde_json::json!({"command": "  "})).unwrap_err(),
            E::EmptyCommand
        );
        assert_eq!(
            parse_bash_args(&serde_json::json!({"command": "x", "rm": "x"})).unwrap_err(),
            E::UnexpectedProperty("rm".into())
        );
        assert_eq!(
            parse_bash_args(&serde_json::json!({"command": "x", "cwd": 1})).unwrap_err(),
            E::BadCwd
        );
        for bad_timeout in [
            serde_json::json!(0),
            serde_json::json!(-1),
            serde_json::json!(1.5),
            serde_json::json!("5000"),
        ] {
            assert_eq!(
                parse_bash_args(&serde_json::json!({"command": "x", "timeout_ms": bad_timeout}))
                    .unwrap_err(),
                E::BadTimeout,
                "{bad_timeout}"
            );
        }
    }

    #[test]
    fn request_carries_the_idempotency_rule() {
        let args = BashToolArgs {
            command: "echo hi".into(),
            cwd: None,
            timeout_ms: None,
        };
        let request = request_for_args("r1", "c1", &args);
        assert_eq!(request.idempotency_key, "r1:c1");
        assert_eq!(request.command, "echo hi");
    }

    #[test]
    fn payload_reports_truncation_metadata() {
        let result = ExecutionResult {
            stdout: "ab".into(),
            stderr: String::new(),
            exit_status: 0,
            truncated: mm_runtime_environment::TruncationInfo {
                truncated: true,
                bytes_kept: 2,
                bytes_total: 1_000_000,
            },
            resource_usage: mm_runtime_environment::ResourceUsage {
                commands_used: 7,
                output_bytes: 1_000_000,
                duration_ms: 12,
            },
            cancelled: false,
            stopped: false,
        };
        let args = BashToolArgs {
            command: "yes".into(),
            cwd: None,
            timeout_ms: None,
        };
        let payload = payload_for_result(&result, &args);
        assert_eq!(payload["truncated"]["bytes_total"], 1_000_000);
        assert_eq!(payload["truncated"]["bytes_kept"], 2);
        assert_eq!(payload["exec_meta"]["tool"], "bash");
    }
}
