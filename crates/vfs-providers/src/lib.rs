//! `vfs-providers` — Phase 5 and 6 backends (design §4.6).
//!
//! One trait for all backends. Eight backends serve now:
//! rooted files, memory, narrow RDF reads, plain app calls,
//! template docs, process state, command registry, aggregate join.

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::AtomicUsize;

use vfs_graph::VfsGraph;
use vfs_projection::{VfsError, WriteRule};
use vfs_types::{Node, NodeId, NodeKind};

/// Common backend contract. Defaults say `Unsupported`, never a wrong act.
pub trait Provider: Send + Sync {
    fn id(&self) -> &str;

    /// Targeted child find. Used by resolve, not by scan.
    fn lookup(&self, dir: &NodeId, name: &str) -> Result<Option<Node>, VfsError>;

    /// Full child list. Used by list only.
    fn list(&self, dir: &NodeId) -> Result<Vec<Node>, VfsError> {
        let _ = dir;
        Err(VfsError::Unsupported("list is narrow here".into()))
    }

    /// Read bytes. `range` is (offset, length) when set.
    fn read(&self, node: &NodeId, range: Option<(u64, u64)>) -> Result<Vec<u8>, VfsError>;

    /// Write bytes. Returns the new version mark.
    fn write(&self, node: &NodeId, data: &[u8], rule: WriteRule) -> Result<String, VfsError> {
        let _ = (node, data, rule);
        Err(VfsError::Unsupported("write is narrow here".into()))
    }

    /// Delete one node. Backends drop bytes only.
    fn remove(&self, node: &NodeId) -> Result<(), VfsError> {
        let _ = node;
        Err(VfsError::Unsupported("remove is narrow here".into()))
    }
}

/// Slice bytes by range. Empty range means the full body.
fn apply_range(all: &[u8], range: Option<(u64, u64)>) -> Result<Vec<u8>, VfsError> {
    match range {
        None => Ok(all.to_vec()),
        Some((start, len)) => {
            let start = start as usize;
            if start > all.len() {
                return Err(VfsError::BadInput("range past end".into()));
            }
            let end = (start + len as usize).min(all.len());
            Ok(all[start..end].to_vec())
        }
    }
}

/// Rooted physical files. Rejects escape and bad links.
pub struct FilesystemProvider {
    id: String,
    root: PathBuf,
    binds: Mutex<HashMap<String, PathBuf>>,
    lookups: AtomicUsize,
    lists: AtomicUsize,
}

impl FilesystemProvider {
    #[must_use]
    pub fn new(id: &str, root: PathBuf) -> Self {
        Self {
            id: id.into(),
            root,
            binds: Mutex::new(HashMap::new()),
            lookups: AtomicUsize::new(0),
            lists: AtomicUsize::new(0),
        }
    }

    /// Bind one node id to one path under the root.
    pub fn bind(&self, node: &NodeId, rel: &str) -> Result<(), VfsError> {
        if rel.contains("..") {
            return Err(VfsError::Denied("path escapes root".into()));
        }
        let full = self.root.join(rel);
        self.binds.lock().expect("lock").insert(node.0.clone(), full);
        Ok(())
    }

    fn path_for(&self, node: &NodeId) -> Result<PathBuf, VfsError> {
        let map = self.binds.lock().expect("lock");
        map.get(&node.0).cloned().ok_or_else(|| VfsError::NotFound(node.0.clone()))
    }

    #[must_use]
    pub fn lookup_count(&self) -> usize {
        self.lookups.load(std::sync::atomic::Ordering::Relaxed)
    }

    #[must_use]
    pub fn list_count(&self) -> usize {
        self.lists.load(std::sync::atomic::Ordering::Relaxed)
    }
}

impl Provider for FilesystemProvider {
    fn id(&self) -> &str {
        &self.id
    }

