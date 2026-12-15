//! `vfs-filesystem` — Phase 5 file and dir acts (design §4.5, §4.6).
//!
//! Resolve walks one part at a time with targeted lookups.
//! Open handles keep node id plus source. Reads never re-resolve.
//! Missing sources hide paths. They never drop data.

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::sync::Arc;

use vfs_cache::{Cache, CacheMode};
use vfs_namespace::{DynamicBinding, Resolver};
use vfs_projection::{EffectiveIndex, VfsError, WriteRule};
use vfs_providers::Provider;
use vfs_types::{NodeId, NodeKind};

/// How one handle opens: read or write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenMode {
    Read,
    Write,
}

/// One open file. Keeps node id, source, version, and offset.
/// Range reads move the offset. No re-resolve per read.
#[derive(Debug, Clone)]
pub struct OpenHandle {
    pub node: NodeId,
    pub source: String,
    pub version: String,
    pub offset: u64,
    pub mode: OpenMode,
}

/// One stat view for a path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stat {
    pub id: String,
    pub size: usize,
    pub media_type: String,
    pub version: String,
    pub is_dir: bool,
}

/// Live filesystem over one index plus provider bindings.
pub struct Filesystem {
    resolver: Resolver,
    providers: HashMap<String, Arc<dyn Provider>>,
    bindings: HashMap<String, String>,
    caches: HashMap<String, Cache<Vec<String>>>,
    resolve_count: usize,
}

impl Filesystem {
    #[must_use]
    pub fn new(index: EffectiveIndex) -> Self {
        Self {
            resolver: Resolver::new(index),
            providers: HashMap::new(),
            bindings: HashMap::new(),
            caches: HashMap::new(),
            resolve_count: 0,
        }
    }

    /// Add one backend binding.
    pub fn register_provider(&mut self, provider: Arc<dyn Provider>) {
        self.providers.insert(provider.id().into(), provider);
    }

    /// Say which provider serves one static node.
    pub fn bind_provider(&mut self, node: &NodeId, provider: &str) {
        self.bindings.insert(node.0.clone(), provider.into());
    }

    /// Bind one dynamic dir to its source and template.
    pub fn add_dynamic(&mut self, dir: &NodeId, binding: DynamicBinding) {
        self.resolver.add_dynamic(dir, binding);
    }

    /// Set the cache rule for one dir.
    pub fn set_cache(&mut self, dir: &NodeId, mode: CacheMode, ttl_ms: u64) {
        self.caches.insert(dir.0.clone(), Cache::new(mode, ttl_ms));
    }

    #[must_use]
    pub fn resolve_count(&self) -> usize {
        self.resolve_count
    }

    fn provider_for(&self, source: &str, node: &NodeId) -> Result<Arc<dyn Provider>, VfsError> {
        let id = if source == "static" {
            self.bindings.get(&node.0).cloned().unwrap_or_else(|| "memory".into())
        } else {
            source.to_string()
        };
        self.providers.get(&id).cloned().ok_or_else(|| VfsError::BackendDown(format!("no provider {id}")))
    }

    /// Targeted find of one path. Uses lookups, never a full scan.
    pub fn lookup(&mut self, path: &str) -> Result<Stat, VfsError> {
        self.resolve_count += 1;
        let hit = self.resolver.resolve(path)?;
        let is_dir = matches!(hit.node.kind, NodeKind::Directory { .. });
        let media = match &hit.node.kind {
            NodeKind::File { media_type, .. } => media_type.clone(),
            _ => "inode/directory".into(),
        };
        let size = if is_dir { 0 } else { self.provider_for(&hit.source, &hit.node.id).ok().and_then(|p| p.read(&hit.node.id, None).ok()).map(|b| b.len()).unwrap_or(0) };
        Ok(Stat { id: hit.node.id.0, size, media_type: media, version: hit.node.version, is_dir })
    }

    /// List child names of one dir. Paged by offset and limit.
    pub fn list(&mut self, path: &str, offset: usize, limit: usize, now_ms: u64) -> Result<Vec<String>, VfsError> {
        self.resolve_count += 1;
        let hit = self.resolver.resolve(path)?;
        if !matches!(hit.node.kind, NodeKind::Directory { .. }) {
            return Err(VfsError::BadInput(format!("{} is no dir", hit.node.id.0)));
        }
        let dir_id = hit.node.id.0.clone();
        let names = if let Some(cache) = self.caches.get_mut(&dir_id) {
            let resolver = &self.resolver;
            cache.get(now_ms, || resolver.child_names(&dir_id))
        } else {
            self.resolver.child_names(&dir_id)
        };
        Ok(names.into_iter().skip(offset).take(limit).collect())
    }

