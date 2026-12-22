//! Read-only semantic VFS: discovery tree, projections, and RDF views.

pub mod frame_view;
pub mod lsinfo;
pub mod projections;
pub mod rdf_view;
pub mod tree;

use std::sync::Arc;

use vfs_projection::VfsError;

use crate::error::TalkError;
use crate::runtime::{
    ContextManage, ConversationHistory, EnvironmentFiles, FileStat, FramesManage, IdentityService,
    LsInfoOptions, SchedulesManage, TasksManage,
};
use crate::runtime::DataStore;
use crate::vfs::projections::read_node_content;
use crate::vfs::tree::{build_tree, normalize_path, VfsNode, VfsNodeKind, VfsTree};

pub use projections::NAME_LABEL;

/// Read-only semantic VFS file face over data, history, and identity.
pub struct VfsFiles {
    identity: Arc<dyn IdentityService>,
    history: Arc<dyn ConversationHistory>,
    data: Option<Arc<dyn DataStore>>,
    context: Option<Arc<dyn ContextManage>>,
    frames: Option<Arc<dyn FramesManage>>,
    tasks: Option<Arc<dyn TasksManage>>,
    schedules: Option<Arc<dyn SchedulesManage>>,
}

impl VfsFiles {
    /// Build the VFS over identity and history only (tests and legacy callers).
    pub fn new(
        identity: Arc<dyn IdentityService>,
        history: Arc<dyn ConversationHistory>,
    ) -> Result<Self, TalkError> {
        Ok(Self {
            identity,
            history,
            data: None,
            context: None,
            frames: None,
            tasks: None,
            schedules: None,
        })
    }

    /// Build the VFS with the semantic data tree as the main source.
    pub fn with_data(
        identity: Arc<dyn IdentityService>,
        history: Arc<dyn ConversationHistory>,
        data: Arc<dyn DataStore>,
    ) -> Result<Self, TalkError> {
        Ok(Self {
            identity,
            history,
            data: Some(data),
            context: None,
            frames: None,
            tasks: None,
            schedules: None,
        })
    }

    /// Attach the context face so fold recall views appear in the VFS.
    #[must_use]
    pub fn with_context(mut self, context: Arc<dyn ContextManage>) -> Self {
        self.context = Some(context);
        self
    }

    /// Attach the frame face so conversation frame views appear in the VFS.
    #[must_use]
    pub fn with_frames(mut self, frames: Arc<dyn FramesManage>) -> Self {
        self.frames = Some(frames);
        self
    }

    /// Attach the task face so process views appear in the VFS.
    #[must_use]
    pub fn with_tasks(mut self, tasks: Arc<dyn TasksManage>) -> Self {
        self.tasks = Some(tasks);
        self
    }

    /// Attach the scheduler face so scheduler views appear in the VFS.
    #[must_use]
    pub fn with_schedules(mut self, schedules: Arc<dyn SchedulesManage>) -> Self {
        self.schedules = Some(schedules);
        self
    }

    fn tree(&self) -> Result<VfsTree, VfsError> {
        build_tree(
            self.identity.as_ref(),
            self.history.as_ref(),
            self.data.as_deref(),
            self.context.as_deref(),
            self.frames.as_deref(),
            self.tasks.as_deref(),
            self.schedules.as_deref(),
        )
    }

    fn resolve<'a>(&self, tree: &'a VfsTree, path: &str) -> Result<&'a VfsNode, VfsError> {
        let path = normalize_path(path)?;
        tree.get(&path)
            .ok_or_else(|| VfsError::NotFound(path))
    }

    fn content(&self, node: &VfsNode) -> Result<Vec<u8>, VfsError> {
        if node.is_dir() {
            return Err(VfsError::BadInput(format!("is a directory: {}", node.path)));
        }
        read_node_content(
            &node.source,
            self.identity.as_ref(),
            self.history.as_ref(),
            self.data.as_deref(),
            self.context.as_deref(),
            self.frames.as_deref(),
            self.tasks.as_deref(),
            self.schedules.as_deref(),
        )
    }
}

impl EnvironmentFiles for VfsFiles {
    fn list(&self, path: &str) -> Result<Vec<String>, VfsError> {
        let tree = self.tree()?;
        let node = self.resolve(&tree, path)?;
        if !node.is_dir() {
            return Err(VfsError::BadInput(format!(
                "not a directory: {}",
                node.path
            )));
        }
        Ok(tree
            .children(&node.path)
            .into_iter()
            .map(|child| child.name.clone())
            .collect())
    }

    fn stat(&self, path: &str) -> Result<FileStat, VfsError> {
        let tree = self.tree()?;
        let node = self.resolve(&tree, path)?;
        let size = if node.is_dir() {
            0
        } else {
            self.content(node)?.len()
        };
        let revision = self
            .data
            .as_ref()
            .map(|store| store.revision())
            .unwrap_or(0);
        Ok(FileStat {
            id: format!("urn:talk:vfs:{}", node.path),
            size,
            media_type: node.media_type.clone(),
            version: revision.to_string(),
            is_dir: node.kind == VfsNodeKind::Directory,
        })
    }

    fn read(&self, path: &str) -> Result<Vec<u8>, VfsError> {
        let tree = self.tree()?;
        let node = self.resolve(&tree, path)?;
        self.content(node)
    }

