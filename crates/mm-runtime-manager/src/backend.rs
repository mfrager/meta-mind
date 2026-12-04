//! `RuntimeBackend`: the small trait everything else depends on (§14.5).

use crate::{RuntimeContext, RuntimeError, RuntimeId, RuntimeOutput, RuntimeRequest};

/// How a language is implemented (`cpython-pyo3`, `node`, `mock-echo`).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RuntimeInfo {
    /// Backend id.
    pub id: RuntimeId,
    /// Languages served (e.g. `["python"]`).
    pub languages: Vec<String>,
    /// Backend version string.
    pub version: String,
    /// Isolation label (`worker`, `in-process-mock`, ...).
    pub isolation: String,
    /// Last health state.
    pub healthy: bool,
}

/// Liveness probe result (`runtime health`).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RuntimeHealth {
    /// Backend id.
    pub id: RuntimeId,
    /// True when the backend can accept work.
    pub healthy: bool,
    /// Bounded human detail.
    pub detail: String,
}

/// How the model names a language vs how the host runs it.
///
/// `python` → `cpython-pyo3` → `embedded-cpython`. The backend never sees
/// the shell line, only the parsed request (§14.8).
#[async_trait::async_trait]
pub trait RuntimeBackend: Send + Sync + std::fmt::Debug {
    /// Stable backend id.
    fn id(&self) -> RuntimeId;
    /// Languages this backend serves.
    fn languages(&self) -> Vec<String>;
    /// Static info for `runtime list` / `runtime info`.
    fn info(&self) -> RuntimeInfo;
    /// Run one request. Script failure is `Ok` with nonzero exit (NC16).
    async fn execute(
        &self,
        request: RuntimeRequest,
        ctx: RuntimeContext,
    ) -> Result<RuntimeOutput, RuntimeError>;
    /// Best-effort interrupt of a running execution.
    async fn interrupt(&self, execution_id: &str) -> Result<(), RuntimeError>;
    /// Liveness probe.
    async fn health_check(&self) -> Result<RuntimeHealth, RuntimeError>;
}