    /// Refresh one dir view. Next list refetches.
    pub fn refresh(&mut self, path: &str) -> Result<(), VfsError> {
        self.resolve_count += 1;
        let hit = self.resolver.resolve(path)?;
        self.resolver.index_mut().invalidate_subtree(&hit.node.id.0);
        if let Some(cache) = self.caches.get_mut(&hit.node.id.0) {
            cache.invalidate();
        }
        Ok(())
    }

    /// Clear one cached dir view.
    pub fn invalidate(&mut self, dir_id: &str) {
        if let Some(cache) = self.caches.get_mut(dir_id) {
            cache.invalidate();
        }
    }

    /// Open one file. One resolve, then the handle serves reads.
    pub fn open(&mut self, path: &str, mode: OpenMode) -> Result<OpenHandle, VfsError> {
        self.resolve_count += 1;
        let hit = self.resolver.resolve(path)?;
        if matches!(hit.node.kind, NodeKind::Directory { .. }) {
            return Err(VfsError::BadInput(format!("{} is a dir", hit.node.id.0)));
        }
        Ok(OpenHandle { node: hit.node.id, source: hit.source, version: hit.node.version, offset: 0, mode })
    }

    /// Read bytes through an open handle. Keeps the offset. No re-resolve.
    pub fn read(&self, handle: &mut OpenHandle, len: Option<u64>) -> Result<Vec<u8>, VfsError> {
        if handle.mode != OpenMode::Read {
            return Err(VfsError::Denied("handle is write-only".into()));
        }
        let provider = self.provider_for(&handle.source, &handle.node)?;
        let range = len.map(|n| (handle.offset, n));
        let bytes = provider.read(&handle.node, range)?;
        handle.offset += bytes.len() as u64;
        Ok(bytes)
    }

    /// Write bytes to one path.
    pub fn write(&mut self, path: &str, data: &[u8], rule: WriteRule) -> Result<String, VfsError> {
        self.resolve_count += 1;
        let hit = self.resolver.resolve(path)?;
        let provider = self.provider_for(&hit.source, &hit.node.id)?;
        provider.write(&hit.node.id, data, rule)
    }

    /// Append bytes to one path.
    pub fn append(&mut self, path: &str, data: &[u8]) -> Result<String, VfsError> {
        self.write(path, data, WriteRule::Append)
    }

    /// Stat one path.
    pub fn stat(&mut self, path: &str) -> Result<Stat, VfsError> {
        self.lookup(path)
    }

    /// Cut or grow one file to `size` bytes.
    pub fn truncate(&mut self, path: &str, size: usize) -> Result<String, VfsError> {
        self.resolve_count += 1;
        let hit = self.resolver.resolve(path)?;
        let provider = self.provider_for(&hit.source, &hit.node.id)?;
        let mut all = provider.read(&hit.node.id, None)?;
        all.resize(size, 0);
        provider.write(&hit.node.id, &all, WriteRule::Replace)
    }

