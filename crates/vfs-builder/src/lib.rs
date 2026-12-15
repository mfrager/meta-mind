//! `vfs-builder` — Phase 4 typed builders (design §4.4).
//!
//! Builders make RDF and check it. `compose` freezes the set.
//! Frozen definitions never change. New versions make new sets.

#![forbid(unsafe_code)]

use thiserror::Error;
use vfs_graph::{GraphError, Quad, VfsGraph, parse_jsonld, parse_turtle, to_jsonld, to_turtle};
use vfs_types::{AccessPolicy, DefSet, Entry, Layer, MetadataRule, Node, NodeId, NodeKind, NodeType, Provider, Template};

#[derive(Debug, Error)]
pub enum BuildError {
    #[error("schema: {0}")]
    Schema(#[from] vfs_schema::SchemaError),
    #[error("graph: {0}")]
    Graph(#[from] GraphError),
    #[error("empty filesystem")]
    Empty,
    #[error("unknown node: {0}")]
    UnknownNode(String),
}

const GDEF: &str = "urn:vfs:definitions";

/// Start one filesystem build. Makes the root dir.
#[must_use]
pub fn filesystem(id: &str) -> Builder {
    Builder::new(id)
}

/// One growing definition. All 14 plan calls live here.
pub struct Builder {
    fs_id: String,
    version: String,
    counter: usize,
    nodes: Vec<Node>,
    entries: Vec<Entry>,
    node_types: Vec<NodeType>,
    providers: Vec<Provider>,
    templates: Vec<Template>,
    layers: Vec<Layer>,
    metadata: Vec<MetadataRule>,
    policies: Vec<AccessPolicy>,
    mounts: Vec<(String, String)>,
    write_paths: Vec<NodeId>,
    list_paths: Vec<NodeId>,
}

impl Builder {
    fn new(id: &str) -> Self {
        let root = Node {
            id: NodeId(format!("urn:vfs:node:{id}:root")),
            kind: NodeKind::Directory { dynamic: false },
            name: "/".into(),
            readable: true,
            visible: true,
            version: "1".into(),
        };
        Self {
            fs_id: id.into(),
            version: "1.0.0".into(),
            counter: 0,
            nodes: vec![root],
            entries: vec![],
            node_types: vec![],
            providers: vec![],
            templates: vec![],
            layers: vec![],
            metadata: vec![],
            policies: vec![],
            mounts: vec![],
            write_paths: vec![],
            list_paths: vec![],
        }
    }

    fn next_id(&mut self, name: &str) -> NodeId {
        self.counter += 1;
        let slug: String = name.chars().filter(|c| c.is_alphanumeric() || *c == '.' || *c == '-').collect();
        NodeId(format!("urn:vfs:node:{}:{}-{}", self.fs_id, slug, self.counter))
    }

    fn find(&self, id: &NodeId) -> bool {
        self.nodes.iter().any(|n| &n.id == id)
    }

    /// Root node id. All trees hang under it.
    #[must_use]
    pub fn root(&self) -> NodeId {
        self.nodes[0].id.clone()
    }

    /// Add a directory under `parent`. Returns its id.
    pub fn directory(&mut self, parent: &NodeId, name: &str, dynamic: bool) -> Result<NodeId, BuildError> {
        if !self.find(parent) {
            return Err(BuildError::UnknownNode(parent.0.clone()));
        }
        let id = self.next_id(name);
        self.nodes.push(Node {
            id: id.clone(),
            kind: NodeKind::Directory { dynamic },
            name: name.into(),
            readable: true,
            visible: true,
            version: self.version.clone(),
        });
        let eid = format!("e{}", self.counter);
        self.entries.push(Entry { id: eid, parent: parent.clone(), name: name.into(), target: id.clone(), layer: None });
        Ok(id)
    }

    /// Add a file under `parent`. Returns its id.
    pub fn file(&mut self, parent: &NodeId, name: &str, media_type: &str, writable: bool) -> Result<NodeId, BuildError> {
        if !self.find(parent) {
            return Err(BuildError::UnknownNode(parent.0.clone()));
        }
        let id = self.next_id(name);
        self.nodes.push(Node {
            id: id.clone(),
            kind: NodeKind::File { writable, media_type: media_type.into() },
            name: name.into(),
            readable: true,
            visible: true,
            version: self.version.clone(),
        });
        let eid = format!("e{}", self.counter);
        self.entries.push(Entry { id: eid, parent: parent.clone(), name: name.into(), target: id.clone(), layer: None });
        Ok(id)
    }

    /// Name one node type.
    pub fn node_type(&mut self, id: &str, label: &str) {
        self.node_types.push(NodeType { id: id.into(), label: label.into() });
    }

    /// Bind one backend provider.
    pub fn provider(&mut self, id: &str, kind: &str) {
        self.providers.push(Provider { id: id.into(), kind: kind.into() });
    }

    /// Name one reusable subtree template.
    pub fn template(&mut self, id: &str, version: &str) {
        self.templates.push(Template { id: id.into(), version: version.into() });
    }

    /// Give a dynamic dir its list path. Needed before compose.
    pub fn enumerate(&mut self, dir: &NodeId, _source: &str) {
        if !self.list_paths.contains(dir) {
            self.list_paths.push(dir.clone());
        }
    }

    /// Give a node its read or write path. Writable files need one.
    pub fn generate(&mut self, node: &NodeId, _op: &str) {
        if !self.write_paths.contains(node) {
            self.write_paths.push(node.clone());
        }
    }

    /// Attach one mount slot at `path` with content from `target`.
    pub fn mount(&mut self, path: &str, target: &str) -> NodeId {
        let id = self.next_id(path);
        let root = self.root();
        self.nodes.push(Node {
            id: id.clone(),
            kind: NodeKind::Mount { target: target.into() },
            name: path.into(),
            readable: true,
            visible: true,
            version: self.version.clone(),
        });
        let eid = format!("e{}", self.counter);
        self.entries.push(Entry { id: eid, parent: root, name: path.into(), target: id.clone(), layer: None });
        self.mounts.push((path.into(), target.into()));
        id
    }

    /// Add one content layer binding with priority.
    pub fn layer(&mut self, id: &str, version: &str, priority: i32) {
        self.layers.push(Layer { id: id.into(), version: version.into(), priority });
    }

    /// Set the metadata view rule for one node.
    pub fn metadata(&mut self, node: &NodeId, recursive: bool) {
        self.metadata.push(MetadataRule { node: node.clone(), recursive });
    }

    /// Set the access rule for one node.
    pub fn policy(&mut self, node: &NodeId, allow_read: bool, allow_write: bool) {
        self.policies.push(AccessPolicy { node: node.clone(), allow_read, allow_write });
    }

    /// Grow one instance of a template. Pure read, keeps builder open.
    #[must_use]
    pub fn instantiate(&self, template: &str, instance: &str) -> Instance {
        Instance {
            id: instance.into(),
            template: template.into(),
            definition_version: self.version.clone(),
            graph: vfs_ontology::instance_graph(instance),
        }
    }

    /// Freeze the set. Checks SHACL rules, then makes RDF.
    pub fn compose(self) -> Result<Definition, BuildError> {
        if self.nodes.is_empty() {
            return Err(BuildError::Empty);
        }
        let defs = DefSet {
            nodes: self.nodes.clone(),
            entries: self.entries.clone(),
            write_paths: self.write_paths.clone(),
            list_paths: self.list_paths.clone(),
        };
        vfs_schema::check(&defs)?;
        let graph = defs_to_quads(&defs);
        Ok(Definition {
            id: self.fs_id,
            version: self.version,
            defs,
            graph,
            node_types: self.node_types,
            providers: self.providers,
            templates: self.templates,
            layers: self.layers,
        })
    }
}

/// One frozen definition. Fields stay private. No edits after compose.
#[derive(Debug, Clone)]
pub struct Definition {
    id: String,
    version: String,
    defs: DefSet,
    graph: VfsGraph,
    node_types: Vec<NodeType>,
    providers: Vec<Provider>,
    templates: Vec<Template>,
    layers: Vec<Layer>,
}

impl Definition {
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    #[must_use]
    pub fn version(&self) -> &str {
        &self.version
    }

    #[must_use]
    pub fn node_ids(&self) -> Vec<String> {
        self.defs.nodes.iter().map(|n| n.id.0.clone()).collect()
    }

    #[must_use]
    pub fn nodes(&self) -> &[Node] {
        &self.defs.nodes
    }

    #[must_use]
    pub fn entries(&self) -> &[Entry] {
        &self.defs.entries
    }

    #[must_use]
    pub fn node_count(&self) -> usize {
        self.defs.nodes.len()
    }

    #[must_use]
    pub fn entry_count(&self) -> usize {
        self.defs.entries.len()
    }

    #[must_use]
    pub fn graph(&self) -> &VfsGraph {
        &self.graph
    }

    #[must_use]
    pub fn node_types(&self) -> &[NodeType] {
        &self.node_types
    }

    #[must_use]
    pub fn providers(&self) -> &[Provider] {
        &self.providers
    }

    #[must_use]
    pub fn templates(&self) -> &[Template] {
        &self.templates
    }

    #[must_use]
    pub fn layers(&self) -> &[Layer] {
        &self.layers
    }

    /// Turtle form for humans. Keeps every id.
    #[must_use]
    pub fn to_turtle(&self) -> String {
        to_turtle(&self.graph)
    }

    /// JSON-LD form for trade. Keeps every id.
    pub fn to_jsonld(&self) -> Result<String, BuildError> {
        Ok(to_jsonld(&self.graph)?)
    }

    /// Read Turtle back into a frozen definition.
    pub fn import_turtle(id: &str, version: &str, s: &str) -> Result<Self, BuildError> {
        let graph = parse_turtle(s)?;
        Self::from_graph(id, version, graph)
    }

    /// Read JSON-LD back into a frozen definition.
    pub fn import_jsonld(id: &str, version: &str, s: &str) -> Result<Self, BuildError> {
        let graph = parse_jsonld(s)?;
        Self::from_graph(id, version, graph)
    }

    fn from_graph(id: &str, version: &str, graph: VfsGraph) -> Result<Self, BuildError> {
        let defs = quads_to_defs(&graph)?;
        vfs_schema::check(&defs)?;
        Ok(Self {
            id: id.into(),
            version: version.into(),
            defs,
            graph,
            node_types: vec![],
            providers: vec![],
            templates: vec![],
            layers: vec![],
        })
    }
}

/// One template grow. Points at its own instance graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instance {
    pub id: String,
    pub template: String,
    pub definition_version: String,
    pub graph: String,
}

fn defs_to_quads(defs: &DefSet) -> VfsGraph {
    let mut g = VfsGraph::new();
    for n in &defs.nodes {
        let s = n.id.0.as_str();
        let (class, extra) = match &n.kind {
            NodeKind::Directory { dynamic } => ("Directory", vec![("vfs:dynamic", if *dynamic { "true" } else { "false" })]),
            NodeKind::File { writable, media_type } => (
                "File",
                vec![
                    ("vfs:writable", if *writable { "true" } else { "false" }),
                    ("vfs:mediaType", media_type.as_str()),
                ],
            ),
            NodeKind::Mount { target } => ("Mount", vec![("vfs:targets", target.as_str())]),
            NodeKind::Link { target } => ("Link", vec![("vfs:targets", target.as_str())]),
            NodeKind::Alias { target } => ("Alias", vec![("vfs:targets", target.as_str())]),
        };
        g.insert(Quad::iri(GDEF, s, "rdf:type", &format!("vfs:{class}")));
        g.insert(Quad::literal(GDEF, s, "vfs:name", &n.name));
        g.insert(Quad::literal(GDEF, s, "vfs:version", &n.version));
        for (pred, val) in extra {
            if pred == "vfs:targets" {
                g.insert(Quad::iri(GDEF, s, pred, val));
            } else {
                g.insert(Quad::literal(GDEF, s, pred, val));
            }
        }
    }
    for e in &defs.entries {
        let es = format!("urn:vfs:entry:{}", e.id);
        g.insert(Quad::iri(GDEF, &e.parent.0, "vfs:hasEntry", &es));
        g.insert(Quad::iri(GDEF, &es, "vfs:targets", &e.target.0));
        g.insert(Quad::literal(GDEF, &es, "vfs:name", &e.name));
    }
    for w in &defs.write_paths {
        g.insert(Quad::literal(GDEF, &w.0, "vfs:hasWriteOperation", "write"));
    }
    for l in &defs.list_paths {
        g.insert(Quad::literal(GDEF, &l.0, "vfs:hasListOperation", "list"));
    }
    g
}

fn quads_to_defs(graph: &VfsGraph) -> Result<DefSet, BuildError> {
    use std::collections::BTreeMap;
    let mut names: BTreeMap<String, String> = BTreeMap::new();
    let mut versions: BTreeMap<String, String> = BTreeMap::new();
    let mut classes: BTreeMap<String, String> = BTreeMap::new();
    let mut dynamics: BTreeMap<String, bool> = BTreeMap::new();
    let mut writables: BTreeMap<String, bool> = BTreeMap::new();
    let mut media: BTreeMap<String, String> = BTreeMap::new();
    let mut targets: BTreeMap<String, String> = BTreeMap::new();
    let mut entry_of: BTreeMap<String, String> = BTreeMap::new();
    let mut write_paths: Vec<NodeId> = vec![];
    let mut list_paths: Vec<NodeId> = vec![];
    for q in graph.quads() {
        match q.predicate.as_str() {
            "rdf:type" => {
                classes.insert(q.subject.clone(), q.object.clone());
            }
            "vfs:name" if q.is_literal => {
                if q.subject.starts_with("urn:vfs:entry:") {
                    entry_of.insert(q.subject.clone(), q.object.clone());
                } else {
                    names.insert(q.subject.clone(), q.object.clone());
                }
            }
            "vfs:version" if q.is_literal => {
                versions.insert(q.subject.clone(), q.object.clone());
            }
            "vfs:dynamic" if q.is_literal => {
                dynamics.insert(q.subject.clone(), q.object == "true");
            }
            "vfs:writable" if q.is_literal => {
                writables.insert(q.subject.clone(), q.object == "true");
            }
            "vfs:mediaType" if q.is_literal => {
                media.insert(q.subject.clone(), q.object.clone());
            }
            "vfs:targets" if !q.is_literal => {
                targets.insert(q.subject.clone(), q.object.clone());
            }
            "vfs:hasEntry" if !q.is_literal => {
                // Parent link resolves after the entry name and target parse.
            }
            "vfs:hasWriteOperation" => write_paths.push(NodeId(q.subject.clone())),
            "vfs:hasListOperation" => list_paths.push(NodeId(q.subject.clone())),
            _ => {}
        }
    }
    // Entries: entry subject holds name + target; parent holds hasEntry link.
    let mut parents: BTreeMap<String, String> = BTreeMap::new();
    let mut entry_names: BTreeMap<String, String> = BTreeMap::new();
    let mut entry_targets: BTreeMap<String, String> = BTreeMap::new();
    for q in graph.quads() {
        if q.predicate == "vfs:hasEntry" && !q.is_literal {
            let eid = q.object.strip_prefix("urn:vfs:entry:").unwrap_or(&q.object).to_string();
            parents.insert(eid, q.subject.clone());
        }
        if q.subject.starts_with("urn:vfs:entry:") {
            let eid = q.subject.strip_prefix("urn:vfs:entry:").unwrap_or(&q.subject).to_string();
            if q.predicate == "vfs:name" && q.is_literal {
                entry_names.insert(eid.clone(), q.object.clone());
            }
            if q.predicate == "vfs:targets" && !q.is_literal {
                entry_targets.insert(eid, q.object.clone());
            }
        }
    }
    let _ = entry_of;
    let mut nodes = vec![];
    for (subj, class) in &classes {
        if subj.starts_with("urn:vfs:entry:") {
            continue;
        }
        let kind = match class.as_str() {
            "vfs:Directory" => NodeKind::Directory { dynamic: dynamics.get(subj).copied().unwrap_or(false) },
            "vfs:File" => NodeKind::File {
                writable: writables.get(subj).copied().unwrap_or(false),
                media_type: media.get(subj).cloned().unwrap_or_else(|| "application/octet-stream".into()),
            },
            "vfs:Mount" => NodeKind::Mount { target: targets.get(subj).cloned().unwrap_or_default() },
            "vfs:Link" => NodeKind::Link { target: targets.get(subj).cloned().unwrap_or_default() },
            "vfs:Alias" => NodeKind::Alias { target: targets.get(subj).cloned().unwrap_or_default() },
            _ => continue,
        };
        nodes.push(Node {
            id: NodeId(subj.clone()),
            kind,
            name: names.get(subj).cloned().unwrap_or_default(),
            readable: true,
            visible: true,
            version: versions.get(subj).cloned().unwrap_or_else(|| "1".into()),
        });
    }
    nodes.sort_by(|a, b| a.id.0.cmp(&b.id.0));
    let mut entries = vec![];
    for (eid, parent) in &parents {
        entries.push(Entry {
            id: eid.clone(),
            parent: NodeId(parent.clone()),
            name: entry_names.get(eid).cloned().unwrap_or_default(),
            target: NodeId(entry_targets.get(eid).cloned().unwrap_or_default()),
            layer: None,
        });
    }
    entries.sort_by(|a, b| a.id.cmp(&b.id));
    write_paths.sort_by(|a, b| a.0.cmp(&b.0));
    write_paths.dedup_by(|a, b| a.0 == b.0);
    list_paths.sort_by(|a, b| a.0.cmp(&b.0));
    list_paths.dedup_by(|a, b| a.0 == b.0);
    Ok(DefSet { nodes, entries, write_paths, list_paths })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn small_tree() -> Definition {
        let mut b = filesystem("demo");
        let root = b.root();
        let agent = b.directory(&root, "agent", false).unwrap();
        b.file(&agent, "identity.json", "application/json", false).unwrap();
        let live = b.directory(&root, "processes", true).unwrap();
        b.enumerate(&live, "process-source");
        let cfg = b.file(&root, "config.json", "application/json", true).unwrap();
        b.generate(&cfg, "write");
        b.node_type("doc", "Document");
        b.provider("mem", "memory");
        b.template("agent-env", "1.0.0");
        b.layer("base", "1.0.0", 10);
        b.metadata(&agent, true);
        b.policy(&cfg, true, true);
        b.mount("workspace", "layer:base");
        let _ = b.instantiate("agent-env", "agent-1");
        b.compose().unwrap()
    }

    #[test]
    fn build_small_tree_from_builders() {
        let d = small_tree();
        assert!(d.node_count() >= 6);
        assert!(d.entry_count() >= 5);
        assert!(d.node_ids().iter().all(|id| id.starts_with("urn:vfs:node:demo:")));
    }

    #[test]
    fn export_import_keeps_ids() {
        let d = small_tree();
        let ids: Vec<String> = {
            let mut v = d.node_ids();
            v.sort();
            v
        };
        let turtle = d.to_turtle();
        let back = Definition::import_turtle("demo", "1.0.0", &turtle).unwrap();
        let mut back_ids = back.node_ids();
        back_ids.sort();
        assert_eq!(ids, back_ids);
        let json = d.to_jsonld().unwrap();
        let back2 = Definition::import_jsonld("demo", "1.0.0", &json).unwrap();
        let mut back2_ids = back2.node_ids();
        back2_ids.sort();
        assert_eq!(ids, back2_ids);
    }

    #[test]
    fn bad_defs_fail_closed_rules() {
        // Writable file with no write path.
        let mut b = filesystem("bad1");
        let root = b.root();
        b.file(&root, "w.md", "text/plain", true).unwrap();
        assert!(b.compose().is_err());
        // Dynamic dir with no list path.
        let mut b = filesystem("bad2");
        let root = b.root();
        b.directory(&root, "live", true).unwrap();
        assert!(b.compose().is_err());
        // Same name twice in one dir.
        let mut b = filesystem("bad3");
        let root = b.root();
        b.file(&root, "same.md", "text/plain", false).unwrap();
        b.file(&root, "same.md", "text/plain", false).unwrap();
        assert!(b.compose().is_err());
    }

    #[test]
    fn frozen_definition_keeps_version() {
        let d = small_tree();
        assert_eq!(d.version(), "1.0.0");
        let inst = Instance {
            id: "a1".into(),
            template: "agent-env".into(),
            definition_version: d.version().into(),
            graph: vfs_ontology::instance_graph("a1"),
        };
        assert_eq!(inst.graph, "urn:vfs:instance:a1");
    }
}