    fn lookup(&self, dir: &NodeId, name: &str) -> Result<Option<Node>, VfsError> {
        self.lookups.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if name.contains('/') || name.contains('\\') || name == ".." {
            return Err(VfsError::Denied("bad child name".into()));
        }
        let base = self.path_for(dir)?;
        let full = base.join(name);
        if !full.starts_with(&self.root) {
            return Err(VfsError::Denied("path escapes root".into()));
        }
        if !full.exists() {
            return Ok(None);
        }
        let is_dir = full.is_dir();
        let id = NodeId(format!("{}:{name}", dir.0));
        Ok(Some(Node {
            id,
            kind: if is_dir {
                NodeKind::Directory { dynamic: false }
            } else {
                NodeKind::File { writable: true, media_type: "application/octet-stream".into() }
            },
            name: name.into(),
            readable: true,
            visible: true,
            version: "1".into(),
        }))
    }

    fn list(&self, dir: &NodeId) -> Result<Vec<Node>, VfsError> {
        self.lists.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let base = self.path_for(dir)?;
        let read = std::fs::read_dir(&base).map_err(|_| VfsError::NotFound(dir.0.clone()))?;
        let mut out = vec![];
        for item in read {
            let item = item.map_err(|_| VfsError::SourceFault(dir.0.clone()))?;
            let name = item.file_name().to_string_lossy().to_string();
            let is_dir = item.file_type().map(|t| t.is_dir()).unwrap_or(false);
            let id = NodeId(format!("{}:{name}", dir.0));
            out.push(Node {
                id,
                kind: if is_dir {
                    NodeKind::Directory { dynamic: false }
                } else {
                    NodeKind::File { writable: true, media_type: "application/octet-stream".into() }
                },
                name,
                readable: true,
                visible: true,
                version: "1".into(),
            });
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    fn read(&self, node: &NodeId, range: Option<(u64, u64)>) -> Result<Vec<u8>, VfsError> {
        let path = self.path_for(node)?;
        if !path.starts_with(&self.root) {
            return Err(VfsError::Denied("path escapes root".into()));
        }
        let all = std::fs::read(&path).map_err(|_| VfsError::NotFound(node.0.clone()))?;
        if all.len() > 16 * 1024 * 1024 {
            return Err(VfsError::TooLarge(node.0.clone()));
        }
        apply_range(&all, range)
    }

    fn write(&self, node: &NodeId, data: &[u8], rule: WriteRule) -> Result<String, VfsError> {
        let path = self.path_for(node)?;
        if !path.starts_with(&self.root) {
            return Err(VfsError::Denied("path escapes root".into()));
        }
        match rule {
            WriteRule::Replace => std::fs::write(&path, data).map_err(|_| VfsError::BackendDown(node.0.clone()))?,
            WriteRule::Append => {
                use std::io::Write;
                let mut f = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&path)
                    .map_err(|_| VfsError::BackendDown(node.0.clone()))?;
                f.write_all(data).map_err(|_| VfsError::BackendDown(node.0.clone()))?;
            }
            _ => return Err(VfsError::Unsupported("rule is narrow here".into())),
        }
        Ok("1".into())
    }

    fn remove(&self, node: &NodeId) -> Result<(), VfsError> {
        let path = self.path_for(node)?;
        if path.is_dir() {
            std::fs::remove_dir_all(&path).map_err(|_| VfsError::NotFound(node.0.clone()))?;
        } else {
            std::fs::remove_file(&path).map_err(|_| VfsError::NotFound(node.0.clone()))?;
        }
        self.binds.lock().expect("lock").remove(&node.0);
        Ok(())
    }
}

/// Agent memory and runtime state. Lives in process memory.
pub struct MemoryProvider {
    id: String,
    bytes: Mutex<HashMap<String, (Vec<u8>, String)>>,
    children: Mutex<HashMap<String, Vec<Node>>>,
    lookups: AtomicUsize,
    lists: AtomicUsize,
}

impl MemoryProvider {
    #[must_use]
    pub fn new(id: &str) -> Self {
        Self {
            id: id.into(),
            bytes: Mutex::new(HashMap::new()),
            children: Mutex::new(HashMap::new()),
            lookups: AtomicUsize::new(0),
            lists: AtomicUsize::new(0),
        }
    }