    /// Delete one file. Drops backend bytes plus the dir entry.
    pub fn delete(&mut self, path: &str) -> Result<(), VfsError> {
        self.resolve_count += 1;
        let hit = self.resolver.resolve(path)?;
        if matches!(hit.node.kind, NodeKind::Directory { .. }) {
            return Err(VfsError::BadInput(format!("{} is a dir", hit.node.id.0)));
        }
        let provider = self.provider_for(&hit.source, &hit.node.id)?;
        provider.remove(&hit.node.id)?;
        // Detach the entry from its parent dir if the path is static.
        let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
        if let Some((&name, parent_parts)) = parts.split_last() {
            let parent_path = if parent_parts.is_empty() { "/".to_string() } else { format!("/{}", parent_parts.join("/")) };
            if let Ok(parent) = self.resolver.resolve(&parent_path) {
                self.resolver.index_mut().remove_entry(&parent.node.id.0, name);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vfs_namespace::child_id;
    use vfs_providers::MemoryProvider;
    use vfs_types::{Node, NodeKind};

    fn setup() -> (Filesystem, Arc<MemoryProvider>, NodeId) {
        let mut b = vfs_builder::filesystem("demo");
        let root = b.root();
        let procs = b.directory(&root, "processes", true).unwrap();
        b.enumerate(&procs, "proc-src");
        let active = b.directory(&procs, "active", true).unwrap();
        b.enumerate(&active, "proc-src");
        let note = b.file(&root, "note.txt", "text/plain", true).unwrap();
        b.generate(&note, "write");
        let def = b.compose().unwrap();

        let mem = Arc::new(MemoryProvider::new("proc-src"));
        // Record 1234 with a status file. Record 9999 stays missing.
        let record = child_id("proc-src", "proc-tpl", "1234");
        let record_node = Node {
            id: record.clone(),
            kind: NodeKind::Directory { dynamic: false },
            name: "1234".into(),
            readable: true,
            visible: true,
            version: "1".into(),
        };
        let status = Node {
            id: NodeId(format!("{}/status.json", record.0)),
            kind: NodeKind::File { writable: false, media_type: "application/json".into() },
            name: "status.json".into(),
            readable: true,
            visible: true,
            version: "1".into(),
        };
        mem.add_child(&active, record_node, b"");
        mem.put(status, br#"{"state":"running"}"#, "1");
        // Static writable file served by the same backend.
        let note_node = def.nodes().iter().find(|n| n.id == note).unwrap().clone();
        mem.put(note_node, b"hi", "1");

        let mut fs = Filesystem::new(EffectiveIndex::build(&def));
        fs.register_provider(mem.clone());
        fs.bind_provider(&note, "proc-src");
        fs.add_dynamic(
            &active,
            DynamicBinding {
                source: "proc-src".into(),
                template: "proc-tpl".into(),
                keys: vec!["1234".into()],
                files: vec![("status.json".into(), "application/json".into())],
            },
        );
        (fs, mem, note)
    }

    #[test]
    fn deep_lookup_uses_no_full_scan() {
        let (mut fs, mem, _) = setup();
        let before_lists = mem.list_count();
        let stat = fs.lookup("/processes/active/1234/status.json").unwrap();
        assert!(!stat.is_dir);
        assert_eq!(stat.size, br#"{"state":"running"}"#.len());
        // Targeted lookup only. No list call on the backend.
        assert_eq!(mem.list_count(), before_lists);
    }

    #[test]
    fn missing_record_hides_path_and_keeps_data() {
        let (mut fs, mem, _) = setup();
        let err = fs.lookup("/processes/active/9999/status.json").unwrap_err();
        assert!(matches!(err, VfsError::NotFound(_)));
        // Backend data stays whole.
        let still = fs.lookup("/processes/active/1234/status.json").unwrap();
        assert_eq!(still.size, br#"{"state":"running"}"#.len());
        let _ = mem;
    }

    #[test]
    fn range_reads_share_one_handle() {
        let (mut fs, _, _) = setup();
        let resolves = fs.resolve_count();
        let mut handle = fs.open("/processes/active/1234/status.json", OpenMode::Read).unwrap();
        assert_eq!(fs.resolve_count(), resolves + 1);
        let first = fs.read(&mut handle, Some(9)).unwrap();
        let second = fs.read(&mut handle, Some(100)).unwrap();
        assert_eq!([first, second].concat(), br#"{"state":"running"}"#);
        // Reads move the offset. No new resolve happened.
        assert_eq!(fs.resolve_count(), resolves + 1);
    }

    #[test]
    fn write_append_truncate_delete_round_trip() {
        let (mut fs, _, _) = setup();
        fs.write("/note.txt", b"hello", WriteRule::Replace).unwrap();
        fs.append("/note.txt", b" world").unwrap();
        let stat = fs.stat("/note.txt").unwrap();
        assert_eq!(stat.size, b"hello world".len());
        fs.truncate("/note.txt", 5).unwrap();
        let mut handle = fs.open("/note.txt", OpenMode::Read).unwrap();
        assert_eq!(fs.read(&mut handle, None).unwrap(), b"hello");
        fs.delete("/note.txt").unwrap();
        let err = fs.stat("/note.txt").unwrap_err();
        assert!(matches!(err, VfsError::NotFound(_)));
    }
}
