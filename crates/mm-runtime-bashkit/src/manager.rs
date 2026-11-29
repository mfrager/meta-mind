//! The manager: [`BashkitManager`] implements
//! [`EnvironmentManager`] for one
//! tenant/project scope over a shared [`BashkitEnvironment`].
//!
//! Every operation validates the handle first: cross-tenant or cross-project
//! handles are [`Denied`][mm_runtime_environment::EnvironmentError::Denied],
//! non-live handles are
//! [`Conflict`][mm_runtime_environment::EnvironmentError::Conflict]. The
//! backend itself checks existence and liveness; the manager owns the
//! question "may *this* scope touch *that* environment".
//!
//! Retention: `NamedWorkspace` attaches to the live environment already held
//! under that name (or creates one); `stop` always destroys. `Session`
//! retention has no session key in the v1 contract, so `start` always
//! creates — the coordinator (Phase 4) owns run/session → environment
//! mapping and will pass reuse keys down when the contract grows them. This
//! gap is documented, not papered over: retention beyond named workspaces is
//! unenforced in v1.

use std::collections::HashMap;
use std::sync::Arc;

use mm_runtime_environment::{
    manager::validate_handle, EnvironmentCapabilities, EnvironmentConfig, EnvironmentError,
    EnvironmentHandle, EnvironmentId, EnvironmentManager, EnvironmentPath, ExecutionRequest,
    ExecutionResult, FileContent, IsolationDescriptor, RuntimeEnvironment,
};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

use crate::backend::{BashkitEnvironment, BACKEND_ID};

/// Scope-bound manager over [`BashkitEnvironment`].
pub struct BashkitManager {
    backend: Arc<BashkitEnvironment>,
    tenant: String,
    project: String,
    named: Mutex<HashMap<String, EnvironmentId>>,
}

impl BashkitManager {
    /// Manage `backend` on behalf of (`tenant`, `project`).
    pub fn new(backend: Arc<BashkitEnvironment>, tenant: &str, project: &str) -> Self {
        Self {
            backend,
            tenant: tenant.to_owned(),
            project: project.to_owned(),
            named: Mutex::new(HashMap::new()),
        }
    }

    /// The shared backend (for `describe` and other backend-native queries).
    pub fn backend(&self) -> &Arc<BashkitEnvironment> {
        &self.backend
    }

    fn check(&self, handle: &EnvironmentHandle) -> Result<(), EnvironmentError> {
        validate_handle(handle, &self.tenant, &self.project)
    }
}

impl std::fmt::Debug for BashkitManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BashkitManager")
            .field("tenant", &self.tenant)
            .field("project", &self.project)
            .finish_non_exhaustive()
    }
}

#[async_trait::async_trait]
impl EnvironmentManager for BashkitManager {
    async fn start(
        &self,
        config: EnvironmentConfig,
    ) -> Result<EnvironmentHandle, EnvironmentError> {
        if config.tenant != self.tenant || config.project != self.project {
            return Err(EnvironmentError::Denied(format!(
                "config scope {}/{} does not match manager scope {}/{}",
                config.tenant, config.project, self.tenant, self.project
            )));
        }
        if let mm_runtime_environment::RetentionPolicy::NamedWorkspace { name } = &config.retention
        {
            let named = self.named.lock().await;
            if let Some(id) = named.get(name) {
                if self.backend.is_live(id).await {
                    return Ok(EnvironmentHandle {
                        backend: BACKEND_ID.into(),
                        instance: id.clone(),
                        tenant: self.tenant.clone(),
                        project: self.project.clone(),
                        session_id: None,
                        run_id: None,
                        state: mm_runtime_environment::LifecycleState::Ready,
                    });
                }
            }
            drop(named);
        }
        let handle = self.backend.start(config.clone()).await?;
        if let mm_runtime_environment::RetentionPolicy::NamedWorkspace { name } = &config.retention
        {
            self.named
                .lock()
                .await
                .insert(name.clone(), handle.instance.clone());
        }
        Ok(handle)
    }

    async fn execute(
        &self,
        handle: &EnvironmentHandle,
        request: ExecutionRequest,
        cancel: CancellationToken,
    ) -> Result<ExecutionResult, EnvironmentError> {
        self.check(handle)?;
        self.backend.execute(handle, request, cancel).await
    }

    async fn read_file(
        &self,
        handle: &EnvironmentHandle,
        path: &EnvironmentPath,
    ) -> Result<FileContent, EnvironmentError> {
        self.check(handle)?;
        self.backend.read_file(handle, path).await
    }

    async fn write_file(
        &self,
        handle: &EnvironmentHandle,
        path: &EnvironmentPath,
        content: FileContent,
    ) -> Result<(), EnvironmentError> {
        self.check(handle)?;
        self.backend.write_file(handle, path, content).await
    }

    async fn snapshot(
        &self,
        handle: &EnvironmentHandle,
    ) -> Result<Option<mm_runtime_environment::EnvironmentSnapshot>, EnvironmentError> {
        self.check(handle)?;
        self.backend.snapshot(handle).await
    }

    async fn stop(&self, handle: EnvironmentHandle) -> Result<(), EnvironmentError> {
        if handle.tenant != self.tenant || handle.project != self.project {
            return Err(EnvironmentError::Denied(format!(
                "environment handle belongs to {}/{}, not {}/{}",
                handle.tenant, handle.project, self.tenant, self.project
            )));
        }
        // Forget named mappings that pointed at this instance; a later start
        // under the same name creates fresh.
        let mut named = self.named.lock().await;
        named.retain(|_, id| *id != handle.instance);
        drop(named);
        self.backend.stop(handle).await
    }

    fn capabilities(&self) -> EnvironmentCapabilities {
        self.backend.capabilities()
    }

    fn isolation(&self) -> IsolationDescriptor {
        self.backend.isolation()
    }
}