    /// Store one file body with a version mark.
    pub fn put(&self, node: Node, data: &[u8], version: &str) {
        self.bytes.lock().expect("lock").insert(node.id.0.clone(), (data.to_vec(), version.into()));
        let mut kids = self.children.lock().expect("lock");
        kids.entry(node.id.0.clone()).or_default();
    }

    /// Add one child node under a dir.
    pub fn add_child(&self, dir: &NodeId, child: Node, data: &[u8]) {
        self.bytes.lock().expect("lock").insert(child.id.0.clone(), (data.to_vec(), "1".into()));
        self.children.lock().expect("lock").entry(dir.0.clone()).or_default().push(child);
    }

    #[must_use]
    pub fn lookup_count(&self) -> usize {
        self.lookups.load(std::sync::atomic::Ordering::Relaxed)
    }

    #[must_use]
    pub fn list_count(&self) -> usize {
        self.lists.load(std::sync::atomic::Ordering::Relaxed)
    }
}

impl Provider for MemoryProvider {
    fn id(&self) -> &str {
        &self.id
    }

    fn lookup(&self, dir: &NodeId, name: &str) -> Result<Option<Node>, VfsError> {
        self.lookups.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let kids = self.children.lock().expect("lock");
        Ok(kids.get(&dir.0).and_then(|v| v.iter().find(|n| n.name == name)).cloned())
    }

    fn list(&self, dir: &NodeId) -> Result<Vec<Node>, VfsError> {
        self.lists.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let kids = self.children.lock().expect("lock");
        Ok(kids.get(&dir.0).cloned().unwrap_or_default())
    }

    fn read(&self, node: &NodeId, range: Option<(u64, u64)>) -> Result<Vec<u8>, VfsError> {
        let map = self.bytes.lock().expect("lock");
        let (all, _) = map.get(&node.0).ok_or_else(|| VfsError::NotFound(node.0.clone()))?;
        apply_range(all, range)
    }

    fn write(&self, node: &NodeId, data: &[u8], rule: WriteRule) -> Result<String, VfsError> {
        let mut map = self.bytes.lock().expect("lock");
        let (body, ver) = map.get(&node.0).cloned().ok_or_else(|| VfsError::NotFound(node.0.clone()))?;
        let ver_num: u64 = ver.parse().unwrap_or(0);
        let next = match rule {
            WriteRule::Replace => data.to_vec(),
            WriteRule::Append => [body, data.to_vec()].concat(),
            _ => return Err(VfsError::Unsupported("rule is narrow here".into())),
        };
        let mark = (ver_num + 1).to_string();
        map.insert(node.0.clone(), (next, mark.clone()));
        Ok(mark)
    }

    fn remove(&self, node: &NodeId) -> Result<(), VfsError> {
        let mut map = self.bytes.lock().expect("lock");
        if map.remove(&node.0).is_none() {
            return Err(VfsError::NotFound(node.0.clone()));
        }
        Ok(())
    }
}

/// Narrow Oxigraph reads. Serves subject quads as bytes. No writes.
pub struct RdfProvider {
    id: String,
    graph: VfsGraph,
    lookups: AtomicUsize,
}

impl RdfProvider {
    #[must_use]
    pub fn new(id: &str, graph: VfsGraph) -> Self {
        Self { id: id.into(), graph, lookups: AtomicUsize::new(0) }
    }

    #[must_use]
    pub fn lookup_count(&self) -> usize {
        self.lookups.load(std::sync::atomic::Ordering::Relaxed)
    }
}

impl Provider for RdfProvider {
    fn id(&self) -> &str {
        &self.id
    }

    fn lookup(&self, _dir: &NodeId, _name: &str) -> Result<Option<Node>, VfsError> {
        self.lookups.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(None)
    }

