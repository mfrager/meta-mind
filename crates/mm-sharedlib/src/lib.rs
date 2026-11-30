//! `mm-sharedlib` — native module loading and capability registration.
//!
//! This crate and `mm-plugin-abi` are the only workspace crates allowed
//! `unsafe`. All `unsafe` here is
//! confined to `libloading` symbol lookup and validated raw-pointer handoff
//! at the frozen [`mm_plugin_abi::ABI_VERSION`] = 1 boundary. Nothing here
//! relaxes the workspace `forbid(unsafe_code)` lint elsewhere.
//!
//! Lifecycle: `DISCOVER → LOAD → VALIDATE ABI+MANIFEST → INITIALIZE →
//! REGISTER CAPABILITIES → ACTIVE → DEACTIVATE → UNLOAD`, with a
//! quiesce-before-unload barrier. Unload while in-flight calls are running
//! returns [`PluginError::ModuleBusy`], never unloads.
//!
//! Modules are trusted code and run with process privileges. Untrusted
//! modules require process isolation (out of scope).
#![allow(unsafe_code)]

pub mod host;
pub mod registry;

pub use host::host_api_table;
pub use registry::{CallTracker, LoadedModule, ModuleState, PluginError, Registry};
