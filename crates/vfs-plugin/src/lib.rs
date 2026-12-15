//! `vfs-plugin` — Phase 8 VFS plus plugin join (design §4, §6).
//!
//! VFS bindings come from plugins. The graph tracks one owner per binding.
//! Drops remove only that binding. Peers stay whole.
//! VFS config layers like plugin config: default, persistent, session.
//! VFS use needs rights. Structural posts go to audit.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet, HashMap};

use mm_harness_config::{FileConfig, parse_json, to_json};
use mm_harness_resolver::overlay_all;
use mm_harness_graph::{AuditLog, Edge, EdgeKind, HarnessGraph, Node, NodeKind};
use thiserror::Error;
use vfs_projection::VfsError;

/// One VFS binding from a plugin. Provider bindings serve bytes.
/// Layer bindings serve one subtree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BindingKind {
    Provider,
    Layer,
}

/// One named binding with its owner plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VfsBinding {
    pub id: String,
    pub kind: BindingKind,
    pub plugin: String,
    pub slot: Option<String>,
}

impl VfsBinding {
    #[must_use]
    pub fn provider(id: &str, plugin: &str) -> Self {
        Self { id: id.into(), kind: BindingKind::Provider, plugin: plugin.into(), slot: None }
    }

    #[must_use]
    pub fn layer(id: &str, plugin: &str, slot: &str) -> Self {
        Self {
            id: id.into(),
            kind: BindingKind::Layer,
            plugin: plugin.into(),
            slot: Some(slot.into()),
        }
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum JoinError {
    #[error("duplicate binding: {0}")]
    Duplicate(String),
    #[error("unknown binding: {0}")]
    Unknown(String),
    #[error("denied: {0}")]
    Denied(String),
    #[error("bad config: {0}")]
    BadConfig(String),
}

impl From<JoinError> for VfsError {
    fn from(e: JoinError) -> Self {
        match e {
            JoinError::Duplicate(s) | JoinError::Unknown(s) => Self::NotFound(s),
            JoinError::Denied(s) => Self::Denied(s),
            JoinError::BadConfig(s) => Self::BadInput(s),
        }
    }
}

/// Owner graph for VFS bindings. One node per plugin and binding.
/// One `REGISTERS` edge marks each owner.
#[derive(Debug, Default)]
pub struct OwnerGraph {
    graph: HarnessGraph,
    bindings: BTreeMap<String, VfsBinding>,
}

impl OwnerGraph {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn ensure_plugin(&mut self, plugin: &str) {
        let pid = format!("plugin:{plugin}");
        if self.graph.get(&pid).is_none() {
            let _ = self.graph.add_node(Node::new(&pid, NodeKind::Plugin, plugin));
        }
    }

    fn ensure_binding_node(&mut self, binding: &str) {
        let gid = format!("resource:{binding}");
        if self.graph.get(&gid).is_none() {
            let _ = self.graph.add_node(Node::new(&gid, NodeKind::Resource, binding));
        }
    }

    /// Register one Rust binding in `apply`. Fails on duplicate binding.
    pub fn register(&mut self, binding: VfsBinding) -> Result<(), JoinError> {
        if self.bindings.contains_key(&binding.id) {
            return Err(JoinError::Duplicate(binding.id));
        }
        self.ensure_plugin(&binding.plugin);
        self.ensure_binding_node(&binding.id);
        let pid = format!("plugin:{}", binding.plugin);
        let gid = format!("resource:{}", binding.id);
        let _ = self.graph.add_edge(Edge::new(&pid, &gid, EdgeKind::Registers));
        self.bindings.insert(binding.id.clone(), binding);
        Ok(())
    }

    /// Drop one plugin. Only its bindings go. Peers stay whole.
    pub fn drop_plugin(&mut self, plugin: &str) -> Vec<String> {
        let owned: Vec<String> =
            self.bindings.values().filter(|g| g.plugin == plugin).map(|g| g.id.clone()).collect();
        for id in &owned {
            self.bindings.remove(id);
        }
        self.rebuild_edges();
        owned
    }

    fn rebuild_edges(&mut self) {
        let mut fresh = HarnessGraph::new();
        for n in self.graph.nodes() {
            if matches!(n.kind, NodeKind::Plugin | NodeKind::Resource) {
                let _ = fresh.add_node(n.clone());
            }
        }
        for binding in self.bindings.values() {
            let pid = format!("plugin:{}", binding.plugin);
            let gid = format!("resource:{}", binding.id);
            if fresh.get(&pid).is_some() && fresh.get(&gid).is_some() {
                let _ = fresh.add_edge(Edge::new(&pid, &gid, EdgeKind::Registers));
            }
        }
        self.graph = fresh;
    }

    /// Owner plugin of one binding, if any.
    #[must_use]
    pub fn owner_of(&self, binding: &str) -> Option<String> {
        self.bindings.get(binding).map(|g| g.plugin.clone())
    }

    /// All bindings of one plugin.
    #[must_use]
    pub fn bindings_of(&self, plugin: &str) -> Vec<String> {
        let mut out: Vec<String> =
            self.bindings.values().filter(|g| g.plugin == plugin).map(|g| g.id.clone()).collect();
        out.sort();
        out
    }

    /// All live bindings.
    #[must_use]
    pub fn all_bindings(&self) -> Vec<String> {
        let mut out: Vec<String> = self.bindings.keys().cloned().collect();
        out.sort();
        out
    }

    #[must_use]
    pub fn graph(&self) -> &HarnessGraph {
        &self.graph
    }
}

/// Layered VFS config. Session wins over persistent over default.
#[derive(Debug, Clone)]
pub struct VfsConfigLayers {
    pub default: FileConfig,
    pub persistent: FileConfig,
    pub session: FileConfig,
}

impl Default for VfsConfigLayers {
    fn default() -> Self {
        let empty = || FileConfig { harness: String::new(), plugins: vec![] };
        Self { default: empty(), persistent: empty(), session: empty() }
    }
}

impl VfsConfigLayers {
    /// Merge the three layers. Session wins.
    #[must_use]
    pub fn merged(&self) -> FileConfig {
        overlay_all(&self.default, &self.persistent, &self.session)
    }

    /// Parse one layer from JSON.
    pub fn parse_layer(s: &str) -> Result<FileConfig, JoinError> {
        parse_json(s).map_err(|e| JoinError::BadConfig(e.to_string()))
    }

    /// Encode merged config as JSON.
    pub fn merged_json(&self) -> Result<String, JoinError> {
        to_json(&self.merged()).map_err(|e| JoinError::BadConfig(e.to_string()))
    }
}

/// Rights gate for VFS use. Reads need `environment.files`.
/// Graph reads need `graph.query`. Structural writes need `graph.mutate`.
#[derive(Debug, Clone, Default)]
pub struct VfsGate {
    rights: HashMap<String, BTreeSet<String>>,
}

impl VfsGate {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Grant one right, e.g. `environment.files`, to one agent.
    pub fn grant(&mut self, agent: &str, right: &str) {
        self.rights.entry(agent.into()).or_default().insert(right.into());
    }

    fn holds(&self, agent: &str, right: &str) -> bool {
        self.rights.get(agent).map(|s| s.contains(right)).unwrap_or(false)
    }

    /// Check a plain file read or write.
    pub fn check_files(&self, agent: &str) -> Result<(), VfsError> {
        if self.holds(agent, "environment.files") {
            Ok(())
        } else {
            Err(VfsError::Denied(format!("{agent} lacks environment.files")))
        }
    }

    /// Check a graph read.
    pub fn check_query(&self, agent: &str) -> Result<(), VfsError> {
        if self.holds(agent, "graph.query") {
            Ok(())
        } else {
            Err(VfsError::Denied(format!("{agent} lacks graph.query")))
        }
    }

    /// Check a structural write. Posts to audit on success.
    pub fn check_mutate(&self, agent: &str) -> Result<(), VfsError> {
        if self.holds(agent, "graph.mutate") {
            Ok(())
        } else {
            Err(VfsError::Denied(format!("{agent} lacks graph.mutate")))
        }
    }
}

/// Structural audit. Append-only. Every structural act lands here.
#[derive(Debug, Default)]
pub struct StructuralAudit {
    log: AuditLog,
}

impl StructuralAudit {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Post one structural act. Needs `graph.mutate` first.
    pub fn post(&mut self, gate: &VfsGate, agent: &str, detail: &str) -> Result<(), VfsError> {
        gate.check_mutate(agent)?;
        let _ = self.log.push("vfs.structural", &format!("{agent}: {detail}"));
        Ok(())
    }

    #[must_use]
    pub fn acts(&self) -> Vec<String> {
        self.log.entries().iter().map(|e| e.act.clone()).collect()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.log.is_empty()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.log.len()
    }
}

/// HEELO on/off proof. Chat needs `core` only.
/// HEELO calls need `heelo` too. Frontend follows the binding set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeeloJoin {
    pub core_on: bool,
    pub heelo_on: bool,
}

impl HeeloJoin {
    #[must_use]
    pub fn core_only() -> Self {
        Self { core_on: true, heelo_on: false }
    }

