//! `Plugin` trait, contexts, handle, errors (design §3.4, §3.8).

use std::collections::HashMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::contract::ResourceContract;
use crate::manifest::{
    EventId, FrontendBinding, Permission, PluginId, ResourceDeclaration, ResourceRequirement,
    ResourceUse, SectionId, Version,
};

/// Errors for plugin apply and contract checks.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum PluginError {
    #[error("missing required resource: {0}")]
    MissingRequirement(String),
    #[error("unknown resource or event: {0}")]
    UnknownId(String),
    #[error("permission denied: {0}")]
    Denied(String),
    #[error("bad config: {0}")]
    BadConfig(String),
}

/// Full manifest for one plugin (design §3.2 + §3.11 frontend link).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginManifest {
    pub id: PluginId,
    pub section: SectionId,
    pub version: Version,
    pub requires: Vec<ResourceRequirement>,
    pub optional: Vec<ResourceRequirement>,
    pub provides: Vec<ResourceDeclaration>,
    pub uses: Vec<ResourceUse>,
    pub subscribes: Vec<EventId>,
    pub permissions: Vec<Permission>,
    #[serde(default)]
    pub frontend: FrontendBinding,
    #[serde(default)]
    pub config: HashMap<String, serde_json::Value>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub enabled: bool,
}

/// Key-value config for one plugin instance.
#[derive(Debug, Clone, Default)]
pub struct PluginConfig {
    pub values: HashMap<String, serde_json::Value>,
}

/// Runtime-wide view handed to `apply`. Kept thin in Phase 1.
#[derive(Debug, Clone, Default)]
pub struct PluginContext {
    pub config: PluginConfig,
}

/// Section view handed to `apply` (design §3.4).
#[derive(Debug, Clone)]
pub struct SectionContext {
    pub id: SectionId,
}

impl SectionContext {
    #[must_use]
    pub fn new(id: SectionId) -> Self {
        Self { id }
    }
}

/// Handle returned by `apply`. The manager owns it.
/// It owns all registrations made by one plugin instance.
#[derive(Default)]
pub struct PluginHandle {
    plugin: Option<PluginId>,
    contracts: Vec<ResourceContract>,
    on_close: Vec<Arc<dyn Fn() + Send + Sync>>,
}

impl PluginHandle {
    #[must_use]
    pub fn new(plugin: PluginId, contracts: Vec<ResourceContract>) -> Self {
        Self {
            plugin: Some(plugin),
            contracts,
            on_close: Vec::new(),
        }
    }

    /// Add a close hook (task cancel, timer stop, sub drop).
    pub fn on_close(&mut self, f: Arc<dyn Fn() + Send + Sync>) {
        self.on_close.push(f);
    }

    #[must_use]
    pub fn plugin(&self) -> Option<&PluginId> {
        self.plugin.as_ref()
    }

    #[must_use]
    pub fn contracts(&self) -> &[ResourceContract] {
        &self.contracts
    }
}

impl Drop for PluginHandle {
    fn drop(&mut self) {
        for f in &self.on_close {
            f();
        }
    }
}

/// Plain Rust component. No graph edits. No string calls on hot paths.
pub trait Plugin: Send + Sync {
    fn manifest(&self) -> PluginManifest;
    fn apply(&self, ctx: &PluginContext, section: &SectionContext) -> Result<PluginHandle, PluginError>;
}

/// Check that every `requires` id is known and every `provides` id is known.
pub fn validate_manifest(m: &PluginManifest) -> Result<(), PluginError> {
    for r in m.requires.iter().chain(m.optional.iter()) {
        if !crate::catalog::is_known_resource(r.id.0.as_str()) {
            return Err(PluginError::UnknownId(r.id.0.clone()));
        }
    }
    for p in &m.provides {
        if !crate::catalog::is_known_resource(p.id.0.as_str()) {
            return Err(PluginError::UnknownId(p.id.0.clone()));
        }
    }
    for e in &m.subscribes {
        if !crate::catalog::is_known_event(e.0.as_str()) {
            return Err(PluginError::UnknownId(e.0.clone()));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::{AccessMode, MergeMode, Scope};
    use crate::manifest::{ResourceId, Version};

    struct Ping;

    impl Plugin for Ping {
        fn manifest(&self) -> PluginManifest {
            PluginManifest {
                id: PluginId("ping".into()),
                section: SectionId("tools".into()),
                version: Version("1.0.0".into()),
                requires: vec![],
                optional: vec![],
                provides: vec![ResourceDeclaration {
                    id: ResourceId("tools.execute".into()),
                }],
                uses: vec![],
                subscribes: vec![],
                permissions: vec![],
                frontend: FrontendBinding::default(),
                config: HashMap::new(),
                scope: Some("session".into()),
                enabled: true,
            }
        }

        fn apply(
            &self,
            _ctx: &PluginContext,
            _section: &SectionContext,
        ) -> Result<PluginHandle, PluginError> {
            Ok(PluginHandle::new(
                PluginId("ping".into()),
                vec![ResourceContract {
                    id: ResourceId("tools.execute".into()),
                    version: Version("1.0".into()),
                    face: "ToolsExecute".into(),
                    access: vec![AccessMode::Invoke],
                    merge: MergeMode::Pipeline,
                    scope: Scope::Session,
                }],
            ))
        }
    }

    #[test]
    fn manifest_validates_and_handle_owns_contracts() {
        let p = Ping;
        let m = p.manifest();
        validate_manifest(&m).unwrap();
        let h = p
            .apply(
                &PluginContext::default(),
                &SectionContext::new(SectionId("tools".into())),
            )
            .unwrap();
        assert_eq!(h.contracts().len(), 1);
        assert_eq!(h.contracts()[0].id.0, "tools.execute");
    }
}
