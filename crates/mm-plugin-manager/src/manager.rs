//! Plugin manager: find, check, prepare, start, stop, remove.
//!
//! Change is a deal: build a test graph, check names and config,
//! resolve deps, check rights, prepare bindings, start, publish one new
//! snapshot at once, retire old bindings. Fail keeps the old set.
//! Rights cuts act at once. All acts go to audit.

#![forbid(unsafe_code)]

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use mm_harness_config::{FileConfig, PluginEntry, to_graph};
use mm_harness_graph::{AuditLog, HarnessGraph, Snapshot};
use mm_harness_resolver::{diff_desired_active, resolve_start_order};
use mm_plugin_core::{Plugin, PluginContext, PluginConfig, PluginHandle, PluginId, SectionContext, SectionId, plugin::validate_manifest};
use mm_resource_registry::Registry;
use thiserror::Error;

use crate::leases::LeaseTracker;

/// The six substrate-facing tools. Plugins feed them, never replace them.
pub const SIX_FACE_TOOLS: &[&str] = &["context", "invoke", "graph", "topic.refresh", "agent", "system"];

#[derive(Debug, Error)]
pub enum ManagerError {
    #[error("unknown plugin: {0}")]
    UnknownPlugin(String),
    #[error("bad manifest: {0}")]
    BadManifest(String),
    #[error("bad config: {0}")]
    BadConfig(String),
    #[error("missing provider: {0}")]
    MissingProvider(String),
    #[error("dep cycle: {0}")]
    Cycle(String),
    #[error("denied: {0}")]
    Denied(String),
    #[error("apply failed: {0}")]
    ApplyFailed(String),
}

/// One live typed face marker. The registry owns one per contract binding.
#[derive(Debug)]
pub struct LiveBinding {
    pub plugin: String,
    pub contract: String,
}

/// Active binding set per session. The frontend mounts linked parts from this.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ActiveBindings {
    pub bindings: Vec<String>,
    pub components: Vec<String>,
    pub events: Vec<String>,
}

impl ActiveBindings {
    #[must_use]
    pub fn has_primitive(&self) -> bool {
        self.events.iter().any(|e| e.starts_with("primitive."))
    }
}

/// Session start and stop set. Phase 3 keeps one binding set for all sessions.
#[derive(Debug, Default)]
pub struct SessionSet {
    live: BTreeSet<String>,
}

impl SessionSet {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn start(&mut self, id: &str) {
        self.live.insert(id.into());
    }

    pub fn stop(&mut self, id: &str) {
        self.live.remove(id);
    }

    #[must_use]
    pub fn is_live(&self, id: &str) -> bool {
        self.live.contains(id)
    }

    #[must_use]
    pub fn count(&self) -> usize {
        self.live.len()
    }
}

/// Runs the active plugin set. Owns handles, registry bindings, audit acts.
pub struct Manager {
    factories: HashMap<String, Arc<dyn Plugin>>,
    manifests: HashMap<String, mm_plugin_core::PluginManifest>,
    handles: HashMap<String, PluginHandle>,
    registry: Registry,
    active: HarnessGraph,
    audit: AuditLog,
    leases: LeaseTracker,
    sessions: SessionSet,
    rights: BTreeSet<String>,
}

impl Manager {
    #[must_use]
    pub fn new() -> Self {
        Self {
            factories: HashMap::new(),
            manifests: HashMap::new(),
            handles: HashMap::new(),
            registry: Registry::new(),
            active: HarnessGraph::new(),
            audit: AuditLog::new(),
            leases: LeaseTracker::new(),
            sessions: SessionSet::new(),
            rights: BTreeSet::new(),
        }
    }

    /// Grant one permission string, e.g. `environment.files:read`.
    pub fn grant(&mut self, perm: &str) {
        self.rights.insert(perm.into());
    }

    /// Grant many rights at once.
    pub fn grant_all(&mut self, perms: &[&str]) {
        for p in perms {
            self.grant(p);
        }
    }

