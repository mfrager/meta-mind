//! Wall-clock budget: the coordinator's own layer.
//!
//! Token, iteration, and tool-call budgets travel in [`RunLimits`] for the
//! loop to enforce; the environment enforces its command/CPU/output layers.
//! This module owns wall-clock: [`run_bounded`] races the run against its
//! deadline, fires the run cancellation on expiry, and reports whether the
//! deadline won — so the coordinator can record `time_budget_exhausted`
//! instead of a generic cancellation.
//!
//! A zero `wall_clock_secs` disables the deadline (documented; tests use
//! small positive values).
//!
//! [`RunLimits`]: mm_agent::RunLimits

use std::time::Duration;

use tokio_util::sync::CancellationToken;

/// Run `future` to completion unless `wall_clock_secs` elapses first.
///
/// On expiry the run cancellation fires and the future is still awaited —
/// loops honor cancellation promptly, and abandoning a tool-executing loop
/// would strand effects the trace can no longer explain. Returns the output
/// with whether the deadline won the race.
pub async fn run_bounded<F>(
    wall_clock_secs: u64,
    cancel: CancellationToken,
    future: F,
) -> (Option<F::Output>, bool)
where
    F: std::future::Future,
{
    // Box and pin once so the same future races the deadline and is still
    // available to await after expiry (no re-poll, no abandon).
    let mut future = Box::pin(future);
    if wall_clock_secs == 0 {
        return (Some(future.await), false);
    }
    match tokio::time::timeout(Duration::from_secs(wall_clock_secs), &mut future).await {
        Ok(output) => (Some(output), false),
        Err(_) => {
            cancel.cancel();
            // The loop already holds a clone of this token: it observes the
            // cancellation at its next boundary and unwinds cooperatively.
            let output = future.await;
            (Some(output), true)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn fast_future_wins_before_the_deadline() {
        let cancel = CancellationToken::new();
        let (output, timed_out) = run_bounded(30, cancel, async { 7_u32 }).await;
        assert_eq!(output, Some(7));
        assert!(!timed_out);
    }

    #[tokio::test]
    async fn zero_disables_the_deadline() {
        let cancel = CancellationToken::new();
        let (output, timed_out) = run_bounded(0, cancel, async { 3_u32 }).await;
        assert_eq!(output, Some(3));
        assert!(!timed_out);
    }

    #[tokio::test]
    async fn deadline_fires_cancel_and_still_awaits() {
        let cancel = CancellationToken::new();
        let waiter = cancel.clone();
        let pending = async move {
            waiter.cancelled().await;
            "unwound"
        };
        let (output, timed_out) = run_bounded(1, cancel, pending).await;
        assert_eq!(output, Some("unwound"));
        assert!(timed_out);
    }
}
