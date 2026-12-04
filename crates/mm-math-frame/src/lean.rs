//! Lean runner (§4 P10 design 6, build 10.4; §14.17 P10).
//!
//! Lean runs as an **external process tool** (`lake env lean`), never as a
//! language backend. The host enforces a per-compilation timeout; the repair
//! loop enforces the 10-compilation budget. An in-memory artifact cache keyed
//! by source hash serves warm repeats.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

/// One parsed Lean diagnostic.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeanDiagnostic {
    /// File path (empty when the runner synthesizes it).
    pub path: String,
    /// 1-based line.
    pub line: u32,
    /// 1-based column.
    pub col: u32,
    /// `error`, `warning`, or `info`.
    pub code: String,
    /// Message text.
    pub message: String,
}

/// Parse `file:line:col: code: message` lines from Lean stderr/stdout.
/// Lines that do not match are kept as `path="",
/// `code="info"` notes so no compiler output is silently dropped.
#[must_use]
pub fn parse_diagnostics(output: &str) -> Vec<LeanDiagnostic> {
    let mut diagnostics = Vec::new();
    for line in output.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.splitn(4, ':');
        let (Some(path), Some(line_no), Some(col_no), Some(rest)) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            diagnostics.push(LeanDiagnostic {
                path: String::new(),
                line: 0,
                col: 0,
                code: "info".into(),
                message: line.into(),
            });
            continue;
        };
        let (Ok(parsed_line), Ok(parsed_col)) =
            (line_no.trim().parse::<u32>(), col_no.trim().parse::<u32>())
        else {
            diagnostics.push(LeanDiagnostic {
                path: String::new(),
                line: 0,
                col: 0,
                code: "info".into(),
                message: line.into(),
            });
            continue;
        };
        let rest = rest.trim();
        let (code, message) = match rest.split_once(':') {
            Some((kind, text)) => (kind.trim().to_string(), text.trim().to_string()),
            None => ("info".to_string(), rest.to_string()),
        };
        diagnostics.push(LeanDiagnostic {
            path: path.trim().to_string(),
            line: parsed_line,
            col: parsed_col,
            code,
            message,
        });
    }
    diagnostics
}

/// Outcome of one compilation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeanResult {
    /// Kernel accepted the artifact.
    pub success: bool,
    /// Parsed diagnostics.
    pub diagnostics: Vec<LeanDiagnostic>,
    /// Wall time in ms.
    pub elapsed_ms: u64,
    /// Cache hit (warm artifact, no process spawned).
    pub cached: bool,
}

/// Lean runner errors.
#[derive(Debug, Error)]
pub enum LeanError {
    /// The `lake`/`lean` binary is missing.
    #[error("lean toolchain missing: {0}")]
    Missing(String),
    /// Compilation timed out (attempt counted, diagnostic recorded).
    #[error("lean compilation timed out after {0}ms")]
    Timeout(u64),
    /// Process or I/O failure.
    #[error("lean execution failed: {0}")]
    Execution(String),
}

/// A compilation backend. The stub is the test double; the process runner
/// shells out to the real toolchain.
pub trait LeanRunner {
    /// Compile one source unit; `name` scopes cache/diagnostics.
    fn compile(
        &mut self,
        name: &str,
        source: &str,
    ) -> impl std::future::Future<Output = Result<LeanResult, LeanError>> + Send;
}

/// Scripted stub for tests and fixtures: sources containing any entry of
/// `fail_markers` fail with a parsed error diagnostic.
#[derive(Debug, Clone, Default)]
pub struct StubLeanRunner {
    /// Substrings that force failure.
    pub fail_markers: Vec<String>,
    /// Compilations performed.
    pub compilations: u32,
    /// Cache of source-hash to success.
    cache: HashMap<String, bool>,
}

impl StubLeanRunner {
    /// Stub that accepts everything.
    #[must_use]
    pub fn accepting() -> Self {
        Self::default()
    }

    /// Stub that fails sources containing `marker`.
    #[must_use]
    pub fn failing_on(marker: &str) -> Self {
        Self {
            fail_markers: vec![marker.into()],
            compilations: 0,
            cache: HashMap::new(),
        }
    }

    fn hash(source: &str) -> String {
        let mut hasher = Sha256::new();
        hasher.update(source.as_bytes());
        format!("{:x}", hasher.finalize())
    }
}

impl LeanRunner for StubLeanRunner {
    async fn compile(&mut self, name: &str, source: &str) -> Result<LeanResult, LeanError> {
        let key = Self::hash(source);
        if let Some(success) = self.cache.get(&key).copied() {
            return Ok(LeanResult {
                success,
                diagnostics: Vec::new(),
                elapsed_ms: 0,
                cached: true,
            });
        }
        self.compilations += 1;
        let failed = self
            .fail_markers
            .iter()
            .any(|marker| source.contains(marker));
        let diagnostics = if failed {
            parse_diagnostics(&format!("{name}:3:5: error: unsolved goals\n{source}"))
        } else {
            Vec::new()
        };
        let result = LeanResult {
            success: !failed,
            diagnostics,
            elapsed_ms: 1,
            cached: false,
        };
        self.cache.insert(key, result.success);
        Ok(result)
    }
}

/// External-process runner: `lake env lean <file>` with a host timeout.
#[derive(Debug, Clone)]
pub struct ProcessLeanRunner {
    /// Per-compilation timeout.
    pub timeout: Duration,
    /// Working directory for temp files.
    pub workdir: std::path::PathBuf,
    /// Compilations performed (cache misses).
    pub compilations: u32,
    /// Artifact cache: source hash → success.
    cache: HashMap<String, bool>,
}

impl ProcessLeanRunner {
    /// New runner with an explicit timeout and workdir.
    #[must_use]
    pub fn new(timeout: Duration, workdir: std::path::PathBuf) -> Self {
        Self {
            timeout,
            workdir,
            compilations: 0,
            cache: HashMap::new(),
        }
    }
}

impl LeanRunner for ProcessLeanRunner {
    async fn compile(&mut self, name: &str, source: &str) -> Result<LeanResult, LeanError> {
        let mut hasher = Sha256::new();
        hasher.update(source.as_bytes());
        let key = format!("{:x}", hasher.finalize());
        if let Some(success) = self.cache.get(&key).copied() {
            return Ok(LeanResult {
                success,
                diagnostics: Vec::new(),
                elapsed_ms: 0,
                cached: true,
            });
        }
        let safe: String = name
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let file = self
            .workdir
            .join(format!("{safe}-{}.lean", &key[..16.min(key.len())]));
        tokio::fs::write(&file, source)
            .await
            .map_err(|error| LeanError::Execution(error.to_string()))?;
        let started = Instant::now();
        let run = tokio::process::Command::new("lake")
            .args(["env", "lean", &file.to_string_lossy()])
            .output();
        let output = tokio::time::timeout(self.timeout, run)
            .await
            .map_err(|_| LeanError::Timeout(self.timeout.as_millis() as u64))?
            .map_err(|error| {
                if error.kind() == std::io::ErrorKind::NotFound {
                    LeanError::Missing("lake binary not found".into())
                } else {
                    LeanError::Execution(error.to_string())
                }
            })?;
        self.compilations += 1;
        let mut combined = String::from_utf8_lossy(&output.stdout).into_owned();
        combined.push_str(&String::from_utf8_lossy(&output.stderr));
        let result = LeanResult {
            success: output.status.success(),
            diagnostics: parse_diagnostics(&combined),
            elapsed_ms: started.elapsed().as_millis() as u64,
            cached: false,
        };
        self.cache.insert(key, result.success);
        Ok(result)
    }
}
