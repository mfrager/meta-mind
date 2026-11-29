//! The environment error taxonomy.
//!
//! Unknown tools, invalid arguments, denied operations, missing
//! environments, execution failures, and cancellations stay distinct so the
//! coordinator can map each to the right run outcome.

/// What can go wrong in or around a runtime environment.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EnvironmentError {
    /// The capability does not exist on this backend.
    #[error("unsupported: {0}")]
    Unsupported(String),
    /// The operation was refused by policy.
    #[error("denied: {0}")]
    Denied(String),
    /// No such environment, handle, or path.
    #[error("not found: {0}")]
    NotFound(String),
    /// The operation conflicts with current state (e.g. stale generation).
    #[error("conflict: {0}")]
    Conflict(String),
    /// A resource limit was exceeded.
    #[error("limit exceeded: {0}")]
    LimitExceeded(String),
    /// The operation was cancelled.
    #[error("cancelled")]
    Cancelled,
    /// The backend itself failed.
    #[error("backend error: {0}")]
    Backend(String),
    /// A path is invalid or escapes its scope.
    #[error("invalid path: {0}")]
    InvalidPath(String),
    /// A snapshot cannot be restored on this backend.
    #[error("snapshot incompatible: {0}")]
    SnapshotIncompatible(String),
}
