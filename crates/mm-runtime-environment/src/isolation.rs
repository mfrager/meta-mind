//! Isolation descriptors and effective permissions.
//!
//! The descriptor records the actual boundary (`InProcessVirtual` is not a
//! sandbox and must never be labelled like one) plus the granted
//! capabilities. It is derived by Meta-Mind from the environment profile and
//! authorization policy — never self-attested by the backend alone.

use serde::{Deserialize, Serialize};

use crate::capabilities::FilesystemKind;

/// The actual execution boundary of a backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IsolationKind {
    /// In-process virtual shell (Bashkit). Bounded shell/filesystem work;
    /// not OS-level isolation.
    InProcessVirtual,
    /// OS-level process isolation (container).
    Container,
    /// Separately managed guest OS (VM / microVM).
    Vm,
    /// Execution on an explicitly trusted remote host.
    RemoteHost,
    /// Direct host execution. Requires an explicit policy decision.
    HostExec,
}

/// One enforcement mechanism backing the descriptor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Enforcement {
    /// What is enforced (e.g. `"network_egress"`, `"filesystem_scope"`).
    pub mechanism: String,
    /// Whether the backend actively enforces it.
    pub enforced: bool,
}

/// The isolation boundary plus its enforcement detail.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IsolationDescriptor {
    /// The boundary kind.
    pub kind: IsolationKind,
    /// Enforcement mechanisms and whether each is active.
    pub enforcement: Vec<Enforcement>,
    /// Human-readable audit note (profile, limits, allowlists applied).
    pub audit_note: String,
}

impl IsolationDescriptor {
    /// The Bashkit-class descriptor: in-process virtual shell.
    pub fn in_process_virtual(audit_note: impl Into<String>) -> Self {
        Self {
            kind: IsolationKind::InProcessVirtual,
            enforcement: vec![
                Enforcement {
                    mechanism: "no_host_process_execution".into(),
                    enforced: true,
                },
                Enforcement {
                    mechanism: "virtual_filesystem".into(),
                    enforced: true,
                },
                Enforcement {
                    mechanism: "network_deny_by_default".into(),
                    enforced: true,
                },
            ],
            audit_note: audit_note.into(),
        }
    }
}

/// Permissions Meta-Mind derived from the profile and policy and handed to
/// the backend. The backend enforces what it can; creation fails if a
/// required property cannot be enforced.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectivePermissions {
    /// Filesystem backing for this environment.
    pub filesystem: FilesystemKind,
    /// Whether network egress is permitted at all.
    pub network_egress: bool,
    /// Explicitly allowed hosts (empty means none).
    pub allowed_hosts: Vec<String>,
    /// Whether host filesystem access is granted (v1: always false).
    pub host_filesystem: bool,
}

impl EffectivePermissions {
    /// The v1 hardened default: virtual FS, no egress, no host access.
    pub fn hardened() -> Self {
        Self {
            filesystem: FilesystemKind::Virtual,
            network_egress: false,
            allowed_hosts: Vec::new(),
            host_filesystem: false,
        }
    }
}