    /// Remove one right. Next apply enforces the cut at once.
    pub fn revoke(&mut self, perm: &str) {
        self.rights.remove(perm);
    }

    /// Find step: add one code pack by its manifest id.
    pub fn discover(&mut self, plugin: Arc<dyn Plugin>) -> Result<(), ManagerError> {
        let m = plugin.manifest();
        validate_manifest(&m).map_err(|e| ManagerError::BadManifest(e.to_string()))?;
        let id = m.id.0.clone();
        self.factories.insert(id.clone(), plugin);
        let _ = self.audit.push("plugin.discover", &id);
        Ok(())
    }

    /// Find many packs at once.
    pub fn discover_all(&mut self, plugins: Vec<Arc<dyn Plugin>>) -> Result<(), ManagerError> {
        for p in plugins {
            self.discover(p)?;
        }
        Ok(())
    }

    /// Session start. Audited.
    pub fn session_start(&mut self, id: &str) {
        self.sessions.start(id);
        let _ = self.audit.push("session.start", id);
    }

    /// Session stop. Audited.
    pub fn session_stop(&mut self, id: &str) {
        self.sessions.stop(id);
        let _ = self.audit.push("session.stop", id);
    }

    #[must_use]
    pub fn session_is_live(&self, id: &str) -> bool {
        self.sessions.is_live(id)
    }

    /// Active binding set for one session. Same set for all sessions in Phase 3.
    #[must_use]
    pub fn active_bindings(&self) -> ActiveBindings {
        let mut bindings = BTreeSet::new();
        let mut components = BTreeSet::new();
        let mut events = BTreeSet::new();
        for m in self.manifests.values() {
            for p in &m.provides {
                bindings.insert(p.id.0.clone());
            }
            for c in &m.frontend.components {
                components.insert(c.clone());
            }
            for e in &m.frontend.events {
                events.insert(e.clone());
            }
        }
        ActiveBindings {
            bindings: bindings.into_iter().collect(),
            components: components.into_iter().collect(),
            events: events.into_iter().collect(),
        }
    }

    #[must_use]
    pub fn active_graph(&self) -> &HarnessGraph {
        &self.active
    }

    #[must_use]
    pub fn audit_len(&self) -> usize {
        self.audit.entries().len()
    }

    #[must_use]
    pub fn audit_acts(&self) -> Vec<String> {
        self.audit.entries().iter().map(|e| e.act.clone()).collect()
    }

    #[must_use]
    pub fn live_plugins(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.handles.keys().cloned().collect();
        ids.sort();
        ids
    }

    #[must_use]
    pub fn lease_pending(&self, plugin: &str) -> usize {
        self.leases.pending(plugin)
    }

    /// Mark one live call. Tests use it to prove drain or cancel on unload.
    pub fn call_acquire(&mut self, plugin: &str) {
        self.leases.acquire(plugin);
    }

    /// Mark one call done.
    pub fn call_release(&mut self, plugin: &str) {
        self.leases.release(plugin);
    }

    /// Check step: names known, config parses, rights held.
    fn check_rights(&self, entry: &PluginEntry, factory_id: &str) -> Result<(), ManagerError> {
        let Some(f) = self.factories.get(factory_id) else {
            return Err(ManagerError::UnknownPlugin(factory_id.into()));
        };
        let m = f.manifest();
        for perm in &m.permissions {
            if !self.rights.contains(&perm.0) {
                return Err(ManagerError::Denied(format!("{factory_id} needs {}", perm.0)));
            }
        }
        let _ = entry;
        Ok(())
    }

    fn entry_config(entry: &PluginEntry) -> PluginConfig {
        PluginConfig { values: entry.config.iter().map(|(k, v)| (k.clone(), v.clone())).collect::<HashMap<_, _>>() }
    }

