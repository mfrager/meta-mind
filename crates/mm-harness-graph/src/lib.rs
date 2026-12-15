//! `mm-harness-graph` — Phase 2 desired-state model (plan §Phase 2).
//!
//! One typed graph holds the full harness wish.
//! Three views split use: config holds wish, active holds live set,
//! audit holds append-only acts. One agent turn pins one snapshot.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum GraphError {
    #[error("duplicate node: {0}")]
    DuplicateNode(String),
    #[error("unknown node: {0}")]
    UnknownNode(String),
    #[error("audit log cannot edit entry {0}")]
    AuditFrozen(u64),
}

/// All node forms named by the plan. Each form has one clear use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
pub enum NodeKind {
    Harness,
    Namespace,
    Section,
    Plugin,
    PluginInstance,
    Activation,
    Resource,
    Tool,
    Event,
    Permission,
    Dependency,
    Session,
    Policy,
}

impl fmt::Display for NodeKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Self::Harness => "Harness",
            Self::Namespace => "Namespace",
            Self::Section => "Section",
            Self::Plugin => "Plugin",
            Self::PluginInstance => "PluginInstance",
            Self::Activation => "Activation",
            Self::Resource => "Resource",
            Self::Tool => "Tool",
            Self::Event => "Event",
            Self::Permission => "Permission",
            Self::Dependency => "Dependency",
            Self::Session => "Session",
            Self::Policy => "Policy",
        };
        write!(f, "{s}")
    }
}

/// All edge forms named by the plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
pub enum EdgeKind {
    HasPlugin,
    Requires,
    Provides,
    Uses,
    Registers,
    SubscribesTo,
    HasPermission,
    Activates,
    BelongsTo,
}

impl fmt::Display for EdgeKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Self::HasPlugin => "HAS_PLUGIN",
            Self::Requires => "REQUIRES",
            Self::Provides => "PROVIDES",
            Self::Uses => "USES",
            Self::Registers => "REGISTERS",
            Self::SubscribesTo => "SUBSCRIBES_TO",
            Self::HasPermission => "HAS_PERMISSION",
            Self::Activates => "ACTIVATES",
            Self::BelongsTo => "BELONGS_TO",
        };
        write!(f, "{s}")
    }
}

/// One typed node. `id` is unique in one graph.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Node {
    pub id: String,
    pub kind: NodeKind,
    pub label: String,
}

impl Node {
    #[must_use]
    pub fn new(id: &str, kind: NodeKind, label: &str) -> Self {
        Self {
            id: id.into(),
            kind,
            label: label.into(),
        }
    }
}

/// One typed link between two nodes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, PartialOrd, Ord)]
pub struct Edge {
    pub from: String,
    pub to: String,
    pub kind: EdgeKind,
}

impl Edge {
    #[must_use]
    pub fn new(from: &str, to: &str, kind: EdgeKind) -> Self {
        Self {
            from: from.into(),
            to: to.into(),
            kind,
        }
    }
}

/// Typed graph with a revision. Revision grows on each edit.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HarnessGraph {
    nodes: BTreeMap<String, Node>,
    edges: BTreeSet<Edge>,
    revision: u64,
}

impl HarnessGraph {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Add one node. Fails on duplicate id.
    pub fn add_node(&mut self, node: Node) -> Result<(), GraphError> {
        if self.nodes.contains_key(&node.id) {
            return Err(GraphError::DuplicateNode(node.id));
        }
        self.nodes.insert(node.id.clone(), node);
        self.revision += 1;
        Ok(())
    }

    /// Add one edge. Both ends must exist.
    pub fn add_edge(&mut self, edge: Edge) -> Result<(), GraphError> {
        if !self.nodes.contains_key(&edge.from) {
            return Err(GraphError::UnknownNode(edge.from.clone()));
        }
        if !self.nodes.contains_key(&edge.to) {
            return Err(GraphError::UnknownNode(edge.to.clone()));
        }
        self.edges.insert(edge);
        self.revision += 1;
        Ok(())
    }

    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Node> {
        self.nodes.get(id)
    }

    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    #[must_use]
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    #[must_use]
    pub fn edge_count(&self) -> usize {
        self.edges.len()
    }

    /// All nodes of one kind, sorted by id.
    #[must_use]
    pub fn nodes_of_kind(&self, kind: NodeKind) -> Vec<&Node> {
        self.nodes.values().filter(|n| n.kind == kind).collect()
    }

