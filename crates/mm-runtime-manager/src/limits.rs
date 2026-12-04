//! `RuntimeLimits`: the only authority a backend has (§14.5).

use std::time::Duration;

/// Enforced outside the interpreter; the model can never raise one (NC15).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RuntimeLimits {
    /// Wall-clock ceiling for one execution.
    #[serde(default = "default_wall_ms")]
    pub wall_ms: u64,
    /// CPU ceiling in milliseconds.
    #[serde(default = "default_cpu_ms")]
    pub cpu_ms: u64,
    /// Memory ceiling in bytes.
    #[serde(default = "default_memory_bytes")]
    pub memory_bytes: u64,
    /// Max stdout+stderr bytes kept inline.
    #[serde(default = "default_output_bytes")]
    pub output_bytes: u64,
    /// Max file bytes a command may commit.
    #[serde(default = "default_file_bytes")]
    pub file_bytes: u64,
    /// Max child processes.
    #[serde(default = "default_processes")]
    pub processes: u32,
    /// Whether any network egress is allowed (default deny).
    #[serde(default)]
    pub network_allowed: bool,
}

fn default_wall_ms() -> u64 {
    30_000
}
fn default_cpu_ms() -> u64 {
    30_000
}
fn default_memory_bytes() -> u64 {
    512 * 1024 * 1024
}
fn default_output_bytes() -> u64 {
    16 * 1024 * 1024
}
fn default_file_bytes() -> u64 {
    64 * 1024 * 1024
}
fn default_processes() -> u32 {
    32
}

impl Default for RuntimeLimits {
    fn default() -> Self {
        Self {
            wall_ms: default_wall_ms(),
            cpu_ms: default_cpu_ms(),
            memory_bytes: default_memory_bytes(),
            output_bytes: default_output_bytes(),
            file_bytes: default_file_bytes(),
            processes: default_processes(),
            network_allowed: false,
        }
    }
}

impl RuntimeLimits {
    /// Wall ceiling as a `Duration`.
    #[must_use]
    pub fn wall(&self) -> Duration {
        Duration::from_millis(self.wall_ms)
    }

    /// Clamp a requested per-command timeout to the host ceiling.
    /// Returns `(effective_ms, clamped)`.
    #[must_use]
    pub fn clamp_timeout(&self, requested_ms: Option<u64>) -> (u64, bool) {
        match requested_ms {
            None => (self.wall_ms, false),
            Some(ms) if ms <= self.wall_ms => (ms, false),
            Some(_) => (self.wall_ms, true),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeout_clamp_never_exceeds_ceiling() {
        let limits = RuntimeLimits::default();
        assert_eq!(limits.clamp_timeout(None), (30_000, false));
        assert_eq!(limits.clamp_timeout(Some(1_000)), (1_000, false));
        assert_eq!(limits.clamp_timeout(Some(30_000)), (30_000, false));
        let (effective, clamped) = limits.clamp_timeout(Some(300_000));
        assert_eq!(effective, 30_000);
        assert!(clamped);
    }
}