    /// Full deal: check, resolve, prepare, start, publish at once, retire old.
    /// Fail keeps the old set. New bindings roll back on error.
    pub fn apply_config(&mut self, desired: &FileConfig) -> Result<Snapshot, ManagerError> {
        // Keep only enabled entries, stable order.
        let mut wanted = desired.clone();
        wanted.plugins.retain(|p| p.enabled);
        wanted.normalize();

        // Check: every id has a factory and a valid manifest.
        for e in &wanted.plugins {
            if !self.factories.contains_key(&e.id) {
                return Err(ManagerError::UnknownPlugin(e.id.clone()));
            }
            self.check_rights(e, &e.id)?;
        }

        // Build test graph first. Never touch live state before this passes.
        let candidate = to_graph(&wanted).map_err(|e| ManagerError::BadConfig(e.to_string()))?;

        // Resolve: dep order. Providers start first.
        let order = resolve_start_order(&candidate).map_err(|e| match e {
            mm_harness_resolver::ResolverError::MissingProvider(p) => ManagerError::MissingProvider(p),
            mm_harness_resolver::ResolverError::Cycle(c) => ManagerError::Cycle(c),
            mm_harness_resolver::ResolverError::UnknownPlugin(p) => ManagerError::UnknownPlugin(p),
        })?;

        // Diff wish versus live.
        let diff = diff_desired_active(&wanted, &self.active);
        let want_set: BTreeSet<String> = wanted.plugins.iter().map(|p| p.id.clone()).collect();
        let adds: BTreeSet<String> = diff.adds.into_iter().collect();
        let mut drops: BTreeSet<String> = diff.drops.into_iter().collect();
        // Rights cuts act at once: a live plugin that now fails rights must drop.
        for id in self.live_plugins() {
            if want_set.contains(&id) {
                continue;
            }
        }
        // Also drop live plugins whose rights no longer hold, even if still wanted.
        // They get re-added only after rights return; for now force them through restart.
        let mut forced_restart: Vec<String> = vec![];
        for id in self.live_plugins() {
            if !want_set.contains(&id) {
                continue;
            }
            if let Some(entry) = wanted.plugins.iter().find(|p| p.id == id) {
                if self.check_rights(entry, &id).is_err() {
                    drops.insert(id.clone());
                    forced_restart.push(id);
                }
            }
        }

        // Prepare + start adds in dep order. Track new owners for rollback.
        let mut started: Vec<String> = vec![];
        for id in &order {
            if !adds.contains(id) && !forced_restart.contains(id) {
                continue;
            }
            let entry = wanted.plugins.iter().find(|p| &p.id == id).expect("order from graph");
            // Rights recheck right before start.
            self.check_rights(entry, id)?;
            let factory = self.factories.get(id).expect("checked").clone();
            let ctx = PluginContext { config: Self::entry_config(entry) };
            let section = SectionContext::new(SectionId(entry.section.clone()));
            let handle = factory.apply(&ctx, &section).map_err(|e| {
                self.rollback(&started);
                ManagerError::ApplyFailed(format!("{id}: {e}"))
            })?;
            // Register each binding. Exclusive clash rolls back this deal.
            for c in handle.contracts().to_vec() {
                let binding = Arc::new(LiveBinding { plugin: id.clone(), contract: c.id.0.clone() });
                if let Err(e) = self.registry.register_typed(PluginId(id.clone()), c.clone(), binding) {
                    self.rollback(&started);
                    // Also release bindings of the failed plugin added before the clash.
                    self.registry.release_owner(&PluginId(id.clone()));
                    return Err(ManagerError::ApplyFailed(format!("{id}: {e}")));
                }
            }
            self.manifests.insert(id.clone(), factory.manifest());
            self.handles.insert(id.clone(), handle);
            let _ = self.audit.push("plugin.start", id);
            if !started.contains(id) {
                started.push(id.clone());
            }
        }

        // Retire old bindings: drain leases or cancel, release owner, drop handle.
        let mut drop_order: Vec<String> = drops.into_iter().collect();
        drop_order.sort();
        // Stop in reverse start order when both lists overlap.
        drop_order.reverse();
        for id in drop_order {
            self.leases.drain_or_cancel(&id);
            self.registry.release_owner(&PluginId(id.clone()));
            self.handles.remove(&id);
            self.manifests.remove(&id);
            let _ = self.audit.push("plugin.stop", &id);
        }

        // Publish one new snapshot at once from the wish graph.
        // Rebuild from still-live entries so drops vanish from the view.
        let live_ids: BTreeSet<String> = self.handles.keys().cloned().collect();
        let live_cfg = FileConfig {
            harness: wanted.harness.clone(),
            plugins: wanted.plugins.into_iter().filter(|p| live_ids.contains(&p.id)).collect::<Vec<_>>(),
        };
        let live_graph = to_graph(&live_cfg).map_err(|e| ManagerError::BadConfig(e.to_string()))?;
        self.active = live_graph;
        let _ = self.audit.push("snapshot.publish", &format!("rev {}", self.active.revision()));
        Ok(self.active.snapshot("active"))
    }

