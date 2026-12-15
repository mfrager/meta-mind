//! `vfs-types` — Phase 4 Rust VFS types (design §4.4).
//!
//! Plain data. Builders make it. Schema checks it.

#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};

/// Stable node id, e.g. `urn:vfs:node:abc123`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct NodeId(pub String);

/// What form one node takes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum NodeKind {
    Directory { dynamic: bool },
    File { writable: bool, media_type: String },
    Mount { target: String },
    Link { target: String },
    Alias { target: String },
}

/// One filesystem node. Identity is the id alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Node {
    pub id: NodeId,
    pub kind: NodeKind,
    pub name: String,
    pub readable: bool,
    pub visible: bool,
    pub version: String,
}

/// One directory member. Apart from the node it points to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    pub parent: NodeId,
    pub name: String,
    pub target: NodeId,
    pub layer: Option<String>,
}

/// One named node type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeType {
    pub id: String,
    pub label: String,
}

/// One backend binding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Provider {
    pub id: String,
    pub kind: String,
}

/// One reusable subtree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Template {
    pub id: String,
    pub version: String,
}

/// One content binding with priority.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layer {
    pub id: String,
    pub version: String,
    pub priority: i32,
}

/// Per-node metadata view rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetadataRule {
    pub node: NodeId,
    pub recursive: bool,
}

/// One access rule for a node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccessPolicy {
    pub node: NodeId,
    pub allow_read: bool,
    pub allow_write: bool,
}

/// Full frozen definition set. Built once, never changed.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DefSet {
    pub nodes: Vec<Node>,
    pub entries: Vec<Entry>,
    /// Nodes with a write path (writable files need one).
    pub write_paths: Vec<NodeId>,
    /// Nodes with a list path (dynamic dirs need one).
    pub list_paths: Vec<NodeId>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entry_stays_apart_from_node() {
        let node = Node {
            id: NodeId("urn:vfs:node:f1".into()),
            kind: NodeKind::File { writable: false, media_type: "text/plain".into() },
            name: "AGENTS.md".into(),
            readable: true,
            visible: true,
            version: "1".into(),
        };
        let entry = Entry {
            id: "e1".into(),
            parent: NodeId("urn:vfs:node:root".into()),
            name: "AGENTS.md".into(),
            target: node.id.clone(),
            layer: None,
        };
        assert_eq!(entry.target, node.id);
        assert_ne!(entry.name, entry.id);
    }
}
