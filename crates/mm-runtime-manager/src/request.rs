//! Request/output/context for one backend execution (§14.5).

use std::time::Duration;

use crate::{RuntimeId, RuntimeLimits};

/// How the backend should scope interpreter state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionMode {
    /// One interpreter per session; globals persist (default in-process).
    Persistent,
    /// Clean namespace per execution (`--fresh`).
    Fresh,
    /// Worker process per session (default for model code).
    Worker,
}

/// One file produced or staged by an execution.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RuntimeArtifact {
    /// Workspace-relative path.
    pub path: String,
    /// Media type, e.g. `application/json`.
    pub media_type: String,
    /// Byte size.
    pub size: u64,
}

/// One structured diagnostic (exception, timeout note, lint).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RuntimeDiagnostic {
    /// Machine kind (`exception`, `timeout`, `cancelled`, ...).
    pub kind: String,
    /// Human message (bounded).
    pub message: String,
    /// Optional source file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// Optional 1-based line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    /// Optional 1-based column.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<u32>,
}

/// What the shell hands the backend. The backend never sees the raw
/// command line — only source, args, env, cwd, and limits (§14.8).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RuntimeRequest {
    /// Resolved runtime id.
    pub runtime: RuntimeId,
    /// Script source (or `-c` inline source).
    pub source: String,
    /// Optional filename (`script.py`, `-c`, `-m <module>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
    /// Script argv after the filename.
    #[serde(default)]
    pub args: Vec<String>,
    /// Workspace-relative cwd.
    pub cwd: String,
    /// Allowlisted environment delta (never the host env).
    #[serde(default)]
    pub env: Vec<(String, String)>,
    /// Per-execution wall timeout.
    #[serde(default = "default_timeout")]
    #[serde(with = "humantime_serde")]
    pub timeout: Duration,
    /// Optional piped stdin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stdin: Option<Vec<u8>>,
    /// Interpreter state scoping.
    pub mode: ExecutionMode,
}

fn default_timeout() -> Duration {
    Duration::from_millis(30_000)
}

mod humantime_serde {
    use std::time::Duration;

    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(d: &Duration, s: S) -> Result<S::Ok, S::Error> {
        (d.as_millis() as u64).serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Duration, D::Error> {
        let ms = u64::deserialize(d)?;
        Ok(Duration::from_millis(ms))
    }
}

/// Backend result. A script exception is `Ok` with `exit_code != 0`;
/// only infrastructure failure is `Err` (NC16).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RuntimeOutput {
    /// Captured stdout bytes.
    pub stdout: Vec<u8>,
    /// Captured stderr bytes.
    pub stderr: Vec<u8>,
    /// Process/script exit code.
    pub exit_code: i32,
    /// Wall duration.
    #[serde(with = "humantime_serde")]
    pub duration: Duration,
    /// CPU milliseconds (0 when unmeasured, e.g. mock).
    pub cpu_ms: u64,
    /// Files committed by this execution.
    #[serde(default)]
    pub artifacts: Vec<RuntimeArtifact>,
    /// Structured diagnostics (tracebacks, timeout notes).
    #[serde(default)]
    pub diagnostics: Vec<RuntimeDiagnostic>,
    /// Runtime that ran it.
    pub runtime: RuntimeId,
    /// Runtime version string.
    pub runtime_version: String,
    /// Environment id, when one was pinned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
}

impl RuntimeOutput {
    /// Build a simple script result (no artifacts/diagnostics).
    #[must_use]
    pub fn script_result(
        runtime: RuntimeId,
        runtime_version: String,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
        exit_code: i32,
    ) -> Self {
        Self {
            stdout,
            stderr,
            exit_code,
            duration: Duration::from_millis(0),
            cpu_ms: 0,
            artifacts: Vec::new(),
            diagnostics: Vec::new(),
            runtime,
            runtime_version,
            environment: None,
        }
    }

    /// True when the script itself succeeded.
    #[must_use]
    pub fn success(&self) -> bool {
        self.exit_code == 0
    }
}

/// The only authority a backend receives (§14.5).
#[derive(Debug, Clone)]
pub struct RuntimeContext {
    /// Staged-workspace access.
    pub filesystem: std::sync::Arc<dyn crate::RuntimeFilesystem>,
    /// Session cancellation token.
    pub cancellation: tokio_util::sync::CancellationToken,
    /// Enforced limits for this execution.
    pub limits: RuntimeLimits,
    /// Unique id for `interrupt`.
    pub execution_id: String,
}
