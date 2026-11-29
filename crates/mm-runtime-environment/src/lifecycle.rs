//! The [`RuntimeEnvironment`] trait: the only surface backends implement.
//!
//! The core is a small mandatory lifecycle/execution surface plus
//! capability-gated operations that return [`EnvironmentError::Unsupported`]
//! when the capability is genuinely absent. Pretending to support an
//! operation and silently doing something different is not acceptable.

use tokio_util::sync::CancellationToken;

use crate::capabilities::EnvironmentCapabilities;
use crate::config::EnvironmentConfig;
use crate::errors::EnvironmentError;
use crate::execution::{ExecutionRequest, ExecutionResult, ResourceUsage};
use crate::files::{EnvironmentPath, FileContent};
use crate::ids::{EnvironmentHandle, EnvironmentId, SnapshotId};
use crate::isolation::IsolationDescriptor;

/// Backend-opaque snapshot metadata. A snapshot checkpoints backend state;
/// it is never a portable environment format nor a substitute for Meta-Mind's
/// authoritative project state.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SnapshotMeta {
    /// Backend that produced the snapshot (e.g. `"bashkit"`).
    pub backend: String,
    /// Backend snapshot format version.
    pub format_version: u32,
    /// Environment that was snapshotted.
    pub env_id: EnvironmentId,
    /// Resource counters at snapshot time.
    pub counters: ResourceUsage,
    /// Owning project.
    pub project: String,
    /// Owning session, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
}

/// One checkpointed environment state.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct EnvironmentSnapshot {
    /// Snapshot id.
    pub id: SnapshotId,
    /// Backend-opaque metadata.
    pub meta: SnapshotMeta,
}

/// The environment backend contract.
#[async_trait::async_trait]
pub trait RuntimeEnvironment: Send + Sync + std::fmt::Debug {
    /// Stable backend id (e.g. `"bashkit"`, `"mock"`).
    fn id(&self) -> EnvironmentId;

    /// What this backend can do.
    fn capabilities(&self) -> EnvironmentCapabilities;

    /// The actual isolation boundary. Must not overclaim.
    fn isolation(&self) -> IsolationDescriptor;

    /// Create one environment instance. Fails instead of quietly downgrading
    /// isolation when a required property cannot be enforced.
    async fn start(&self, config: EnvironmentConfig)
        -> Result<EnvironmentHandle, EnvironmentError>;

    /// Execute one command/script against a live handle.
    async fn execute(
        &self,
        handle: &EnvironmentHandle,
        request: ExecutionRequest,
        cancel: CancellationToken,
    ) -> Result<ExecutionResult, EnvironmentError>;

    /// Read a file from the environment's scoped filesystem.
    ///
    /// Default: unsupported. Backends without file access keep this default.
    async fn read_file(
        &self,
        handle: &EnvironmentHandle,
        path: &EnvironmentPath,
    ) -> Result<FileContent, EnvironmentError> {
        let _ = (handle, path);
        Err(EnvironmentError::Unsupported(
            "read_file is not supported".into(),
        ))
    }

    /// Write a file into the environment's scoped filesystem.
    ///
    /// Default: unsupported. Backends without file access keep this default.
    async fn write_file(
        &self,
        handle: &EnvironmentHandle,
        path: &EnvironmentPath,
        content: FileContent,
    ) -> Result<(), EnvironmentError> {
        let _ = (handle, path, content);
        Err(EnvironmentError::Unsupported(
            "write_file is not supported".into(),
        ))
    }

    /// Checkpoint the environment. Returns `Ok(None)` when the backend has
    /// no snapshot capability; the snapshot itself is backend-opaque.
    async fn snapshot(
        &self,
        handle: &EnvironmentHandle,
    ) -> Result<Option<EnvironmentSnapshot>, EnvironmentError> {
        let _ = handle;
        Ok(None)
    }

    /// Destroy the environment and release its resources. Handles must not be
    /// reusable after `stop`.
    async fn stop(&self, handle: EnvironmentHandle) -> Result<(), EnvironmentError>;
}
