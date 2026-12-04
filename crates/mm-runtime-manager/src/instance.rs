//! Two-level lifecycle: backends live per process, instances per
//! `(session, runtime, environment)` triple (§14.6).

use crate::RuntimeId;

/// Instance state machine: Created → Ready ↔ Busy → Ready; Busy may
/// reset/crash; Ready may shut down to Closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstanceState {
    /// Allocated but not initialized.
    Created,
    /// Idle and able to accept work.
    Ready,
    /// Exactly one active execution (never shared).
    Busy,
    /// Crashed; next command gets a fresh instance.
    Failed,
    /// Shut down; workers and temp dirs released.
    Closed,
}

/// Descriptor for one interpreter/worker instance.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RuntimeInstanceDesc {
    /// Backend id.
    pub runtime: RuntimeId,
    /// Owning session (instance keys include the session so NC17 cannot happen).
    pub session: String,
    /// Environment id, when pinned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
    /// Current state.
    pub state: InstanceState,
}