    fn read(&self, node: &NodeId, range: Option<(u64, u64)>) -> Result<Vec<u8>, VfsError> {
        let mut lines = vec![];
        for q in self.graph.quads() {
            if q.subject == node.0 {
                if q.is_literal {
                    lines.push(format!("<{}> <{}> \"{}\" .", q.subject, q.predicate, q.object));
                } else {
                    lines.push(format!("<{}> <{}> <{}> .", q.subject, q.predicate, q.object));
                }
            }
        }
        if lines.is_empty() {
            return Err(VfsError::NotFound(node.0.clone()));
        }
        lines.sort();
        apply_range(lines.join("\n").as_bytes(), range)
    }
}

/// Internal service calls. Serves plain key-to-byte bindings.
pub struct ApplicationProvider {
    id: String,
    bindings: Mutex<HashMap<String, Vec<u8>>>,
    lookups: AtomicUsize,
    lists: AtomicUsize,
}

impl ApplicationProvider {
    #[must_use]
    pub fn new(id: &str) -> Self {
        Self {
            id: id.into(),
            bindings: Mutex::new(HashMap::new()),
            lookups: AtomicUsize::new(0),
            lists: AtomicUsize::new(0),
        }
    }

    /// Publish one binding body under a key.
    pub fn publish(&self, key: &str, data: &[u8]) {
        self.bindings.lock().expect("lock").insert(key.into(), data.to_vec());
    }

    #[must_use]
    pub fn lookup_count(&self) -> usize {
        self.lookups.load(std::sync::atomic::Ordering::Relaxed)
    }

    #[must_use]
    pub fn list_count(&self) -> usize {
        self.lists.load(std::sync::atomic::Ordering::Relaxed)
    }
}

impl Provider for ApplicationProvider {
    fn id(&self) -> &str {
        &self.id
    }

    fn lookup(&self, _dir: &NodeId, name: &str) -> Result<Option<Node>, VfsError> {
        self.lookups.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let bindings = self.bindings.lock().expect("lock");
        Ok(bindings.get(name).map(|_| Node {
            id: NodeId(name.into()),
            kind: NodeKind::File { writable: false, media_type: "application/json".into() },
            name: name.into(),
            readable: true,
            visible: true,
            version: "1".into(),
        }))
    }

    fn list(&self, dir: &NodeId) -> Result<Vec<Node>, VfsError> {
        self.lists.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let bindings = self.bindings.lock().expect("lock");
        let _ = dir;
        let mut out: Vec<Node> = bindings
            .keys()
            .map(|name| Node {
                id: NodeId(name.clone()),
                kind: NodeKind::File { writable: false, media_type: "application/json".into() },
                name: name.clone(),
                readable: true,
                visible: true,
                version: "1".into(),
            })
            .collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    fn read(&self, node: &NodeId, range: Option<(u64, u64)>) -> Result<Vec<u8>, VfsError> {
        let bindings = self.bindings.lock().expect("lock");
        let all = bindings.get(&node.0).ok_or_else(|| VfsError::NotFound(node.0.clone()))?;
        apply_range(all, range)
    }
}

/// Rendered docs and made text. Reads plus lists only.
pub struct TemplateProvider {
    id: String,
    docs: Mutex<HashMap<String, Vec<u8>>>,
    lookups: AtomicUsize,
    lists: AtomicUsize,
}

impl TemplateProvider {
    #[must_use]
    pub fn new(id: &str) -> Self {
        Self {
            id: id.into(),
            docs: Mutex::new(HashMap::new()),
            lookups: AtomicUsize::new(0),
            lists: AtomicUsize::new(0),
        }
    }

    /// Publish one rendered doc under a name.
    pub fn publish(&self, name: &str, data: &[u8]) {
        self.docs.lock().expect("lock").insert(name.into(), data.to_vec());
    }
}

fn doc_node(name: &str) -> Node {
    Node {
        id: NodeId(name.into()),
        kind: NodeKind::File { writable: false, media_type: "text/markdown".into() },
        name: name.into(),
        readable: true,
        visible: true,
        version: "1".into(),
    }
}

impl Provider for TemplateProvider {
    fn id(&self) -> &str {
        &self.id
    }

    fn lookup(&self, _dir: &NodeId, name: &str) -> Result<Option<Node>, VfsError> {
        self.lookups.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let docs = self.docs.lock().expect("lock");
        Ok(docs.contains_key(name).then(|| doc_node(name)))
    }

