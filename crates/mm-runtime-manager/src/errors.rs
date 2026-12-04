//! `RuntimeError`: every failure mode of the backend contract.
//!
//! Script failure (nonzero exit) is NOT an error: it returns
//! `Ok(RuntimeOutput { exit_code != 0 })`. Only infrastructure failures
//! (unavailable interpreter, protocol violation, host timeout, crashed
//! worker) return `Err`. This distinction is what lets the shell do
//! `if [ $? -ne 0 ]` and keeps NC16 green.

/// Backend-level failures.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RuntimeError {
    /// No backend serves this language/runtime.
    #[error("runtime unavailable: {0}")]
    Unavailable(String),
    /// Resolution refused by policy (e.g. `--runtime` not permitted).
    #[error("runtime policy denied: {0}")]
    PolicyDenied(String),
    /// Host-imposed timeout fired (distinct from a script exit code).
    #[error("runtime timeout after {limit_ms}ms")]
    Timeout {
        /// Limit that fired, in milliseconds.
        limit_ms: u64,
    },
    /// Execution was cancelled via the session token.
    #[error("runtime cancelled")]
    Cancelled,
    /// A second command raced one interpreter (one Busy instance per session).
    #[error("session busy: {0}")]
    SessionBusy(String),
    /// Instance crashed; next command gets a fresh instance.
    #[error("instance crashed: {0}")]
    Crashed(String),
    /// Protocol violation between manager and backend.
    #[error("runtime protocol: {0}")]
    Protocol(String),
    /// Workspace conflict on commit (revision changed under us).
    #[error("workspace conflict: {0}")]
    WorkspaceConflict(String),
    /// Catch-all for backend-internal failures.
    #[error("runtime internal: {0}")]
    Internal(String),
}
