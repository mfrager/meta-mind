//! Advisory script inspection: static hints for policy and approval prompts.
//!
//! [`inspect_script`] runs bashkit's script analysis over a command without
//! executing it and returns the command names plus whether the script is
//! opaque to analysis (generated code, heavy indirection). This is
//! **advisory only**: authorization, budgets, and the virtual-shell boundary
//! stay authoritative even when analysis is absent or incomplete. Inspect at
//! `debug`, never as the sole gate.

use mm_runtime_environment::{EnvironmentError, EnvironmentHandle};

use crate::backend::BashkitEnvironment;

/// Static hints about one script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptHint {
    /// Command names in the script, in order of appearance.
    pub commands: Vec<String>,
    /// Whether the script resists static analysis.
    pub opaque: bool,
}

/// Analyze `script` without executing it.
///
/// Fails closed on unknown handles, but never on analysis itself: an
/// unparsable script yields an opaque hint with no commands, because the
/// execution-time gates still apply.
pub async fn inspect_script(
    backend: &BashkitEnvironment,
    handle: &EnvironmentHandle,
    script: &str,
) -> Result<ScriptHint, EnvironmentError> {
    backend.analyze(handle, script).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use mm_runtime_environment::{EnvironmentConfig, RuntimeEnvironment as _};

    async fn backend() -> (BashkitEnvironment, EnvironmentHandle) {
        let backend = BashkitEnvironment::new();
        let handle = backend
            .start(EnvironmentConfig::hardened(BACKEND_ID, "t", "p"))
            .await
            .unwrap();
        (backend, handle)
    }

    const BACKEND_ID: &str = "bashkit";

    #[tokio::test]
    async fn simple_scripts_list_their_commands() {
        let (backend, handle) = backend().await;
        let hint = inspect_script(&backend, &handle, "echo hi && ls /tmp")
            .await
            .unwrap();
        assert!(!hint.opaque);
        assert!(hint.commands.contains(&"echo".to_owned()));
        assert!(hint.commands.contains(&"ls".to_owned()));
        backend.stop(handle).await.unwrap();
    }

    #[tokio::test]
    async fn unparsable_scripts_are_opaque_not_fatal() {
        let (backend, handle) = backend().await;
        let hint = inspect_script(&backend, &handle, "if [; then")
            .await
            .unwrap();
        assert!(hint.opaque);
        backend.stop(handle).await.unwrap();
    }

    #[tokio::test]
    async fn dead_handles_yield_no_hints() {
        let (backend, handle) = backend().await;
        backend
            .stop(EnvironmentHandle {
                state: mm_runtime_environment::LifecycleState::Ready,
                ..handle.clone()
            })
            .await
            .unwrap();
        assert!(inspect_script(&backend, &handle, "echo hi").await.is_err());
    }
}