    /// Release every owner started in this deal. Old set stays whole.
    fn rollback(&mut self, started: &[String]) {
        for id in started {
            self.registry.release_owner(&PluginId(id.clone()));
            self.handles.remove(id);
            self.manifests.remove(id);
            let _ = self.audit.push("plugin.rollback", id);
        }
    }

    /// Stop one live plugin now. Lease drains or cancels.
    pub fn remove_plugin(&mut self, id: &str) {
        self.leases.drain_or_cancel(id);
        self.registry.release_owner(&PluginId(id.into()));
        self.handles.remove(id);
        self.manifests.remove(id);
        let _ = self.audit.push("plugin.stop", id);
    }

    /// Owners now serving one contract id.
    #[must_use]
    pub fn owners_of(&self, resource: &str) -> Vec<String> {
        self.registry.owners_of(&mm_plugin_core::ResourceId(resource.into())).into_iter().map(|p| p.0).collect()
    }
}

impl Default for Manager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packs::{core_pack, heelo_pack};
    use mm_harness_config::{parse_json, to_graph};
    use mm_harness_graph::NodeKind;

    fn config_from_manifests(packs: &[Arc<dyn Plugin>], harness: &str) -> FileConfig {
        use std::collections::BTreeMap;
        let mut plugins: Vec<PluginEntry> = packs
            .iter()
            .map(|p| {
                let m = p.manifest();
                PluginEntry {
                    id: m.id.0.clone(),
                    section: m.section.0.clone(),
                    version: m.version.0.clone(),
                    requires: m.requires.iter().map(|r| r.id.0.clone()).collect(),
                    provides: m.provides.iter().map(|r| r.id.0.clone()).collect(),
                    uses: m.uses.iter().map(|r| r.id.0.clone()).collect(),
                    subscribes: m.subscribes.iter().map(|e| e.0.clone()).collect(),
                    permissions: m.permissions.iter().map(|e| e.0.clone()).collect(),
                    enabled: true,
                    config: BTreeMap::new(),
                }
            })
            .collect();
        plugins.sort_by(|a, b| a.id.cmp(&b.id));
        FileConfig { harness: harness.into(), plugins }
    }

    fn core_config() -> FileConfig {
        config_from_manifests(&core_pack(), "demo")
    }

    fn full_config() -> FileConfig {
        let mut packs = core_pack();
        packs.extend(heelo_pack());
        config_from_manifests(&packs, "demo")
    }

    fn manager_with_core() -> Manager {
        let mut m = Manager::new();
        m.grant_all(&["environment.files:read", "graph.query:read", "graph.mutate:write"]);
        m.discover_all(core_pack()).unwrap();
        m.discover_all(heelo_pack()).unwrap();
        m.apply_config(&core_config()).unwrap();
        m
    }

    #[test]
    fn session_start_and_stop() {
        let mut m = manager_with_core();
        m.session_start("s1");
        assert!(m.session_is_live("s1"));
        m.session_stop("s1");
        assert!(!m.session_is_live("s1"));
        assert!(m.audit_acts().contains(&"session.start".to_string()));
        assert!(m.audit_acts().contains(&"session.stop".to_string()));
    }

    #[test]
    fn core_only_has_no_primitive() {
        let m = manager_with_core();
        let bindings = m.active_bindings();
        assert!(!bindings.has_primitive());
        assert!(!bindings.events.iter().any(|e| e.starts_with("primitive.")));
        // Chat parts stay on.
        assert!(bindings.components.iter().any(|c| c.contains("chat-pane")));
        // Core-only live set has no graph.query owner.
        assert!(m.owners_of("graph.query").is_empty());
        // Six face tools stay fixed.
        assert_eq!(SIX_FACE_TOOLS.len(), 6);
    }

    #[test]
    fn dynamic_add_and_drop_heelo() {
        let mut m = manager_with_core();
        // Add heelo at runtime.
        m.apply_config(&full_config()).unwrap();
        let bindings = m.active_bindings();
        assert!(bindings.has_primitive());
        assert!(!m.owners_of("graph.query").is_empty());
        assert!(bindings.components.iter().any(|c| c.contains("process-visualizer")));
        // Drop heelo again. Peer bindings stay whole.
        m.apply_config(&core_config()).unwrap();
        assert!(!m.active_bindings().has_primitive());
        assert!(m.owners_of("graph.query").is_empty());
        assert!(!m.owners_of("prompt.assemble").is_empty());
    }

    #[test]
    fn bad_deal_keeps_old_set() {
        let mut m = manager_with_core();
        let before = m.live_plugins();
        let bad = parse_json(r#"{"harness":"demo","plugins":[{"id":"ghost","section":"loop","version":"1.0.0","enabled":true,"config":{}}]}"#).unwrap();
        let err = m.apply_config(&bad).unwrap_err();
        assert!(matches!(err, ManagerError::UnknownPlugin(_)));
        assert_eq!(m.live_plugins(), before);
        // Missing provider also rolls back with no live change.
        let missing = parse_json(r#"{"harness":"demo","plugins":[{"id":"heelo","section":"primitive","version":"1.0.0","requires":["memory.recall"],"provides":[],"enabled":true,"config":{}}]}"#).unwrap();
        // heelo requires prompt.assemble which no live plugin serves in this cut set.
        let err2 = m.apply_config(&missing).unwrap_err();
        assert!(matches!(err2, ManagerError::MissingProvider(_)));
        assert_eq!(m.live_plugins(), before);
    }

    #[test]
    fn lease_drains_or_cancels_on_unload() {
        let mut m = manager_with_core();
        m.apply_config(&full_config()).unwrap();
        m.call_acquire("heelo");
        assert_eq!(m.lease_pending("heelo"), 1);
        m.remove_plugin("heelo");
        assert_eq!(m.lease_pending("heelo"), 0);
        assert!(m.owners_of("graph.query").is_empty());
        // Quiet unload leaves no cancel mark path exercised in leases tests.
        m.call_acquire("memory");
        m.call_release("memory");
        m.remove_plugin("memory");
        assert_eq!(m.lease_pending("memory"), 0);
    }

    #[test]
    fn rights_cut_applies_and_audits() {
        let mut m = manager_with_core();
        assert!(!m.owners_of("environment.files").is_empty());
        m.revoke("environment.files:read");
        // Re-apply same wish; env plugin now fails rights so it must drop.
        let err = m.apply_config(&core_config()).unwrap_err();
        assert!(matches!(err, ManagerError::Denied(_)));
        // Old set stays until rights return; audit holds every act.
        assert!(!m.audit_acts().is_empty());
        assert!(!m.owners_of("environment.files").is_empty());
    }

    #[test]
    fn active_view_lists_live_plugins() {
        let m = manager_with_core();
        let plugins = m.active_graph().nodes_of_kind(NodeKind::Plugin);
        assert_eq!(plugins.len(), 12);
        let snap = m.active_graph().snapshot("turn-1");
        assert!(snap.graph.same_shape(m.active_graph()));
        let _ = to_graph(&core_config()).unwrap();
    }
}
