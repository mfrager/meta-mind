//! `vfs-namespace` — Phase 5 path resolve (design §4.5).
//!
//! Resolve walks one part at a time. Each step is one targeted
//! lookup, never a full scan. Missing sources hide the path.
//! They never delete backend data.

#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};

use vfs_projection::{EffectiveIndex, VfsError};
use vfs_types::{Node, NodeId, NodeKind};

/// One dynamic dir binding: source plus template plus known keys.
#[derive(Debug, Clone)]
pub struct DynamicBinding {
    pub source: String,
    pub template: String,
    pub keys: Vec<String>,
    pub files: Vec<(String, String)>,
}

/// One resolved path: node plus the source that serves its bytes.
#[derive(Debug, Clone)]
pub struct Resolved {
    pub node: Node,
    pub source: String,
}

/// Stable child id from source id plus template id plus key.
/// Same inputs always give the same id.
#[must_use]
pub fn child_id(source: &str, template: &str, key: &str) -> NodeId {
    NodeId(format!("urn:vfs:node:dyn:{source}:{template}:{key}"))
}

/// Path walker over the static index plus dynamic bindings.
pub struct Resolver {
    index: EffectiveIndex,
    dynamics: HashMap<String, DynamicBinding>,
    synth: HashMap<String, (Node, String)>,
}

impl Resolver {
    #[must_use]
    pub fn new(index: EffectiveIndex) -> Self {
        Self { index, dynamics: HashMap::new(), synth: HashMap::new() }
    }

    /// Bind one dynamic dir to its source and template.
    pub fn add_dynamic(&mut self, dir: &NodeId, binding: DynamicBinding) {
        self.dynamics.insert(dir.0.clone(), binding);
    }

    #[must_use]
    pub fn index(&self) -> &EffectiveIndex {
        &self.index
    }

    #[must_use]
    pub fn index_mut(&mut self) -> &mut EffectiveIndex {
        &mut self.index
    }

    /// Resolve one path part by part. Each part is one lookup.
    pub fn resolve(&mut self, path: &str) -> Result<Resolved, VfsError> {
        let mut cur = self.index.root().to_string();
        if path == "/" || path.is_empty() {
            let node = self.index.node(&cur).ok_or_else(|| VfsError::NotFound("/".into()))?.clone();
            return Ok(Resolved { node, source: "static".into() });
        }
        for part in path.split('/').filter(|p| !p.is_empty()) {
            cur = self.step(&cur, part)?;
        }
        self.node_in(&cur)
    }

    fn step(&mut self, parent: &str, name: &str) -> Result<String, VfsError> {
        // Static entries win over dynamic ones.
        if let Some(entry) = self.index.lookup_child(parent, name) {
            return Ok(entry.target.0.clone());
        }
        // Dynamic record dir under a bound dir.
        if let Some(binding) = self.dynamics.get(parent).cloned() {
            if binding.keys.iter().any(|k| k == name) {
                let id = child_id(&binding.source, &binding.template, name);
                self.synth.entry(id.0.clone()).or_insert_with(|| {
                    let node = Node {
                        id: id.clone(),
                        kind: NodeKind::Directory { dynamic: false },
                        name: name.into(),
                        readable: true,
                        visible: true,
                        version: "1".into(),
                    };
                    (node, binding.source.clone())
                });
                return Ok(id.0);
            }
        }
        // Template file under a made record dir.
        if let Some((record_id, binding)) = self.record_binding(parent) {
            if binding.files.iter().any(|(n, _)| n == name) {
                let media = binding.files.iter().find(|(n, _)| n == name).map(|(_, m)| m.clone()).unwrap_or_default();
                let id = NodeId(format!("{record_id}/{name}"));
                self.synth.entry(id.0.clone()).or_insert_with(|| {
                    let node = Node {
                        id: id.clone(),
                        kind: NodeKind::File { writable: false, media_type: media },
                        name: name.into(),
                        readable: true,
                        visible: true,
                        version: "1".into(),
                    };
                    (node, binding.source.clone())
                });
                return Ok(id.0);
            }
        }
        // Missing source hides the path. No data loss.
        Err(VfsError::NotFound(format!("{parent}/{name}")))
    }

    fn record_binding(&self, node: &str) -> Option<(String, DynamicBinding)> {
        for (dir, binding) in &self.dynamics {
            for key in &binding.keys {
                let record = child_id(&binding.source, &binding.template, key);
                if record.0 == node {
                    return Some((node.into(), binding.clone()));
                }
            }
            let _ = dir;
        }
        None
    }

    fn node_in(&self, id: &str) -> Result<Resolved, VfsError> {
        if let Some((node, source)) = self.synth.get(id) {
            return Ok(Resolved { node: node.clone(), source: source.clone() });
        }
        let node = self.index.node(id).ok_or_else(|| VfsError::NotFound(id.into()))?.clone();
        Ok(Resolved { node, source: "static".into() })
    }

    /// Static child names plus dynamic keys. Used by list.
    #[must_use]
    pub fn child_names(&self, dir: &str) -> Vec<String> {
        let mut out: HashSet<String> = HashSet::new();
        for e in self.index.children_of(dir) {
            out.insert(e.name.clone());
        }
        if let Some(binding) = self.dynamics.get(dir) {
            for k in &binding.keys {
                out.insert(k.clone());
            }
        }
        // Record dirs show template files.
        for binding in self.dynamics.values() {
            for key in &binding.keys {
                if child_id(&binding.source, &binding.template, key).0 == dir {
                    for (name, _) in &binding.files {
                        out.insert(name.clone());
                    }
                }
            }
        }
        let mut names: Vec<String> = out.into_iter().collect();
        names.sort();
        names
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolver() -> Resolver {
        let mut b = vfs_builder::filesystem("demo");
        let root = b.root();
        let procs = b.directory(&root, "processes", true).unwrap();
        b.enumerate(&procs, "process-source");
        let active = b.directory(&procs, "active", true).unwrap();
        b.enumerate(&active, "process-source");
        let def = b.compose().unwrap();
        let mut r = Resolver::new(EffectiveIndex::build(&def));
        r.add_dynamic(
            &active,
            DynamicBinding {
                source: "process-source".into(),
                template: "process-tpl".into(),
                keys: vec!["1234".into(), "5678".into()],
                files: vec![("status.json".into(), "application/json".into())],
            },
        );
        r
    }

    #[test]
    fn deep_path_resolves_by_lookup() {
        let mut r = resolver();
        let hit = r.resolve("/processes/active/1234/status.json").unwrap();
        assert_eq!(hit.node.name, "status.json");
        assert_eq!(hit.source, "process-source");
        // Ids stay stable across resolves.
        let again = r.resolve("/processes/active/1234/status.json").unwrap();
        assert_eq!(hit.node.id, again.node.id);
    }

    #[test]
    fn missing_record_hides_path() {
        let mut r = resolver();
        let err = r.resolve("/processes/active/9999/status.json").unwrap_err();
        assert!(matches!(err, VfsError::NotFound(_)));
    }
}
