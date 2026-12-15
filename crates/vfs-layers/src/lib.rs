//! `vfs-layers` — Phase 6 layer bindings (design §4.9).
//!
//! A layer is a binding. A mount is a slot.
//! One layer can mount in many slots.
//! Dirs merge by default. Files always get one clear winner.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};

use thiserror::Error;
use vfs_types::{Entry, Node, NodeKind};

/// Clash modes from the plan. Left open for later `Coalesce`.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClashMode {
    Exclusive,
    Priority,
    Merge,
    Overlay,
    Fallback,
    Explicit,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum LayerError {
    #[error("file clash at {path}: {layers:?}")]
    Clash { path: String, layers: Vec<String> },
    #[error("unknown dep: {0}")]
    UnknownDep(String),
    #[error("explicit winner missing for {0}")]
    ExplicitMissing(String),
}

/// One mount slot. Points at a layer binding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MountSlot {
    pub slot: String,
    pub layer: String,
}

/// One layer binding: nodes, entries, mounts, deps, clash rule.
#[derive(Debug, Clone)]
pub struct LayerContent {
    pub id: String,
    pub version: String,
    pub priority: i32,
    pub nodes: Vec<Node>,
    pub entries: Vec<Entry>,
    pub mounts: Vec<MountSlot>,
    pub deps: Vec<String>,
    pub clash: ClashMode,
}

impl LayerContent {
    #[must_use]
    pub fn new(id: &str, version: &str, priority: i32, clash: ClashMode) -> Self {
        Self {
            id: id.into(),
            version: version.into(),
            priority,
            nodes: vec![],
            entries: vec![],
            mounts: vec![],
            deps: vec![],
            clash,
        }
    }
}

/// One clear file winner with its source layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileWin {
    pub layer: String,
    pub node: Node,
}

/// Merged view: dir path to child names, file path to winner.
#[derive(Debug, Clone, Default)]
pub struct ComposedView {
    pub dirs: BTreeMap<String, Vec<String>>,
    pub files: BTreeMap<String, FileWin>,
}

/// A set of bindings with priorities. Higher number wins.
#[derive(Debug, Default)]
pub struct LayerSet {
    layers: Vec<LayerContent>,
}

impl LayerSet {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(&mut self, layer: LayerContent) {
        self.layers.push(layer);
        self.layers.sort_by_key(|a| a.priority);
    }

    #[must_use]
    pub fn ids(&self) -> Vec<String> {
        self.layers.iter().map(|l| l.id.clone()).collect()
    }

    /// All mount slots. One layer may fill many slots.
    #[must_use]
    pub fn mounts(&self) -> Vec<MountSlot> {
        let mut out = vec![];
        for l in &self.layers {
            out.extend(l.mounts.iter().cloned());
        }
        out
    }

    /// Slots filled by one layer binding.
    #[must_use]
    pub fn slots_for(&self, layer: &str) -> Vec<String> {
        self.mounts().into_iter().filter(|m| m.layer == layer).map(|m| m.slot).collect()
    }

    /// Merge all layers. Dirs join. Files get one winner each.
    pub fn compose(&self, explicit: &BTreeMap<String, String>) -> Result<ComposedView, LayerError> {
        // Deps must exist before bindings mix.
        for l in &self.layers {
            for dep in &l.deps {
                if !self.layers.iter().any(|o| &o.id == dep) {
                    return Err(LayerError::UnknownDep(dep.clone()));
                }
            }
        }
        // Path of each node per layer.
        let mut dir_kids: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut file_claims: BTreeMap<String, Vec<(i32, String, ClashMode, Node)>> = BTreeMap::new();
        for layer in &self.layers {
            let paths = layer_paths(layer);
            for (id, path, is_dir) in &paths {
                if *is_dir {
                    dir_kids.entry(path.clone()).or_default();
                    let _ = id;
                }
            }
            // Children land under their dir path.
            for entry in &layer.entries {
                let parent = paths.iter().find(|(id, _, _)| id == &entry.parent.0).map(|(_, p, _)| p.clone()).unwrap_or_else(|| "/".into());
                let full = if parent == "/" { format!("/{name}", name = entry.name) } else { format!("{parent}/{name}", name = entry.name) };
                let target = layer.nodes.iter().find(|n| n.id == entry.target).cloned();
                let Some(node) = target else { continue };
                if matches!(node.kind, NodeKind::Directory { .. }) {
                    dir_kids.entry(full.clone()).or_default();
                    dir_kids.entry(parent.clone()).or_default().insert(entry.name.clone());
                } else {
                    dir_kids.entry(parent.clone()).or_default().insert(entry.name.clone());
                    file_claims.entry(full).or_default().push((layer.priority, layer.id.clone(), layer.clash, node));
                }
            }
            // Bare dirs with no entries still show.
            for (_, path, is_dir) in &paths {
                if *is_dir {
                    dir_kids.entry(path.clone()).or_default();
                }
            }
        }
        let mut view = ComposedView::default();
        for (dir, kids) in dir_kids {
            view.dirs.insert(dir, kids.into_iter().collect());
        }
        for (path, mut claims) in file_claims {
            claims.sort_by_key(|b| std::cmp::Reverse(b.0));
            if claims.len() > 1 {
                let mode = claims[0].2;
                match mode {
                    ClashMode::Exclusive => {
                        let layers = claims.iter().map(|c| c.1.clone()).collect();
                        return Err(LayerError::Clash { path, layers });
                    }
                    ClashMode::Explicit => {
                        let winner = explicit.get(&path).ok_or_else(|| LayerError::ExplicitMissing(path.clone()))?;
                        let (_, layer, _, node) =
                            claims.into_iter().find(|c| &c.1 == winner).ok_or_else(|| LayerError::ExplicitMissing(path.clone()))?;
                        view.files.insert(path, FileWin { layer, node });
                        continue;
                    }
                    ClashMode::Priority | ClashMode::Merge | ClashMode::Overlay | ClashMode::Fallback => {}
                }
            }
            let (_, layer, _, node) = claims.into_iter().next().expect("claim made");
            view.files.insert(path, FileWin { layer, node });
        }
        Ok(view)
    }
}