    /// All edges of one kind, sorted.
    #[must_use]
    pub fn edges_of_kind(&self, kind: EdgeKind) -> Vec<&Edge> {
        self.edges.iter().filter(|e| e.kind == kind).collect()
    }

    /// Outgoing edges from `from`.
    #[must_use]
    pub fn outgoing(&self, from: &str) -> Vec<&Edge> {
        self.edges.iter().filter(|e| e.from == from).collect()
    }

    /// Freeze this state for one agent turn.
    #[must_use]
    pub fn snapshot(&self, id: &str) -> Snapshot {
        Snapshot {
            id: id.into(),
            revision: self.revision,
            graph: self.clone(),
        }
    }

    /// Same shape ignoring revision. Used to prove JSON and Turtle agree.
    #[must_use]
    pub fn same_shape(&self, other: &Self) -> bool {
        self.nodes == other.nodes && self.edges == other.edges
    }

    #[must_use]
    pub fn nodes(&self) -> Vec<&Node> {
        self.nodes.values().collect()
    }

    #[must_use]
    pub fn edges(&self) -> Vec<&Edge> {
        self.edges.iter().collect()
    }
}

/// One pinned graph state. One agent turn uses one snapshot.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub id: String,
    pub revision: u64,
    pub graph: HarnessGraph,
}

/// Desired state from config files.
#[derive(Debug, Clone, Default)]
pub struct ConfigView {
    pub graph: HarnessGraph,
}

/// Live state from the manager.
#[derive(Debug, Clone, Default)]
pub struct ActiveView {
    pub graph: HarnessGraph,
}

/// One audit act. Append-only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditEntry {
    pub seq: u64,
    pub act: String,
    pub detail: String,
}

/// Append-only audit view. Entries only grow, never edit or drop.
#[derive(Debug, Clone, Default)]
pub struct AuditLog {
    entries: Vec<AuditEntry>,
}

impl AuditLog {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Append one act. Sequence comes from log length.
    #[must_use]
    pub fn push(&mut self, act: &str, detail: &str) -> &AuditEntry {
        let seq = self.entries.len() as u64;
        self.entries.push(AuditEntry {
            seq,
            act: act.into(),
            detail: detail.into(),
        });
        self.entries.last().expect("just pushed")
    }

    #[must_use]
    pub fn entries(&self) -> &[AuditEntry] {
        &self.entries
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn small_graph() -> HarnessGraph {
        let mut g = HarnessGraph::new();
        g.add_node(Node::new("h:main", NodeKind::Harness, "main")).unwrap();
        g.add_node(Node::new("plugin:core", NodeKind::Plugin, "core")).unwrap();
        g.add_node(Node::new("res:tools.execute", NodeKind::Resource, "tools.execute")).unwrap();
        g.add_edge(Edge::new("h:main", "plugin:core", EdgeKind::HasPlugin)).unwrap();
        g.add_edge(Edge::new("plugin:core", "res:tools.execute", EdgeKind::Provides)).unwrap();
        g
    }

    #[test]
    fn views_split_wish_live_and_audit() {
        let g = small_graph();
        let config = ConfigView { graph: g.clone() };
        let active = ActiveView { graph: g.clone() };
        assert_eq!(config.graph.node_count(), 3);
        assert_eq!(active.graph.node_count(), 3);
        // One turn pins one snapshot.
        let snap = config.graph.snapshot("turn-1");
        assert_eq!(snap.revision, g.revision());
        assert!(snap.graph.same_shape(&active.graph));
    }

    #[test]
    fn audit_only_grows() {
        let mut log = AuditLog::new();
        log.push("plugin.start", "core");
        log.push("plugin.stop", "core");
        assert_eq!(log.len(), 2);
        assert_eq!(log.entries()[0].seq, 0);
        assert_eq!(log.entries()[1].seq, 1);
    }

    #[test]
    fn rejects_bad_links() {
        let mut g = HarnessGraph::new();
        g.add_node(Node::new("a", NodeKind::Plugin, "a")).unwrap();
        assert!(g.add_node(Node::new("a", NodeKind::Plugin, "a")).is_err());
        let err = g.add_edge(Edge::new("a", "missing", EdgeKind::Provides)).unwrap_err();
        assert_eq!(err, GraphError::UnknownNode("missing".into()));
    }
}