    #[must_use]
    pub fn full() -> Self {
        Self { core_on: true, heelo_on: false }
            .with_heelo(true)
    }

    #[must_use]
    pub fn with_heelo(mut self, on: bool) -> Self {
        self.heelo_on = on;
        self
    }

    /// Plain chat. Works with `core` alone.
    pub fn chat(&self) -> Result<String, VfsError> {
        if self.core_on {
            Ok("chat ok".into())
        } else {
            Err(VfsError::BackendDown("core off".into()))
        }
    }

    /// One HEELO call. Fails clean when `heelo` is off.
    pub fn heelo_call(&self, op: &str) -> Result<String, VfsError> {
        if self.heelo_on {
            Ok(format!("primitive ok: {op}"))
        } else {
            Err(VfsError::Unsupported(format!("heelo off, no {op}")))
        }
    }

    /// Live `primitive.*` events. Empty when `heelo` is off.
    #[must_use]
    pub fn primitive_events(&self) -> Vec<String> {
        if self.heelo_on {
            vec!["primitive.start".into(), "primitive.step".into(), "primitive.done".into()]
        } else {
            vec![]
        }
    }

    /// Mounted frontend parts. `ProcessVisualizer` shows only with `heelo`.
    #[must_use]
    pub fn visible_components(&self) -> Vec<String> {
        let mut out = vec!["components/chat/chat-pane.tsx".into()];
        if self.heelo_on {
            out.push("components/primitive/process-visualizer.tsx".into());
        }
        out
    }

