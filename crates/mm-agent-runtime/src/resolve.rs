//! Independent resolution: loops and environments resolve separately.
//!
//! [`EnvironmentRegistry`] maps backend ids to environment managers, mirroring
//! [`AgentLoopRegistry`][mm_agent::AgentLoopRegistry] on the loop side.
//! Unknown ids and scope mismatches are explicit [`CoordinatorError`]s, never
//! silent fallbacks. Retention translates one-to-one between the run-facing
//! [`EnvRetention`] and the manager-facing [`RetentionPolicy`]; `Session`
//! reuse keys additionally live in the coordinator's session cache because
//! the v1 contract carries no session key.

use std::collections::HashMap;
use std::sync::Arc;

use mm_agent::EnvRetention;
use mm_runtime_environment::{EnvironmentManager, RetentionPolicy};

use crate::errors::CoordinatorError;

/// Backend id → owning manager.
#[derive(Debug, Default)]
pub struct EnvironmentRegistry {
    managers: HashMap<String, Arc<dyn EnvironmentManager>>,
}

impl EnvironmentRegistry {
    /// An empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Register the manager serving `backend_id`.
    pub fn register(&mut self, backend_id: &str, manager: Arc<dyn EnvironmentManager>) {
        self.managers.insert(backend_id.to_owned(), manager);
    }

    /// Backend ids currently registered, sorted.
    pub fn ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.managers.keys().cloned().collect();
        ids.sort();
        ids
    }

    /// Resolve `backend_id` or fail explicitly.
    pub fn resolve(
        &self,
        backend_id: &str,
    ) -> Result<Arc<dyn EnvironmentManager>, CoordinatorError> {
        self.managers.get(backend_id).cloned().ok_or_else(|| {
            CoordinatorError::Unsupported(format!("unknown environment backend `{backend_id}`"))
        })
    }
}

/// The retention pair: what the loop sees vs what the manager enforces.
///
/// Both enums carry the same three lifetimes; this pair keeps the translation
/// total and reviewable in one place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetentionPair {
    /// Retention as attached to the run request (loop-visible).
    pub attachment: EnvRetention,
    /// Retention as handed to the manager (enforced).
    pub policy: RetentionPolicy,
}

impl RetentionPair {
    /// Translate one retention into both contract forms.
    pub fn from_env_retention(retention: &EnvRetention) -> Self {
        let policy = match retention {
            EnvRetention::Ephemeral => RetentionPolicy::Ephemeral,
            EnvRetention::Session => RetentionPolicy::Session,
            EnvRetention::NamedWorkspace(name) => {
                RetentionPolicy::NamedWorkspace { name: name.clone() }
            }
        };
        Self {
            attachment: retention.clone(),
            policy,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retention_translates_totally() {
        for (attachment, policy) in [
            (EnvRetention::Ephemeral, RetentionPolicy::Ephemeral),
            (EnvRetention::Session, RetentionPolicy::Session),
            (
                EnvRetention::NamedWorkspace("ws".into()),
                RetentionPolicy::NamedWorkspace { name: "ws".into() },
            ),
        ] {
            assert_eq!(
                RetentionPair::from_env_retention(&attachment),
                RetentionPair { attachment, policy }
            );
        }
    }

    #[test]
    fn unknown_backends_fail_explicitly() {
        let registry = EnvironmentRegistry::new();
        let error = registry.resolve("nope").unwrap_err();
        assert!(matches!(error, CoordinatorError::Unsupported(_)));
        assert!(error.to_string().contains("nope"));
    }
}