    fn list(&self, _dir: &NodeId) -> Result<Vec<Node>, VfsError> {
        self.lists.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let docs = self.docs.lock().expect("lock");
        let mut out: Vec<Node> = docs.keys().map(|name| doc_node(name)).collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    fn read(&self, node: &NodeId, range: Option<(u64, u64)>) -> Result<Vec<u8>, VfsError> {
        let docs = self.docs.lock().expect("lock");
        let all = docs.get(&node.0).ok_or_else(|| VfsError::NotFound(node.0.clone()))?;
        apply_range(all, range)
    }
}

/// Process state: status, input, output, logs. Reads plus lists only.
pub struct ProcessProvider {
    id: String,
    records: Mutex<HashMap<String, HashMap<String, Vec<u8>>>>,
    lookups: AtomicUsize,
    lists: AtomicUsize,
}

impl ProcessProvider {
    #[must_use]
    pub fn new(id: &str) -> Self {
        Self {
            id: id.into(),
            records: Mutex::new(HashMap::new()),
            lookups: AtomicUsize::new(0),
            lists: AtomicUsize::new(0),
        }
    }

    /// Store one process record with its files.
    pub fn put_record(&self, pid: &str, files: &[(&str, &[u8])]) {
        let mut map = HashMap::new();
        for (name, data) in files {
            map.insert((*name).into(), (*data).to_vec());
        }
        self.records.lock().expect("lock").insert(pid.into(), map);
    }
}

fn process_node(name: &str, is_dir: bool) -> Node {
    Node {
        id: NodeId(name.into()),
        kind: if is_dir {
            NodeKind::Directory { dynamic: false }
        } else {
            NodeKind::File { writable: false, media_type: "application/json".into() }
        },
        name: name.into(),
        readable: true,
        visible: true,
        version: "1".into(),
    }
}

impl Provider for ProcessProvider {
    fn id(&self) -> &str {
        &self.id
    }

    fn lookup(&self, dir: &NodeId, name: &str) -> Result<Option<Node>, VfsError> {
        self.lookups.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let records = self.records.lock().expect("lock");
        // Process id under the bound dir.
        if records.contains_key(name) {
            return Ok(Some(process_node(name, true)));
        }
        // Record file under a process id dir.
        if let Some(files) = records.get(&dir.0) {
            if files.contains_key(name) {
                return Ok(Some(process_node(name, false)));
            }
        }
        Ok(None)
    }

