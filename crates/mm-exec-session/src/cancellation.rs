//! Cancellation: user → yoagent token → session token → worker.
//!
//! One session child token per `ExecutionSession`; closing the session
//! cancels in-flight work. Workers get SIGTERM, a grace period, then
//! SIGKILL; the execution reports `cancelled` distinctly from `timed_out`.

use tokio_util::sync::CancellationToken;

/// Cancel one session's in-flight work.
pub fn cancel_session(token: &CancellationToken) {
    token.cancel();
}

/// True when the session token has fired.
#[must_use]
pub fn is_cancelled(token: &CancellationToken) -> bool {
    token.is_cancelled()
}
