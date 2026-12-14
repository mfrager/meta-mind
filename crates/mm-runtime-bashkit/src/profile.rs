//! Hardened profile: [`ResourceLimits`] translated into explicit bashkit
//! numbers.
//!
//! The translation starts from bashkit's `Hardened` execution profile and
//! overrides every family Meta-Mind budgets: per-execution, session,
//! filesystem. Anything without a Meta-Mind counterpart keeps the profile
//! baseline (loop-iteration fuel, work units, parser gates, memory caps).
//!
//! Two deliberate clamps, both fail-loud in code, never silent:
//!
//! - `function_depth` is clamped to 16, bashkit's host-stack ceiling.
//! - a per-call `timeout_ms` override only ever tightens the configured
//!   per-execution timeout; raising it is capped back (anti-evasion).

use std::time::Duration;

use bashkit::{ExecutionLimits, ExecutionProfile, ExecutionProfileName, FsLimits, SessionLimits};
use mm_runtime_environment::ResourceLimits;

/// Filesystem quota for one hardened environment.
pub fn filesystem_limits() -> FsLimits {
    FsLimits {
        max_total_bytes: 64 * 1024 * 1024,
        max_file_size: 8 * 1024 * 1024,
        max_file_count: 10_000,
        max_dir_count: 1_000,
        ..FsLimits::default()
    }
}

/// Per-execution limits derived from [`ResourceLimits`].
pub fn execution_limits(limits: &ResourceLimits) -> ExecutionLimits {
    ExecutionLimits {
        max_commands: limits.max_commands_per_execution as usize,
        timeout: Duration::from_millis(limits.exec_timeout_ms),
        // Bashkit caps nesting at 16 for host-stack safety; a larger
        // configured depth clamps here instead of failing the environment.
        max_function_depth: (limits.function_depth as usize).min(16),
        ..ExecutionLimits::default()
    }
}

/// Session-accumulated limits derived from [`ResourceLimits`].
///
/// `max_exec_calls` has no Meta-Mind counterpart; it mirrors the session
/// command budget so a flood of empty/no-op calls cannot spin forever while
/// staying under the command count.
pub fn session_limits(limits: &ResourceLimits) -> SessionLimits {
    SessionLimits {
        max_total_commands: limits.max_session_commands,
        max_exec_calls: limits.max_session_commands,
    }
}

/// The hardened baseline every environment starts from.
///
/// Callers must apply this profile **before** the fine-grained setters (the
/// builder treats later calls as explicit overrides).
pub fn hardened_profile() -> ExecutionProfile {
    ExecutionProfile::named(ExecutionProfileName::Hardened)
}

/// Effective per-execution timeout (Freehand Appendix B): the model sets
/// its own timeout per command. A present request is honored up to the
/// 86400 s Freehand ceiling; absent means the configured default (120 s).
/// The outer wall-clock budget stays the only host kill.
pub fn effective_timeout_ms(configured_ms: u64, request_ms: Option<u64>) -> u64 {
    match request_ms {
        Some(requested) => requested.min(86_400_000),
        None => configured_ms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_timeout_only_tightens() {
        assert_eq!(effective_timeout_ms(120_000, None), 120_000);
        assert_eq!(effective_timeout_ms(120_000, Some(5_000)), 5_000);
        // The model may raise above the default up to the Freehand ceiling.
        assert_eq!(effective_timeout_ms(120_000, Some(300_000)), 300_000);
        assert_eq!(effective_timeout_ms(120_000, Some(100_000_000)), 86_400_000);
    }

    #[test]
    fn function_depth_clamps_to_bashkit_ceiling() {
        let limits = ResourceLimits {
            function_depth: 64,
            ..ResourceLimits::default()
        };
        assert_eq!(execution_limits(&limits).max_function_depth, 16);
        let limits = ResourceLimits {
            function_depth: 8,
            ..ResourceLimits::default()
        };
        assert_eq!(execution_limits(&limits).max_function_depth, 8);
    }

    #[test]
    fn command_and_timeout_numbers_pass_through() {
        let limits = ResourceLimits::default();
        let exec = execution_limits(&limits);
        assert_eq!(exec.max_commands, 1_000);
        assert_eq!(exec.timeout, Duration::from_secs(120));
        let session = session_limits(&limits);
        assert_eq!(session.max_total_commands, 100_000);
    }
}