/// Path per node id in one layer. Root is `/`.
fn layer_paths(layer: &LayerContent) -> Vec<(String, String, bool)> {
    let by_id: BTreeMap<&str, &Node> = layer.nodes.iter().map(|n| (n.id.0.as_str(), n)).collect();
    let parent_of: BTreeMap<&str, &str> = layer
        .entries
        .iter()
        .map(|e| (e.target.0.as_str(), e.parent.0.as_str()))
        .collect();
    let mut out = vec![];
    for node in &layer.nodes {
        let is_dir = matches!(node.kind, NodeKind::Directory { .. });
        let mut parts: Vec<String> = vec![node.name.clone()];
        let mut cur = node.id.0.as_str();
        while let Some(parent) = parent_of.get(cur) {
            if let Some(pnode) = by_id.get(parent) {
                if pnode.name != "/" {
                    parts.push(pnode.name.clone());
                }
            }
            cur = parent;
        }
        parts.reverse();
        let path = if node.name == "/" { "/".to_string() } else { format!("/{}", parts.join("/")) };
        out.push((node.id.0.clone(), path, is_dir));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use vfs_types::{NodeId, NodeKind};

    fn dir(id: &str, name: &str) -> Node {
        Node { id: NodeId(id.into()), kind: NodeKind::Directory { dynamic: false }, name: name.into(), readable: true, visible: true, version: "1".into() }
    }

    fn file(id: &str, name: &str) -> Node {
        Node { id: NodeId(id.into()), kind: NodeKind::File { writable: false, media_type: "text/plain".into() }, name: name.into(), readable: true, visible: true, version: "1".into() }
    }

    fn entry(id: &str, parent: &str, name: &str, target: &str) -> Entry {
        Entry { id: id.into(), parent: NodeId(parent.into()), name: name.into(), target: NodeId(target.into()), layer: None }
    }

    fn layer(id: &str, priority: i32, clash: ClashMode, kids: Vec<&str>, with_doc: Option<&str>) -> LayerContent {
        let mut l = LayerContent::new(id, "1.0.0", priority, clash);
        l.nodes.push(dir(&format!("{id}-root"), "/"));
        l.nodes.push(dir(&format!("{id}-ws"), "workspace"));
        l.entries.push(entry(&format!("{id}-e-ws"), &format!("{id}-root"), "workspace", &format!("{id}-ws")));
        for kid in kids {
            let nid = format!("{id}-{kid}");
            l.nodes.push(file(&nid, kid));
            l.entries.push(entry(&format!("{nid}-e"), &format!("{id}-ws"), kid, &nid));
        }
        if let Some(body) = with_doc {
            let nid = format!("{id}-AGENTS.md");
            let mut n = file(&nid, "AGENTS.md");
            n.name = "AGENTS.md".into();
            let _ = body;
            l.nodes.push(n);
            l.entries.push(entry(&format!("{nid}-e"), &format!("{id}-root"), "AGENTS.md", &nid));
        }
        l
    }

    #[test]
    fn two_layers_merge_dirs_with_clear_winner() {
        let mut set = LayerSet::new();
        set.add(layer("base", 10, ClashMode::Priority, vec!["a.txt"], Some("base")));
        set.add(layer("custom", 20, ClashMode::Priority, vec!["b.txt"], Some("custom")));
        let view = set.compose(&BTreeMap::new()).unwrap();
        // Dirs join by default.
        assert_eq!(view.dirs.get("/workspace").unwrap(), &vec!["a.txt".to_string(), "b.txt".to_string()]);
        // Files never merge in silence. One winner stands.
        assert_eq!(view.files.get("/AGENTS.md").unwrap().layer, "custom");
    }

    #[test]
    fn exclusive_clash_fails_loud() {
        let mut set = LayerSet::new();
        set.add(layer("a", 10, ClashMode::Exclusive, vec![], Some("x")));
        set.add(layer("b", 20, ClashMode::Exclusive, vec![], Some("y")));
        let err = set.compose(&BTreeMap::new()).unwrap_err();
        assert!(matches!(err, LayerError::Clash { .. }));
    }

    #[test]
    fn one_layer_fills_many_slots() {
        let mut set = LayerSet::new();
        let mut l = LayerContent::new("crm", "1.0.0", 10, ClashMode::Priority);
        l.mounts.push(MountSlot { slot: "/apps/crm".into(), layer: "crm".into() });
        l.mounts.push(MountSlot { slot: "/shared/crm".into(), layer: "crm".into() });
        set.add(l);
        assert_eq!(set.slots_for("crm"), vec!["/apps/crm".to_string(), "/shared/crm".to_string()]);
    }

    #[test]
    fn missing_dep_fails() {
        let mut set = LayerSet::new();
        let mut l = LayerContent::new("x", "1.0.0", 10, ClashMode::Priority);
        l.deps.push("ghost".into());
        set.add(l);
        assert_eq!(set.compose(&BTreeMap::new()).unwrap_err(), LayerError::UnknownDep("ghost".into()));
    }
}