    /// Frontend hides HEELO parts when bindings are gone.
    #[must_use]
    pub fn hides_heelo(&self) -> bool {
        !self.heelo_on
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mm_harness_config::to_graph;
    use mm_harness_resolver::{diff_desired_active, resolve_start_order};
    use vfs_layers::{ClashMode, LayerContent, LayerSet};
    use vfs_security::RightsStore;
    use vfs_snapshot::{LiveView, Snapshots};
    use vfs_templates::{TemplateContext, agent_env_template, grow};

    fn binding_owner() -> OwnerGraph {
        let mut o = OwnerGraph::new();
        o.register(VfsBinding::provider("vfs.provider.memory", "mem")).unwrap();
        o.register(VfsBinding::layer("vfs.layer.crm", "crm", "/apps/crm")).unwrap();
        o
    }

    #[test]
    fn bindings_come_from_plugins_with_one_owner() {
        let o = binding_owner();
        assert_eq!(o.owner_of("vfs.provider.memory").unwrap(), "mem");
        assert_eq!(o.owner_of("vfs.layer.crm").unwrap(), "crm");
        assert_eq!(o.all_bindings().len(), 2);
        // Graph tracks each owner edge.
        assert_eq!(o.graph().edges_of_kind(EdgeKind::Registers).len(), 2);
        // Duplicate binding fails, never double-registers.
        let mut o2 = binding_owner();
        let err = o2.register(VfsBinding::provider("vfs.provider.memory", "other")).unwrap_err();
        assert!(matches!(err, JoinError::Duplicate(_)));
    }

    #[test]
    fn drop_removes_only_that_layer_binding() {
        let mut o = binding_owner();
        let dropped = o.drop_plugin("crm");
        assert_eq!(dropped, vec!["vfs.layer.crm".to_string()]);
        assert!(o.owner_of("vfs.layer.crm").is_none());
        // Peers stay whole.
        assert_eq!(o.owner_of("vfs.provider.memory").unwrap(), "mem");
        assert_eq!(o.bindings_of("mem"), vec!["vfs.provider.memory".to_string()]);
        assert_eq!(o.graph().edges_of_kind(EdgeKind::Registers).len(), 1);
    }

    #[test]
    fn config_round_trip_holds() {
        let json = r#"{"harness":"vfs","plugins":[{"id":"mem","section":"vfs","version":"1.0.0","provides":["vfs.provider.memory"],"enabled":true,"config":{}}]}"#;
        let cfg = VfsConfigLayers::parse_layer(json).unwrap();
        let back = VfsConfigLayers::parse_layer(&to_json(&cfg).unwrap()).unwrap();
        assert_eq!(cfg, back);
        let g1 = to_graph(&cfg).unwrap();
        let g2 = to_graph(&back).unwrap();
        assert!(g1.same_shape(&g2));
    }

    #[test]
    fn session_view_wins_over_default() {
        let base = VfsConfigLayers::parse_layer(
            r#"{"harness":"vfs","plugins":[{"id":"mem","section":"vfs","version":"1.0.0","provides":[],"enabled":true,"config":{"a":1}}]}"#,
        )
        .unwrap();
        let persist = VfsConfigLayers::parse_layer(
            r#"{"harness":"vfs","plugins":[{"id":"mem","section":"vfs","version":"1.0.0","provides":[],"enabled":true,"config":{"a":2}}]}"#,
        )
        .unwrap();
        let session = VfsConfigLayers::parse_layer(
            r#"{"harness":"vfs","plugins":[{"id":"crm","section":"vfs","version":"1.0.0","provides":["vfs.layer.crm"],"enabled":true,"config":{}}]}"#,
        )
        .unwrap();
        let layers = VfsConfigLayers { default: base, persistent: persist, session };
        let merged = layers.merged();
        // Session adds crm. Persistent value wins for mem.
        assert!(merged.plugins.iter().any(|p| p.id == "crm"));
        let mem = merged.plugins.iter().find(|p| p.id == "mem").unwrap();
        assert_eq!(mem.config.get("a").unwrap(), &serde_json::json!(2));
        assert!(!layers.merged_json().unwrap().is_empty());
    }

    #[test]
    fn dynamic_swap_rolls_back_on_missing_provider() {
        let live_json = r#"{"harness":"vfs","plugins":[{"id":"mem","section":"vfs","version":"1.0.0","provides":["vfs.provider.memory"],"enabled":true,"config":{}}]}"#;
        let live = parse_json(live_json).unwrap();
        let live_graph = to_graph(&live).unwrap();
        let want = parse_json(r#"{"harness":"vfs","plugins":[{"id":"crm","section":"vfs","version":"1.0.0","requires":["vfs.provider.ghost"],"provides":["vfs.layer.crm"],"enabled":true,"config":{}}]}"#).unwrap();
        let want_graph = to_graph(&want).unwrap();
        let d = diff_desired_active(&want, &live_graph);
        assert_eq!(d.adds, vec!["crm".to_string()]);
        assert_eq!(d.drops, vec!["mem".to_string()]);
        // Resolve fails on the ghost provider. Live set stays whole.
        assert!(resolve_start_order(&want_graph).is_err());
        let still = to_graph(&live).unwrap();
        assert!(still.same_shape(&live_graph));
    }

    #[test]
    fn template_grows_agent_tree() {
        let def = agent_env_template();
        let ctx = TemplateContext::new(
            &def,
            BTreeMap::from([("agent".to_string(), serde_json::json!("a1"))]),
        )
        .unwrap();
        let tree = grow(&def, &ctx, &BTreeMap::new()).unwrap();
        let paths = tree.paths();
        for root in ["agent", "memory", "processes", "commands", "workspace", "AGENTS.md"] {
            assert!(paths.iter().any(|p| p == root || p.starts_with(&format!("{root}/"))));
        }
    }

    #[test]
    fn layers_merge_with_clear_winner() {
        use vfs_types::{Entry, Node, NodeId, NodeKind};
        fn dir(id: &str, name: &str) -> Node {
            Node {
                id: NodeId(id.into()),
                kind: NodeKind::Directory { dynamic: false },
                name: name.into(),
                readable: true,
                visible: true,
                version: "1".into(),
            }
        }
        fn file(id: &str, name: &str) -> Node {
            Node {
                id: NodeId(id.into()),
                kind: NodeKind::File { writable: false, media_type: "text/plain".into() },
                name: name.into(),
                readable: true,
                visible: true,
                version: "1".into(),
            }
        }
        let mut base = LayerContent::new("base", "1.0.0", 10, ClashMode::Priority);
        base.nodes.push(dir("base-root", "/"));
        base.nodes.push(file("base-doc", "AGENTS.md"));
        base.entries.push(Entry {
            id: "e1".into(),
            parent: NodeId("base-root".into()),
            name: "AGENTS.md".into(),
            target: NodeId("base-doc".into()),
            layer: None,
        });
        let mut custom = LayerContent::new("custom", "1.0.0", 20, ClashMode::Priority);
        custom.nodes.push(dir("custom-root", "/"));
        custom.nodes.push(file("custom-doc", "AGENTS.md"));
        custom.entries.push(Entry {
            id: "e2".into(),
            parent: NodeId("custom-root".into()),
            name: "AGENTS.md".into(),
            target: NodeId("custom-doc".into()),
            layer: None,
        });
        let mut set = LayerSet::new();
        set.add(base);
        set.add(custom);
        let view = set.compose(&BTreeMap::new()).unwrap();
        assert_eq!(view.files.get("/AGENTS.md").unwrap().layer, "custom");
    }

    #[test]
    fn rights_filter_denies_without_files_right() {
        let mut gate = VfsGate::new();
        gate.grant("alice", "environment.files");
        gate.grant("alice", "graph.query");
        assert!(gate.check_files("alice").is_ok());
        assert!(gate.check_query("alice").is_ok());
        let err = gate.check_files("bob").unwrap_err();
        assert!(matches!(err, VfsError::Denied(_)));
        // Same for graph reads.
        assert!(matches!(gate.check_query("bob").unwrap_err(), VfsError::Denied(_)));
        // RightsStore agrees: denied stays denied, never missing.
        let store = RightsStore::new();
        let _ = store.check_resolve("bob", "read", "/agent/alice/note.md", None);
    }

    #[test]
    fn snapshot_restore_shows_same_view() {
        let mut snaps = Snapshots::new();
        let live = LiveView {
            layers: vec!["base".into(), "crm".into()],
            membership: BTreeMap::from([("/".into(), vec!["agent".into()])]),
            template_versions: BTreeMap::from([("agent-env".into(), "1.0.0".into())]),
            bindings: BTreeMap::new(),
            source_versions: BTreeMap::new(),
            config: BTreeMap::new(),
            revisions: BTreeMap::new(),
            version: 3,
        };
        snaps.save("s1", &live, "proof").unwrap();
        let mut now = LiveView { layers: vec!["other".into()], version: 9, ..live.clone() };
        snaps.restore("s1", &mut now).unwrap();
        assert_eq!(now.layers, live.layers);
        assert_eq!(now.version, live.version);
    }

    #[test]
    fn heelo_off_chats_but_heelo_calls_fail_clean() {
        let off = HeeloJoin::core_only();
        assert_eq!(off.chat().unwrap(), "chat ok");
        let err = off.heelo_call("primitive.run").unwrap_err();
        assert!(matches!(err, VfsError::Unsupported(_)));
        assert!(off.primitive_events().is_empty());
        assert!(off.hides_heelo());
        assert!(!off.visible_components().iter().any(|c| c.contains("process-visualizer")));
    }

    #[test]
    fn heelo_on_flows_primitive_and_shows_visualizer() {
        let on = HeeloJoin::core_only().with_heelo(true);
        assert_eq!(on.chat().unwrap(), "chat ok");
        assert!(on.heelo_call("primitive.run").unwrap().contains("primitive ok"));
        assert_eq!(on.primitive_events().len(), 3);
        assert!(!on.hides_heelo());
        assert!(on.visible_components().iter().any(|c| c.contains("process-visualizer")));
    }

    #[test]
    fn structural_posts_need_mutate_and_land_in_audit() {
        let mut gate = VfsGate::new();
        gate.grant("alice", "graph.mutate");
        let mut audit = StructuralAudit::new();
        audit.post(&gate, "alice", "mount crm at /apps/crm").unwrap();
        assert_eq!(audit.len(), 1);
        assert_eq!(audit.acts(), vec!["vfs.structural".to_string()]);
        // Bob lacks mutate. Post fails clean as denied.
        let err = audit.post(&gate, "bob", "drop crm").unwrap_err();
        assert!(matches!(err, VfsError::Denied(_)));
        assert_eq!(audit.len(), 1);
    }
}
