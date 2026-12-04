//! `NodeExecutionConfig`: host-flag gating and one-line registration.

use std::path::PathBuf;

/// Backend id served by this crate.
pub const BACKEND_ID: &str = "node";

/// Per-backend configuration. `runtime.node.enabled` gates registration;
/// worker subprocess is the only mode (untrusted code never runs
/// in-process, §14.13/S11).
#[derive(Debug, Clone)]
pub struct NodeExecutionConfig {
    /// Workspace root staging scripts and file exchange.
    pub workspace_root: PathBuf,
    /// Node binary for worker mode.
    pub node_bin: String,
    /// Reported runtime version.
    pub runtime_version: String,
}

impl Default for NodeExecutionConfig {
    fn default() -> Self {
        Self::from_host_flag(false, PathBuf::from("."))
    }
}

impl NodeExecutionConfig {
    /// Resolve from the `runtime.node.enabled` host flag. Off (default)
    /// still builds a worker-capable config; registration is what the flag
    /// gates, so a missing binary fails typed `Unavailable` at health
    /// check, never silently.
    #[must_use]
    pub fn from_host_flag(_enabled: bool, workspace_root: PathBuf) -> Self {
        Self {
            workspace_root,
            node_bin: "node".into(),
            runtime_version: "22.x".into(),
        }
    }
}

#[cfg(feature = "node")]
impl NodeExecutionConfig {
    /// V15 registration: one line plus the `runtime.node.enabled` key.
    /// Pins `javascript`, `js`, and `node` to this backend.
    pub fn register_defaults(
        manager: &mm_runtime_manager::RuntimeManager,
        config: NodeExecutionConfig,
    ) -> Result<(), mm_runtime_manager::RuntimeError> {
        use std::sync::Arc;

        use crate::backend::NodeBackend;
        use mm_runtime_manager::RuntimeId;

        let backend = Arc::new(NodeBackend::new(config));
        let id = mm_runtime_manager::RuntimeBackend::id(&*backend);
        manager.register(backend)?;
        for language in ["javascript", "js", "node"] {
            manager.set_default(language, RuntimeId::new(id.0.clone()))?;
        }
        Ok(())
    }
}
