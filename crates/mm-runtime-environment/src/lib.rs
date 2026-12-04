//! `mm-runtime-environment` — the Meta-Mind runtime-environment contracts.
//!
//! This crate defines what an execution environment **is**: creation,
//! execution, file access, snapshots, and cleanup behind an explicit
//! capability and isolation model. It owns the [`RuntimeEnvironment`] trait,
//! the opaque [`ids::EnvironmentHandle`], capabilities, isolation
//! descriptors, execution/file types, the [`manager::EnvironmentManager`],
//! and scripted mocks for the contract suite.
//!
//! # Invariants
//!
//! - No backend types leak out: the shell tool the model sees is described
//!   by [`tool::RuntimeToolDef`], never by a backend-native tool object.
//! - `Bashkit`-class backends are [`isolation::IsolationKind::InProcessVirtual`]:
//!   a virtual shell with a virtual filesystem, not an OS sandbox.
//! - Network egress and host filesystem access are deny-by-default; the
//!   model can never grant itself more access.
//! - This crate depends on no loop crate, no provider, and no global state.

#![forbid(unsafe_code)]

pub mod capabilities;
pub mod config;
pub mod errors;
pub mod execution;
pub mod files;
pub mod ids;
pub mod isolation;
pub mod lifecycle;
pub mod manager;
pub mod mock;
pub mod tool;

pub use capabilities::{EnvironmentCapabilities, FilesystemKind, InterpreterList, TriState};
pub use config::{
    EnvironmentConfig, FilesystemPolicy, NetworkPolicy, ResourceLimits, RetentionPolicy,
};
pub use errors::EnvironmentError;
pub use execution::{ExecutionRequest, ExecutionResult, ResourceUsage, TruncationInfo};
// Phase 1 facade (§14.15): the environment maps over the manager. Re-export
// the manager so callers use one facade path; the manager itself stays
// dependency-free (no yoagent, no bashkit).
pub use files::{EnvironmentPath, FileContent};
pub use ids::{EnvironmentHandle, EnvironmentId, LifecycleState, SnapshotId};
pub use isolation::{EffectivePermissions, Enforcement, IsolationDescriptor, IsolationKind};
pub use lifecycle::{EnvironmentSnapshot, RuntimeEnvironment, SnapshotMeta};
pub use manager::{validate_handle, EnvironmentManager};
pub use mm_runtime_manager as manager_backend;
pub use mock::{MockEnvironment, MockManager};
pub use tool::{
    bash_tool_def, bash_tool_json_schema, ConcurrencyClass, RuntimeToolDef, ToolClassification,
};
