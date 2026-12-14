//! Environment configuration: profiles, retention, limits, policies.

use serde::{Deserialize, Serialize};

use crate::capabilities::FilesystemKind;
use crate::errors::EnvironmentError;
use crate::isolation::EffectivePermissions;

/// How long the environment lives.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RetentionPolicy {
    /// Destroyed when the run ends.
    Ephemeral,
    /// Reused across runs in the session, then cleaned up.
    Session,
    /// Attached to a named persistent workspace.
    NamedWorkspace {
        /// Workspace name.
        name: String,
    },
}

/// Resource budgets. Per-execution limits reset each call; session limits
/// accumulate across calls on the same interpreter so fan-out cannot evade
/// the budget.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ResourceLimits {
    /// Max commands per execution.
    pub max_commands_per_execution: u32,
    /// Max commands across the session.
    pub max_session_commands: u64,
    /// Max stdout bytes kept per execution.
    pub max_stdout_bytes: usize,
    /// Max stdout bytes across the session.
    pub max_session_output_bytes: u64,
    /// Execution timeout in milliseconds.
    pub exec_timeout_ms: u64,
    /// Max shell function depth.
    pub function_depth: u32,
}

impl Default for ResourceLimits {
    /// The hardened v1 profile.
    fn default() -> Self {
        Self {
            max_commands_per_execution: 1000,
            max_session_commands: 100_000,
            max_stdout_bytes: 512 * 1024,
            max_session_output_bytes: 64 * 1024 * 1024,
            exec_timeout_ms: 120_000,
            function_depth: 64,
        }
    }
}

/// Network policy. Deny-by-default: no egress unless explicitly allowed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkPolicy {
    /// Whether any egress is permitted.
    pub egress: bool,
    /// Explicitly allowed hosts. Set only by the runtime manager, never by
    /// the model.
    pub allowlist: Vec<String>,
}

impl NetworkPolicy {
    /// Deny all egress.
    pub fn deny() -> Self {
        Self {
            egress: false,
            allowlist: Vec::new(),
        }
    }
}

/// Filesystem policy. v1 uses memory/virtual backings only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FilesystemPolicy {
    /// Filesystem backing.
    pub kind: FilesystemKind,
    /// Whether writes are permitted.
    pub writable: bool,
}

impl Default for FilesystemPolicy {
    fn default() -> Self {
        Self {
            kind: FilesystemKind::Memory,
            writable: true,
        }
    }
}

/// Everything needed to create one environment instance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvironmentConfig {
    /// Backend id (e.g. `"bashkit"`).
    pub backend: String,
    /// Named resource profile (e.g. `"hardened"`).
    pub profile: String,
    /// Lifetime policy.
    pub retention: RetentionPolicy,
    /// Resource budgets.
    pub limits: ResourceLimits,
    /// Network policy.
    pub network: NetworkPolicy,
    /// Filesystem policy.
    pub filesystem: FilesystemPolicy,
    /// Working directory inside the environment.
    pub working_dir: String,
    /// Virtual identity (user/hostname seed), not a host credential.
    pub identity: String,
    /// Owning tenant.
    pub tenant: String,
    /// Owning project.
    pub project: String,
}

impl EnvironmentConfig {
    /// The hardened v1 default for one tenant/project.
    pub fn hardened(
        backend: impl Into<String>,
        tenant: impl Into<String>,
        project: impl Into<String>,
    ) -> Self {
        Self {
            backend: backend.into(),
            profile: "hardened".into(),
            retention: RetentionPolicy::Session,
            limits: ResourceLimits::default(),
            network: NetworkPolicy::deny(),
            filesystem: FilesystemPolicy::default(),
            working_dir: "/workspace".into(),
            identity: "metamind-agent".into(),
            tenant: tenant.into(),
            project: project.into(),
        }
    }

    /// Reject configurations the backends must never run.
    pub fn validate(&self) -> Result<(), EnvironmentError> {
        if self.backend.trim().is_empty() {
            return Err(EnvironmentError::Backend(
                "backend must not be empty".into(),
            ));
        }
        if self.tenant.trim().is_empty() || self.project.trim().is_empty() {
            return Err(EnvironmentError::Denied(
                "tenant and project are required".into(),
            ));
        }
        if self.working_dir.trim().is_empty() || !self.working_dir.starts_with('/') {
            return Err(EnvironmentError::InvalidPath(
                "working_dir must be an absolute virtual path".into(),
            ));
        }
        if self.network.egress && self.network.allowlist.is_empty() {
            return Err(EnvironmentError::Denied(
                "egress requires an explicit host allowlist".into(),
            ));
        }
        if matches!(self.filesystem.kind, FilesystemKind::Host) {
            return Err(EnvironmentError::Denied(
                "host filesystem access is not permitted in v1".into(),
            ));
        }
        Ok(())
    }

    /// The effective permissions derived from this configuration.
    pub fn effective_permissions(&self) -> EffectivePermissions {
        EffectivePermissions {
            filesystem: self.filesystem.kind,
            network_egress: self.network.egress,
            allowed_hosts: self.network.allowlist.clone(),
            host_filesystem: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hardened_defaults_deny_network_and_host_fs() {
        let config = EnvironmentConfig::hardened("bashkit", "t", "p");
        assert!(!config.network.egress);
        assert!(config.network.allowlist.is_empty());
        let permissions = config.effective_permissions();
        assert!(!permissions.network_egress);
        assert!(!permissions.host_filesystem);
        config.validate().unwrap();
    }

    #[test]
    fn egress_without_allowlist_is_rejected() {
        let mut config = EnvironmentConfig::hardened("bashkit", "t", "p");
        config.network.egress = true;
        assert!(matches!(
            config.validate(),
            Err(EnvironmentError::Denied(_))
        ));
    }

    #[test]
    fn host_filesystem_is_rejected_in_v1() {
        let mut config = EnvironmentConfig::hardened("bashkit", "t", "p");
        config.filesystem.kind = FilesystemKind::Host;
        assert!(matches!(
            config.validate(),
            Err(EnvironmentError::Denied(_))
        ));
    }
}