    fn list(&self, dir: &NodeId) -> Result<Vec<Node>, VfsError> {
        self.lists.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let records = self.records.lock().expect("lock");
        let mut out = vec![];
        if let Some(files) = records.get(&dir.0) {
            for name in files.keys() {
                out.push(process_node(name, false));
            }
        } else {
            for pid in records.keys() {
                out.push(process_node(pid, true));
            }
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    fn read(&self, node: &NodeId, range: Option<(u64, u64)>) -> Result<Vec<u8>, VfsError> {
        let records = self.records.lock().expect("lock");
        // Node id form is `pid/file` for record files.
        if let Some((pid, file)) = node.0.split_once('/') {
            if let Some(files) = records.get(pid) {
                if let Some(all) = files.get(file) {
                    return apply_range(all, range);
                }
            }
        }
        Err(VfsError::NotFound(node.0.clone()))
    }
}

/// Command registry listing and help. Read-only.
pub struct CommandProvider {
    id: String,
        commands: Mutex<HashMap<String, String>>,
    lookups: AtomicUsize,
    lists: AtomicUsize,
}
impl CommandProvider {
    #[must_use]
    pub fn new(id: &str) -> Self {
        Self {
            id: id.into(),
            commands: Mutex::new(HashMap::new()),
            lookups: AtomicUsize::new(0),
            lists: AtomicUsize::new(0),
        }
    }

    /// Register one command with its help text.
    pub fn register(&self, name: &str, help: &str) {
        self.commands.lock().expect("lock").insert(name.into(), help.into());
    }
}

impl Provider for CommandProvider {
    fn id(&self) -> &str {
        &self.id
    }

    fn lookup(&self, _dir: &NodeId, name: &str) -> Result<Option<Node>, VfsError> {
        self.lookups.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let commands = self.commands.lock().expect("lock");
        Ok(commands.contains_key(name).then(|| doc_node(name)))
    }

    fn list(&self, _dir: &NodeId) -> Result<Vec<Node>, VfsError> {
        self.lists.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let commands = self.commands.lock().expect("lock");
        let mut out: Vec<Node> = commands.keys().map(|name| doc_node(name)).collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    fn read(&self, node: &NodeId, range: Option<(u64, u64)>) -> Result<Vec<u8>, VfsError> {
        let commands = self.commands.lock().expect("lock");
        let all = commands.get(&node.0).ok_or_else(|| VfsError::NotFound(node.0.clone()))?;
        apply_range(all.as_bytes(), range)
    }
}

/// Merge sources with order rules. First source wins each name.
/// Serves join docs like `AGENTS.md` and `VFS.md`.
pub struct AggregateProvider {
    id: String,
    sources: Mutex<Vec<std::sync::Arc<dyn Provider>>>,
}

impl AggregateProvider {
    #[must_use]
    pub fn new(id: &str) -> Self {
        Self { id: id.into(), sources: Mutex::new(vec![]) }
    }

    /// Add one source. Earlier sources win.
    pub fn add_source(&self, provider: std::sync::Arc<dyn Provider>) {
        self.sources.lock().expect("lock").push(provider);
    }
}

impl Provider for AggregateProvider {
    fn id(&self) -> &str {
        &self.id
    }

    fn lookup(&self, dir: &NodeId, name: &str) -> Result<Option<Node>, VfsError> {
        let sources = self.sources.lock().expect("lock").clone();
        for source in &sources {
            if let Some(node) = source.lookup(dir, name)? {
                return Ok(Some(node));
            }
        }
        Ok(None)
    }

    fn list(&self, dir: &NodeId) -> Result<Vec<Node>, VfsError> {
        let sources = self.sources.lock().expect("lock").clone();
        let mut seen = std::collections::HashSet::new();
        let mut out = vec![];
        for source in &sources {
            for node in source.list(dir)? {
                if seen.insert(node.name.clone()) {
                    out.push(node);
                }
            }
        }
        Ok(out)
    }

    fn read(&self, node: &NodeId, range: Option<(u64, u64)>) -> Result<Vec<u8>, VfsError> {
        let sources = self.sources.lock().expect("lock").clone();
        for source in &sources {
            match source.read(node, range) {
                Ok(bytes) => return Ok(bytes),
                Err(VfsError::NotFound(_)) => continue,
                Err(other) => return Err(other),
            }
        }
        Err(VfsError::NotFound(node.0.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file_node(id: &str) -> Node {
        Node {
            id: NodeId(id.into()),
            kind: NodeKind::File { writable: true, media_type: "text/plain".into() },
            name: id.into(),
            readable: true,
            visible: true,
            version: "1".into(),
        }
    }

    #[test]
    fn memory_reads_ranges() {
        let m = MemoryProvider::new("mem");
        m.put(file_node("f1"), b"hello world", "1");
        assert_eq!(m.read(&NodeId("f1".into()), None).unwrap(), b"hello world");
        assert_eq!(m.read(&NodeId("f1".into()), Some((6, 5))).unwrap(), b"world");
        assert!(m.read(&NodeId("f1".into()), Some((99, 5))).is_err());
    }

    #[test]
    fn filesystem_rejects_escape() {
        let dir = tempfile::tempdir().unwrap();
        let p = FilesystemProvider::new("fs", dir.path().to_path_buf());
        let err = p.bind(&NodeId("n".into()), "../evil").unwrap_err();
        assert!(matches!(err, VfsError::Denied(_)));
        let missing = p.read(&NodeId("ghost".into()), None).unwrap_err();
        assert!(matches!(missing, VfsError::NotFound(_)));
    }

    #[test]
    fn rdf_reads_narrow_and_denies_write() {
        let mut g = VfsGraph::new();
        g.insert(vfs_graph::Quad::literal("urn:vfs:definitions", "urn:vfs:node:f1", "vfs:name", "f1"));
        let r = RdfProvider::new("rdf", g);
        let bytes = r.read(&NodeId("urn:vfs:node:f1".into()), None).unwrap();
        assert!(String::from_utf8(bytes).unwrap().contains("urn:vfs:node:f1"));
        assert!(r.read(&NodeId("ghost".into()), None).is_err());
        let err = r.write(&NodeId("x".into()), b"y", WriteRule::Replace).unwrap_err();
        assert!(matches!(err, VfsError::Unsupported(_)));
    }

    #[test]
    fn application_serves_bindings() {
        let a = ApplicationProvider::new("app");
        a.publish("status", b"{\"ok\":true}");
        assert!(a.lookup(&NodeId("d".into()), "status").unwrap().is_some());
        assert!(a.lookup(&NodeId("d".into()), "ghost").unwrap().is_none());
        assert_eq!(a.read(&NodeId("status".into()), None).unwrap(), b"{\"ok\":true}");
    }

    #[test]
    fn template_renders_docs_read_only() {
        let t = TemplateProvider::new("tpl");
        t.publish("AGENTS.md", b"# agents");
        assert!(t.lookup(&NodeId("d".into()), "AGENTS.md").unwrap().is_some());
        assert_eq!(t.list(&NodeId("d".into())).unwrap().len(), 1);
        assert_eq!(t.read(&NodeId("AGENTS.md".into()), None).unwrap(), b"# agents");
        let err = t.write(&NodeId("AGENTS.md".into()), b"x", WriteRule::Replace).unwrap_err();
        assert!(matches!(err, VfsError::Unsupported(_)));
    }

    #[test]
    fn process_serves_records_read_only() {
        let p = ProcessProvider::new("proc");
        p.put_record("1234", &[("status.json", br#"{"state":"run"}"#)]);
        assert!(p.lookup(&NodeId("active".into()), "1234").unwrap().is_some());
        assert_eq!(p.list(&NodeId("active".into())).unwrap().len(), 1);
        assert_eq!(
            p.read(&NodeId("1234/status.json".into()), None).unwrap(),
            br#"{"state":"run"}"#
        );
        let err = p.write(&NodeId("1234/status.json".into()), b"x", WriteRule::Replace).unwrap_err();
        assert!(matches!(err, VfsError::Unsupported(_)));
    }

    #[test]
    fn commands_list_read_only() {
        let c = CommandProvider::new("cmd");
        c.register("graph", "query the graph");
        assert_eq!(c.list(&NodeId("d".into())).unwrap().len(), 1);
        assert_eq!(c.read(&NodeId("graph".into()), None).unwrap(), b"query the graph");
        let err = c.remove(&NodeId("graph".into())).unwrap_err();
        assert!(matches!(err, VfsError::Unsupported(_)));
    }

    #[test]
    fn aggregate_first_source_wins() {
        use std::sync::Arc;
        let base = Arc::new(MemoryProvider::new("base"));
        let custom = Arc::new(MemoryProvider::new("custom"));
        let node = |id: &str| Node {
            id: NodeId(id.into()),
            kind: NodeKind::File { writable: false, media_type: "text/plain".into() },
            name: id.into(),
            readable: true,
            visible: true,
            version: "1".into(),
        };
        let dir = NodeId("root".into());
        base.add_child(&dir, node("AGENTS.md"), b"base");
        custom.add_child(&dir, node("AGENTS.md"), b"custom");
        custom.add_child(&dir, node("VFS.md"), b"vfs");
        let agg = AggregateProvider::new("agg");
        agg.add_source(custom);
        agg.add_source(base);
        assert_eq!(agg.read(&NodeId("AGENTS.md".into()), None).unwrap(), b"custom");
        assert_eq!(agg.list(&dir).unwrap().len(), 2);
        assert!(agg.read(&NodeId("ghost".into()), None).is_err());
    }
}
