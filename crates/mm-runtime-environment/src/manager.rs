//! The [`EnvironmentManager`]: ownership, lifecycle, and per-op validation.
//!
//! The manager creates environments for runs/sessions, tracks budgets and
//! retention, and cleans up. Every operation validates the handle: tenant,
//! project, liveness, and backend routing. A handle from one tenant or
//! project must never open another's environment.

use tokio_util::sync::CancellationToken;

use crate::capabilities::EnvironmentCapabilities;
use crate::config::EnvironmentConfig;
use crate::errors::EnvironmentError;
use crate::execution::{ExecutionRequest, ExecutionResult};
use crate::files::{EnvironmentPath, FileContent};
use crate::ids::{EnvironmentHandle, LifecycleState};
use crate::isolation::IsolationDescriptor;
use crate::lifecycle::EnvironmentSnapshot;

/// Owns environment instances and their lifecycles for one scope.
#[async_trait::async_trait]
pub trait EnvironmentManager: Send + Sync + std::fmt::Debug {
    /// Create (or attach, per [`crate::config::RetentionPolicy`]) one environment.
    async fn start(&self, config: EnvironmentConfig)
        -> Result<EnvironmentHandle, EnvironmentError>;

    /// Execute against a live handle.
    async fn execute(
        &self,
        handle: &EnvironmentHandle,
        request: ExecutionRequest,
        cancel: CancellationToken,
    ) -> Result<ExecutionResult, EnvironmentError>;

    /// Read a scoped file.
    async fn read_file(
        &self,
        handle: &EnvironmentHandle,
        path: &EnvironmentPath,
    ) -> Result<FileContent, EnvironmentError>;

    /// Write a scoped file.
    async fn write_file(
        &self,
        handle: &EnvironmentHandle,
        path: &EnvironmentPath,
        content: FileContent,
    ) -> Result<(), EnvironmentError>;

    /// Checkpoint the environment, where supported.
    async fn snapshot(
        &self,
        handle: &EnvironmentHandle,
    ) -> Result<Option<EnvironmentSnapshot>, EnvironmentError>;

    /// Destroy the environment.
    async fn stop(&self, handle: EnvironmentHandle) -> Result<(), EnvironmentError>;

    /// Capabilities of the backend serving this scope.
    fn capabilities(&self) -> EnvironmentCapabilities;

    /// Isolation actually provided by the backend.
    fn isolation(&self) -> IsolationDescriptor;
}

/// Validate that `handle` belongs to (`tenant`, `project`) and is live.
///
/// Managers call this first on every operation. Cross-tenant or
/// cross-project handles are [`EnvironmentError::Denied`]; stopped or
/// starting handles are [`EnvironmentError::Conflict`].
pub fn validate_handle(
    handle: &EnvironmentHandle,
    tenant: &str,
    project: &str,
) -> Result<(), EnvironmentError> {
    if handle.tenant != tenant || handle.project != project {
        return Err(EnvironmentError::Denied(format!(
            "environment handle belongs to {}/{}, not {}/{}",
            handle.tenant, handle.project, tenant, project
        )));
    }
    if handle.state != LifecycleState::Ready {
        return Err(EnvironmentError::Conflict(format!(
            "environment {} is not live (state: {:?})",
            handle.instance, handle.state
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::EnvironmentId;

    fn handle() -> EnvironmentHandle {
        EnvironmentHandle {
            backend: "mock".into(),
            instance: EnvironmentId::new("env-1"),
            tenant: "t1".into(),
            project: "p1".into(),
            session_id: None,
            run_id: None,
            state: LifecycleState::Ready,
        }
    }

    #[test]
    fn cross_tenant_handles_are_denied() {
        assert!(validate_handle(&handle(), "t1", "p1").is_ok());
        assert!(matches!(
            validate_handle(&handle(), "t2", "p1"),
            Err(EnvironmentError::Denied(_))
        ));
        assert!(matches!(
            validate_handle(&handle(), "t1", "p2"),
            Err(EnvironmentError::Denied(_))
        ));
    }

    #[test]
    fn non_live_handles_conflict() {
        let mut stopped = handle();
        stopped.state = LifecycleState::Stopped;
        assert!(matches!(
            validate_handle(&stopped, "t1", "p1"),
            Err(EnvironmentError::Conflict(_))
        ));
    }
}