    fn write(&self, _path: &str, _data: &[u8]) -> Result<(), VfsError> {
        Err(VfsError::Denied(
            "the semantic VFS is read-only; use the data tool to change persistent data".into(),
        ))
    }

    fn remove(&self, _path: &str) -> Result<(), VfsError> {
        Err(VfsError::Denied(
            "the semantic VFS is read-only; paths cannot be removed".into(),
        ))
    }

    fn rename(&self, _from: &str, _to: &str) -> Result<(), VfsError> {
        Err(VfsError::Denied(
            "the semantic VFS is read-only; paths cannot be moved".into(),
        ))
    }

    fn copy(&self, _from: &str, _to: &str) -> Result<(), VfsError> {
        Err(VfsError::Denied(
            "the semantic VFS is read-only; paths cannot be copied".into(),
        ))
    }

    fn lsinfo(&self, path: &str, options: &LsInfoOptions) -> Result<String, VfsError> {
        let tree = self.tree()?;
        lsinfo::render(&tree, path, options)
    }

    fn rdf_query(&self, query: &str) -> Result<String, VfsError> {
        let tree = self.tree()?;
        rdf_view::query(&tree, self.data.as_deref(), query)
    }

    fn rdf_traverse(&self, path: &str) -> Result<String, VfsError> {
        let tree = self.tree()?;
        rdf_view::traverse(&tree, path)
    }

    fn rdf_explain(&self, path: &str) -> Result<String, VfsError> {
        let tree = self.tree()?;
        rdf_view::explain(&tree, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rdf::RdfStore;
    use crate::runtime::IdentityService;
    use std::sync::Arc;

    fn files() -> (Arc<RdfStore>, VfsFiles) {
        let store = Arc::new(RdfStore::in_memory().unwrap());
        let files = VfsFiles::new(store.clone(), store.clone()).unwrap();
        (store, files)
    }

    #[test]
    fn user_tree_lists_files_and_reads_empty_name() {
        let (_store, files) = files();
        assert_eq!(
            files.list("/user").unwrap(),
            vec!["name.txt".to_string(), "profile.ttl".to_string()]
        );
        assert_eq!(files.read("/user/name.txt").unwrap(), b"");
        let profile = String::from_utf8(files.read("/user/profile.ttl").unwrap()).unwrap();
        assert!(profile.contains("urn:mm:role"));
    }

    #[test]
    fn writes_and_removals_are_denied() {
        let (_store, files) = files();
        assert!(matches!(
            files.write("/user/name.txt", b"Ada"),
            Err(VfsError::Denied(_))
        ));
        assert!(matches!(
            files.remove("/user/name.txt"),
            Err(VfsError::Denied(_))
        ));
        assert!(matches!(
            files.rename("/user/name.txt", "/user/other.txt"),
            Err(VfsError::Denied(_))
        ));
        assert!(matches!(
            files.copy("/user/name.txt", "/user/other.txt"),
            Err(VfsError::Denied(_))
        ));
    }

    #[test]
    fn unknown_and_traversal_paths_fail() {
        let (_store, files) = files();
        assert!(matches!(
            files.read("/user/missing.txt"),
            Err(VfsError::NotFound(_))
        ));
        assert!(matches!(files.list("/missing"), Err(VfsError::NotFound(_))));
        assert!(matches!(
            files.read("/user/../etc/passwd"),
            Err(VfsError::Denied(_))
        ));
        assert!(matches!(
            files.read("user/name.txt"),
            Err(VfsError::BadInput(_))
        ));
    }

    #[test]
    fn sessions_are_listed_and_transcripts_are_readable_but_read_only() {
        let (store, files) = files();
        assert!(files.list("/sessions").unwrap().is_empty());
        let first = store.create_session().unwrap();
        store
            .append_message(&first, "user", "Hello from Ada", None, None)
            .unwrap();
        let listed = files.list("/sessions").unwrap();
        assert_eq!(listed, vec![first.clone()]);
        assert_eq!(
            files.list(&format!("/sessions/{first}")).unwrap(),
            vec!["transcript.ttl".to_string()]
        );
        let path = format!("/sessions/{first}/transcript.ttl");
        let transcript = String::from_utf8(files.read(&path).unwrap()).unwrap();
        assert_eq!(transcript, store.read_transcript_turtle(&first).unwrap());
        assert!(transcript.contains("Hello from Ada"));
        assert_eq!(files.stat(&path).unwrap().media_type, "text/turtle");
        assert!(!files.stat(&path).unwrap().is_dir);
        assert!(matches!(files.write(&path, b"x"), Err(VfsError::Denied(_))));
        assert!(matches!(files.remove(&path), Err(VfsError::Denied(_))));
        assert!(matches!(
            files.read("/sessions/missing/transcript.ttl"),
            Err(VfsError::NotFound(_))
        ));
    }

    #[test]
    fn catalog_descriptions_cover_required_roots() {
        // Keep identity and history unused warnings away.
        let store = Arc::new(RdfStore::in_memory().unwrap());
        let _ = store.read_name().unwrap();
        for root in tree::VFS_ROOTS {
            assert!(
                tree::builtin_description(&format!("/{root}")).is_some(),
                "missing description for /{root}"
            );
        }
    }
}
