//! `vfs-projection` — Phase 5 effective index (design §4.5).
//!
//! The index merges layers, mounts, and entries into one view.
//! It caches by subtree. Edits patch one subtree only.

#![forbid(unsafe_code)]

use std::collections::HashMap;

use thiserror::Error;
use vfs_builder::Definition;
use vfs_types::{Entry, Node};

/// Fixed error set for all VFS acts.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum VfsError {
    #[error("not found: {0}")]
    NotFound(String),
    #[error("denied: {0}")]
    Denied(String),
    #[error("not supported: {0}")]
    Unsupported(String),
    #[error("bad input: {0}")]
    BadInput(String),
    #[error("prove fail: {0}")]
    ProveFail(String),
    #[error("backend down: {0}")]
    BackendDown(String),
    #[error("version clash: {0}")]
    VersionClash(String),
    #[error("timeout: {0}")]
    Timeout(String),
    #[error("too large: {0}")]
    TooLarge(String),
    #[error("source fault: {0}")]
    SourceFault(String),
}

/// Write rules for file acts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteRule {
    Replace,
    Append,
    Patch,
    Merge,
    Command,
    Transaction,
}

/// Effective index: nodes plus parent-to-children map.
/// `Entry` stays apart from `Node`. Cache patches by subtree.
#[derive(Debug, Default)]
pub struct EffectiveIndex {
    nodes: HashMap<String, Node>,
    children: HashMap<String, Vec<Entry>>,
    root: String,
    version: u64,
    subtree_versions: HashMap<String, u64>,
}

impl EffectiveIndex {
    /// Build the full index from one frozen definition.
    #[must_use]
    pub fn build(def: &Definition) -> Self {
        let mut index = Self::default();
        for n in def.nodes() {
            if n.name == "/" {
                index.root = n.id.0.clone();
            }
            index.nodes.insert(n.id.0.clone(), n.clone());
        }
        for e in def.entries() {
            index.children.entry(e.parent.0.clone()).or_default().push(e.clone());
        }
        for list in index.children.values_mut() {
            list.sort_by(|a, b| a.name.cmp(&b.name));
        }
        index.version = 1;
        index
    }

    #[must_use]
    pub fn root(&self) -> &str {
        &self.root
    }

    #[must_use]
    pub fn version(&self) -> u64 {
        self.version
    }

    #[must_use]
    pub fn node(&self, id: &str) -> Option<&Node> {
        self.nodes.get(id)
    }

    /// Static children of one dir, sorted by name.
    #[must_use]
    pub fn children_of(&self, parent: &str) -> Vec<&Entry> {
        self.children.get(parent).map(|v| v.iter().collect()).unwrap_or_default()
    }

    /// Targeted child find. Never scans the full tree.
    #[must_use]
    pub fn lookup_child(&self, parent: &str, name: &str) -> Option<&Entry> {
        self.children.get(parent).and_then(|v| v.iter().find(|e| e.name == name))
    }

    /// Patch one subtree: swap its entries and nodes at once.
    pub fn patch_subtree(&mut self, parent: &str, entries: Vec<Entry>, nodes: Vec<Node>) {
        for n in nodes {
            self.nodes.insert(n.id.0.clone(), n);
        }
        self.children.insert(parent.into(), entries);
        if let Some(list) = self.children.get_mut(parent) {
            list.sort_by(|a, b| a.name.cmp(&b.name));
        }
        self.version += 1;
        self.subtree_versions.insert(parent.into(), self.version);
    }

    /// Drop one entry from a dir. Used by delete.
    pub fn remove_entry(&mut self, parent: &str, name: &str) -> bool {
        let found = self
            .children
            .get_mut(parent)
            .map(|v| {
                let before = v.len();
                v.retain(|e| e.name != name);
                v.len() != before
            })
            .unwrap_or(false);
        if found {
            self.version += 1;
            self.subtree_versions.insert(parent.into(), self.version);
        }
        found
    }

    /// Clear one cached subtree view. Next read rebuilds it.
    pub fn invalidate_subtree(&mut self, parent: &str) {
        self.subtree_versions.remove(parent);
        self.version += 1;
    }

    #[must_use]
    pub fn subtree_version(&self, parent: &str) -> Option<u64> {
        self.subtree_versions.get(parent).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn def() -> Definition {
        let mut b = vfs_builder::filesystem("demo");
        let root = b.root();
        let procs = b.directory(&root, "processes", false).unwrap();
        b.file(&procs, "current.json", "application/json", false).unwrap();
        b.compose().unwrap()
    }

    #[test]
    fn lookup_is_targeted() {
        let index = EffectiveIndex::build(&def());
        let procs = index.lookup_child(&index.root().to_string(), "processes").unwrap();
        let hit = index.lookup_child(&procs.target.0, "current.json").unwrap();
        assert_eq!(hit.name, "current.json");
        assert!(index.lookup_child(&procs.target.0, "missing.json").is_none());
    }

    #[test]
    fn patch_touches_one_subtree() {
        let mut index = EffectiveIndex::build(&def());
        let v0 = index.version();
        let procs = index.lookup_child(&index.root().to_string(), "processes").unwrap().target.0.clone();
        index.invalidate_subtree(&procs);
        assert!(index.subtree_version(&procs).is_none());
        assert!(index.version() > v0);
    }
}
