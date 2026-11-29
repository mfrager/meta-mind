//! Environment identifiers and the opaque [`EnvironmentHandle`].
//!
//! The handle is an identifier plus metadata, never a serialized copy of a
//! backend's internal state. The manager validates it on every operation; a
//! handle from one tenant or project must never open another's environment.

use serde::{Deserialize, Serialize};
use std::fmt;

/// One environment instance within a backend.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EnvironmentId(String);

impl EnvironmentId {
    /// Wrap an existing id.
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    /// A fresh lowercase ULID id.
    pub fn generate() -> Self {
        Self(mm_core::id::UlidFactory::new().next_string())
    }

    /// The string form.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for EnvironmentId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl From<String> for EnvironmentId {
    fn from(value: String) -> Self {
        Self(value)
    }
}

/// One environment snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SnapshotId(String);

impl SnapshotId {
    /// Wrap an existing id.
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    /// A fresh lowercase ULID id.
    pub fn generate() -> Self {
        Self(mm_core::id::UlidFactory::new().next_string())
    }

    /// The string form.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SnapshotId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// Lifecycle state of one environment instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LifecycleState {
    /// Created, not yet ready.
    Starting,
    /// Ready to execute.
    Ready,
    /// Stopped; the handle is no longer usable.
    Stopped,
}

/// An opaque reference to one environment instance.
///
/// Backends resolve the handle to their internal state; callers treat it as
/// an id plus routing metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvironmentHandle {
    /// Backend id (e.g. `"bashkit"`).
    pub backend: String,
    /// Instance id within the backend.
    pub instance: EnvironmentId,
    /// Owning tenant.
    pub tenant: String,
    /// Owning project.
    pub project: String,
    /// Session the environment is attached to, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// Run that created the environment, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    /// Current lifecycle state.
    pub state: LifecycleState,
}

impl EnvironmentHandle {
    /// Whether the handle may still be used for execution.
    pub fn is_live(&self) -> bool {
        self.state == LifecycleState::Ready
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_generate_unique_lowercase_ulids() {
        let a = EnvironmentId::generate();
        let b = EnvironmentId::generate();
        assert_ne!(a, b);
        assert_eq!(a.as_str().to_ascii_lowercase(), a.as_str());
    }

    #[test]
    fn stopped_handles_are_not_live() {
        let mut handle = EnvironmentHandle {
            backend: "mock".into(),
            instance: EnvironmentId::new("env-1"),
            tenant: "t".into(),
            project: "p".into(),
            session_id: None,
            run_id: None,
            state: LifecycleState::Ready,
        };
        assert!(handle.is_live());
        handle.state = LifecycleState::Stopped;
        assert!(!handle.is_live());
    }
}
