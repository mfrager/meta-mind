//! `mm-runtime-node` — Phase 7 second runtime (S9, O16, V15).
//!
//! Call chain: yoagent → bash tool → bashkit → `node` command →
//! `RuntimeManager` → this backend → `node` worker subprocess. Script
//! failure is `Ok` with nonzero exit; only infrastructure failure is `Err`
//! (NC16). The backend serves `javascript`/`js`/`node`; registration is one
//! line plus the `runtime.node.enabled` config key (V15 diff audit).

#![forbid(unsafe_code)]

#[cfg(feature = "node")]
pub mod backend;
pub mod config;
#[cfg(feature = "node")]
pub mod diagnostics;

#[cfg(feature = "node")]
pub use backend::{test_context, NodeBackend, TestFs, BACKEND_ID};
pub use config::NodeExecutionConfig;
