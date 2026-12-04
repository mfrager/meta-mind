//! Registry: create / restore / checkpoint / close / expire sessions.
//!
//! Keys interpreter state by session; restoring never revives a live
//! interpreter (fresh instance on next use).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use tokio_util::sync::CancellationToken;

use mm_runtime_manager::{RuntimeLimits, RuntimeManager};

use crate::meter::SessionMeter;
use crate::session::{ExecutionSession, SessionId};

/// Lifecycle error for registry operations.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RegistryError {
    /// Session id already exists.
    #[error("session already exists: {0}")]
    AlreadyExists(String),
    /// Unknown session id.
    #[error("unknown session: {0}")]
    Unknown(String),
    /// Workspace restore failed.
    #[error("restore failed: {0}")]
    Restore(String),
}

/// Owns all live sessions for one process.
#[derive(Debug, Default)]
pub struct ExecutionSessionRegistry {
    sessions: Mutex<HashMap<String, Arc<ExecutionSession>>>,
    runtimes: Arc<RuntimeManager>,
    limits: RuntimeLimits,
}

impl ExecutionSessionRegistry {
    /// Empty registry sharing one manager and host limits.
    #[must_use]
    pub fn new(runtimes: Arc<RuntimeManager>, limits: RuntimeLimits) -> Self {
        Self {
            sessions: Mutex::new(HashMap::new()),
            runtimes,
            limits,
        }
    }

    /// Create a session over `workspace_root` (must already be initialized).
    pub fn create(
        &self,
        id: SessionId,
        workspace_root: PathBuf,
    ) -> Result<Arc<ExecutionSession>, RegistryError> {
        let mut sessions = self.sessions.lock().expect("registry lock");
        let key = id.to_string();
        if sessions.contains_key(&key) {
            return Err(RegistryError::AlreadyExists(key));
        }
        let session = Arc::new(ExecutionSession::new(
            id.clone(),
            workspace_root,
            Arc::clone(&self.runtimes),
            Arc::new(SessionMeter::new()),
            CancellationToken::new(),
            self.limits.clone(),
        ));
        sessions.insert(key, session.clone());
        Ok(session)
    }

    /// Look up a live session.
    #[must_use]
    pub fn get(&self, id: &SessionId) -> Option<Arc<ExecutionSession>> {
        self.sessions
            .lock()
            .expect("registry lock")
            .get(&id.to_string())
            .cloned()
    }

    /// Close a session: cancel in-flight work, drop the entry. Workspace
    /// files and meter snapshots survive; the interpreter does not.
    pub fn close(&self, id: &SessionId) -> Result<(), RegistryError> {
        let mut sessions = self.sessions.lock().expect("registry lock");
        let key = id.to_string();
        let session = sessions.remove(&key).ok_or(RegistryError::Unknown(key))?;
        session.cancellation().cancel();
        Ok(())
    }

    /// Number of live sessions (for the leak test).
    #[must_use]
    pub fn len(&self) -> usize {
        self.sessions.lock().expect("registry lock").len()
    }

    /// True when no sessions are live.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::init_workspace;

    fn registry() -> ExecutionSessionRegistry {
        ExecutionSessionRegistry::new(Arc::new(RuntimeManager::new()), RuntimeLimits::default())
    }

    #[test]
    fn two_sessions_are_isolated() {
        let dir = tempfile::tempdir().unwrap();
        let registry = registry();
        let a = registry
            .create(SessionId::new(), dir.path().join("a"))
            .unwrap();
        let b = registry
            .create(SessionId::new(), dir.path().join("b"))
            .unwrap();
        assert_ne!(a.id(), b.id());
        assert_ne!(a.workspace_root(), b.workspace_root());
        // Meters are per session, never shared.
        assert!(!Arc::ptr_eq(a.meter(), b.meter()));
        // Pins are per session.
        assert!(a.pinned("python").is_none());
        assert!(b.pinned("python").is_none());
        assert_eq!(registry.len(), 2);
    }

    #[test]
    fn close_cancels_and_releases() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("ws");
        init_workspace(&root).unwrap();
        let registry = registry();
        let id = SessionId::new();
        let session = registry.create(id.clone(), root).unwrap();
        assert!(!session.cancellation().is_cancelled());
        registry.close(&id).unwrap();
        assert!(session.cancellation().is_cancelled());
        assert!(registry.is_empty());
        assert!(registry.close(&id).is_err());
    }
}
