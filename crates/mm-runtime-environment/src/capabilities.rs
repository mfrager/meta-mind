//! The environment capability model.
//!
//! The agent loop never asks *which* backend it runs against; it asks what
//! the run can do (shell, files, network, snapshots). [`TriState`]
//! distinguishes available, denied-by-policy, and genuinely unsupported so
//! callers can tell "forbidden" from "impossible".

use serde::{Deserialize, Serialize};

/// Availability of one capability.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TriState {
    /// Usable in this environment.
    Available,
    /// Exists but refused by policy.
    Denied,
    /// The backend has no such capability.
    Unsupported,
}

/// What one environment instance can do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EnvironmentCapabilities {
    /// Shell execution (`bash`-style tooling).
    pub shell: TriState,
    /// File reads.
    pub file_read: TriState,
    /// File writes.
    pub file_write: TriState,
    /// Raw process execution (beyond the shell interpreter).
    pub process_exec: TriState,
    /// Network access.
    pub network: TriState,
    /// Snapshot / restore.
    pub snapshots: TriState,
    /// Interactive sessions.
    pub interactive: TriState,
    /// Named persistent workspaces.
    pub persistent_workspace: TriState,
}

impl Default for EnvironmentCapabilities {
    fn default() -> Self {
        Self::shell_only()
    }
}

impl EnvironmentCapabilities {
    /// A virtual-shell environment: shell + files + snapshots, nothing else.
    pub fn shell_only() -> Self {
        use TriState::{Available, Unsupported};
        Self {
            shell: Available,
            file_read: Available,
            file_write: Available,
            process_exec: Unsupported,
            network: Unsupported,
            snapshots: Available,
            interactive: Unsupported,
            persistent_workspace: Unsupported,
        }
    }

    /// No capabilities at all.
    pub fn none() -> Self {
        use TriState::Unsupported;
        Self {
            shell: Unsupported,
            file_read: Unsupported,
            file_write: Unsupported,
            process_exec: Unsupported,
            network: Unsupported,
            snapshots: Unsupported,
            interactive: Unsupported,
            persistent_workspace: Unsupported,
        }
    }
}

/// Where an environment's filesystem lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilesystemKind {
    /// Backend-private in-memory filesystem.
    Memory,
    /// Backend-private virtual filesystem (may persist per instance).
    Virtual,
    /// Mounted workspace backed by project files.
    Mounted,
    /// Direct host filesystem access. Requires explicit review (Phase 7+).
    Host,
}

/// Interpreters the environment offers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InterpreterList {
    /// Interpreter names (e.g. `["bash", "sh"]`).
    pub interpreters: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_only_has_no_network_or_process_exec() {
        let caps = EnvironmentCapabilities::shell_only();
        assert_eq!(caps.shell, TriState::Available);
        assert_eq!(caps.network, TriState::Unsupported);
        assert_eq!(caps.process_exec, TriState::Unsupported);
    }
}
