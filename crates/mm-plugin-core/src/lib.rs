//! `mm-plugin-core` — Phase 1 plugin API (§3.4–§3.6, §3.10–§3.11).
//!
//! Small code API all plugins use. No manager, no graph, no VFS here.
//! Two final packs load through this API:
//! `core` (basic loop only) and `heelo` (HEELO primitive bindings).

#![forbid(unsafe_code)]

pub mod catalog;
pub mod contract;
pub mod manifest;
pub mod plugin;

pub use catalog::{ALL_EVENTS, ALL_RESOURCES};
pub use contract::{AccessMode, MergeMode, ResourceContract, Scope};
pub use manifest::{
    EventId, FrontendBinding, Permission, PluginId, ResourceDeclaration, ResourceId,
    ResourceRequirement, ResourceUse, SectionId, Version,
};
pub use plugin::{
    Plugin, PluginConfig, PluginContext, PluginError, PluginHandle, PluginManifest, SectionContext,
};
