//! Talk VFS: the standard VFS resolver over an RDF-backed provider.

use std::sync::{Arc, Mutex};

use vfs_builder::filesystem;
use vfs_filesystem::{Filesystem, OpenMode};
use vfs_namespace::DynamicBinding;
use vfs_projection::{EffectiveIndex, VfsError, WriteRule};
use vfs_providers::Provider;
use vfs_types::{Node, NodeId};

use crate::error::TalkError;
use crate::runtime::{ConversationHistory, EnvironmentFiles, FileStat, IdentityService};

const SESSIONS_SOURCE: &str = "rdf";
const SESSIONS_TEMPLATE: &str = "session";
const TRANSCRIPT_NODE_PREFIX: &str = "urn:vfs:node:dyn:rdf:session:";
const TRANSCRIPT_FILE: &str = "transcript.ttl";

/// Prefix shown when the user name file is read.
pub(crate) const NAME_LABEL: &str = "The user's name is: ";

/// RDF provider for `/user/name.txt`, `/user/profile.ttl`, and session transcripts.
struct RdfVfsProvider {
    identity: Arc<dyn IdentityService>,
    history: Arc<dyn ConversationHistory>,
    name_node: NodeId,
    profile_node: NodeId,
}

impl RdfVfsProvider {
    fn new(
        identity: Arc<dyn IdentityService>,
        history: Arc<dyn ConversationHistory>,
        name_node: NodeId,
        profile_node: NodeId,
    ) -> Self {
        Self {
            identity,
            history,
            name_node,
            profile_node,
        }
    }
}

fn identity_error(error: TalkError) -> VfsError {
    match error {
        TalkError::InvalidName(message) => VfsError::BadInput(message),
        TalkError::NotFound(message) => VfsError::NotFound(message),
        other => VfsError::BackendDown(other.to_string()),
    }
}

fn transcript_session(node: &NodeId) -> Option<&str> {
    let id = node.0.as_str();
    let session = id.strip_prefix(TRANSCRIPT_NODE_PREFIX)?;
    session.strip_suffix("/transcript.ttl")
}

fn slice_range(all: Vec<u8>, range: Option<(u64, u64)>) -> Result<Vec<u8>, VfsError> {
    match range {
        None => Ok(all),
        Some((start, len)) => {
            let start = usize::try_from(start)
                .map_err(|_| VfsError::BadInput("range past end".into()))?;
            if start > all.len() {
                return Err(VfsError::BadInput("range past end".into()));
            }
            let len = usize::try_from(len).unwrap_or(usize::MAX);
            let end = start.saturating_add(len).min(all.len());
            Ok(all[start..end].to_vec())
        }
    }
}

impl Provider for RdfVfsProvider {
    fn id(&self) -> &str {
        "rdf"
    }

    fn lookup(&self, _dir: &NodeId, _name: &str) -> Result<Option<Node>, VfsError> {
        Ok(None)
    }

    fn read(&self, node: &NodeId, range: Option<(u64, u64)>) -> Result<Vec<u8>, VfsError> {
        let all = if node == &self.name_node {
            let name = self.identity.read_name().map_err(identity_error)?;
            match name {
                Some(name) => format!("{NAME_LABEL}{name}").into_bytes(),
                None => Vec::new(),
            }
        } else if node == &self.profile_node {
            self.identity
                .profile_turtle()
                .map_err(identity_error)?
                .into_bytes()
        } else if let Some(session_id) = transcript_session(node) {
            self.history
                .read_transcript_turtle(session_id)
                .map_err(identity_error)?
                .into_bytes()
        } else {
            return Err(VfsError::NotFound(node.0.clone()));
        };
        slice_range(all, range)
    }

    fn write(&self, node: &NodeId, data: &[u8], rule: WriteRule) -> Result<String, VfsError> {
        if node != &self.name_node {
            return Err(VfsError::Denied("path is read-only".into()));
        }
        let text = String::from_utf8(data.to_vec())
            .map_err(|_| VfsError::BadInput("name must be UTF-8 text".into()))?;
        let body = match rule {
            WriteRule::Replace => text,
            WriteRule::Append => {
                let mut current = self
                    .identity
                    .read_name()
                    .map_err(identity_error)?
                    .unwrap_or_default();
                current.push_str(&text);
                current
            }
            _ => return Err(VfsError::Denied("write rule is not supported".into())),
        };
        self.identity.write_name(&body).map_err(identity_error)?;
        Ok(self.identity.graph_revision().to_string())
    }

    fn remove(&self, _node: &NodeId) -> Result<(), VfsError> {
        Err(VfsError::Denied("VFS files cannot be removed".into()))
    }
}

/// File face over the standard VFS filesystem.
pub struct VfsFiles {
    fs: Mutex<Filesystem>,
    history: Arc<dyn ConversationHistory>,
    sessions_node: NodeId,
}

impl VfsFiles {
    /// Build the VFS tree and bind the RDF provider.
    pub fn new(
        identity: Arc<dyn IdentityService>,
        history: Arc<dyn ConversationHistory>,
    ) -> Result<Self, TalkError> {
        let mut builder = filesystem("talk");
        let root = builder.root();
        let user = builder.directory(&root, "user", false)?;
        let name = builder.file(&user, "name.txt", "text/plain", true)?;
        builder.generate(&name, "write");
        let profile = builder.file(&user, "profile.ttl", "text/turtle", false)?;
        let sessions = builder.directory(&root, "sessions", true)?;
        builder.enumerate(&sessions, SESSIONS_SOURCE);
        let definition = builder.compose()?;

        let provider: Arc<dyn Provider> = Arc::new(RdfVfsProvider::new(
            identity,
            history.clone(),
            name.clone(),
            profile.clone(),
        ));
        let mut fs = Filesystem::new(EffectiveIndex::build(&definition));
        fs.register_provider(provider);
        fs.bind_provider(&name, "rdf");
        fs.bind_provider(&profile, "rdf");

        let files = Self {
            fs: Mutex::new(fs),
            history,
            sessions_node: sessions,
        };
        files.refresh_sessions()?;
        Ok(files)
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Filesystem>, VfsError> {
        self.fs
            .lock()
            .map_err(|_| VfsError::BackendDown("VFS lock is poisoned".into()))
    }

    fn refresh_sessions(&self) -> Result<(), VfsError> {
        let keys = self.history.list_sessions().map_err(identity_error)?;
        let mut fs = self.lock()?;
        fs.add_dynamic(
            &self.sessions_node,
            DynamicBinding {
                source: SESSIONS_SOURCE.into(),
                template: SESSIONS_TEMPLATE.into(),
                keys,
                files: vec![(TRANSCRIPT_FILE.into(), "text/turtle".into())],
            },
        );
        Ok(())
    }
}

fn to_file_stat(stat: vfs_filesystem::Stat) -> FileStat {
    FileStat {
        id: stat.id,
        size: stat.size,
        media_type: stat.media_type,
        version: stat.version,
        is_dir: stat.is_dir,
    }
}

impl EnvironmentFiles for VfsFiles {
    fn list(&self, path: &str) -> Result<Vec<String>, VfsError> {
        self.refresh_sessions()?;
        self.lock()?.list(path, 0, usize::MAX, 0)
    }

    fn stat(&self, path: &str) -> Result<FileStat, VfsError> {
        self.refresh_sessions()?;
        self.lock()?.stat(path).map(to_file_stat)
    }

    fn read(&self, path: &str) -> Result<Vec<u8>, VfsError> {
        self.refresh_sessions()?;
        let mut fs = self.lock()?;
        let mut handle = fs.open(path, OpenMode::Read)?;
        fs.read(&mut handle, None)
    }

    fn write(&self, path: &str, data: &[u8]) -> Result<(), VfsError> {
        self.refresh_sessions()?;
        self.lock()?.write(path, data, WriteRule::Replace)?;
        Ok(())
    }

    fn remove(&self, path: &str) -> Result<(), VfsError> {
        self.refresh_sessions()?;
        self.lock()?.delete(path)
    }

    fn rename(&self, from: &str, to: &str) -> Result<(), VfsError> {
        self.refresh_sessions()?;
        let mut fs = self.lock()?;
        let bytes = {
            let mut handle = fs.open(from, OpenMode::Read)?;
            fs.read(&mut handle, None)?
        };
        fs.write(to, &bytes, WriteRule::Replace)?;
        fs.delete(from)
    }

    fn copy(&self, from: &str, to: &str) -> Result<(), VfsError> {
        self.refresh_sessions()?;
        let mut fs = self.lock()?;
        let bytes = {
            let mut handle = fs.open(from, OpenMode::Read)?;
            fs.read(&mut handle, None)?
        };
        fs.write(to, &bytes, WriteRule::Replace)?;
        Ok(())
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

    struct WriteFailingIdentity {
        inner: Arc<RdfStore>,
    }

    impl IdentityService for WriteFailingIdentity {
        fn read_name(&self) -> Result<Option<String>, TalkError> {
            self.inner.read_name()
        }

        fn write_name(&self, _name: &str) -> Result<(), TalkError> {
            Err(TalkError::Rdf("simulated RDF write failure".into()))
        }

        fn profile_turtle(&self) -> Result<String, TalkError> {
            self.inner.profile_turtle()
        }

        fn graph_revision(&self) -> u64 {
            self.inner.graph_revision()
        }
    }

    #[test]
    fn rdf_write_failure_maps_to_backend_down_and_keeps_old_name() {
        let store = Arc::new(RdfStore::in_memory().unwrap());
        store.write_name("Ada").unwrap();
        let identity: Arc<dyn IdentityService> = Arc::new(WriteFailingIdentity {
            inner: store.clone(),
        });
        let files = VfsFiles::new(identity, store.clone()).unwrap();
        let error = files.write("/user/name.txt", b"Grace").unwrap_err();
        assert!(
            matches!(error, VfsError::BackendDown(_)),
            "unexpected error: {error:?}"
        );
        assert_eq!(store.read_name().unwrap().as_deref(), Some("Ada"));
        assert_eq!(
            files.read("/user/name.txt").unwrap(),
            b"The user's name is: Ada"
        );
    }

    #[test]
    fn user_tree_lists_expected_files_and_reads_empty_name() {
        let (_store, files) = files();
        let names = files.list("/user").unwrap();
        assert_eq!(names, vec!["name.txt".to_string(), "profile.ttl".to_string()]);
        assert_eq!(files.read("/user/name.txt").unwrap(), b"");
        let profile = String::from_utf8(files.read("/user/profile.ttl").unwrap()).unwrap();
        assert!(profile.contains("urn:mm:role"));
    }

    #[test]
    fn name_write_maps_to_rdf_and_profile_updates() {
        let (store, files) = files();
        files.write("/user/name.txt", b"Ada").unwrap();
        assert_eq!(
            files.read("/user/name.txt").unwrap(),
            b"The user's name is: Ada"
        );
        assert_eq!(store.read_name().unwrap().as_deref(), Some("Ada"));
        let profile = String::from_utf8(files.read("/user/profile.ttl").unwrap()).unwrap();
        assert!(
            profile.contains("<urn:mm:person:user> <urn:mm:name> \"Ada\" ."),
            "{profile}"
        );
        assert_eq!(files.stat("/user/name.txt").unwrap().size, 23);
    }

    #[test]
    fn unknown_paths_are_not_found() {
        let (_store, files) = files();
        assert!(matches!(
            files.read("/user/missing.txt"),
            Err(VfsError::NotFound(_))
        ));
        assert!(matches!(
            files.list("/missing"),
            Err(VfsError::NotFound(_))
        ));
    }

    #[test]
    fn removing_name_or_writing_profile_is_denied() {
        let (_store, files) = files();
        assert!(matches!(
            files.remove("/user/name.txt"),
            Err(VfsError::Denied(_))
        ));
        assert!(matches!(
            files.remove("/user/profile.ttl"),
            Err(VfsError::Denied(_))
        ));
        assert!(matches!(
            files.write("/user/profile.ttl", b"nope"),
            Err(VfsError::Denied(_))
        ));
        assert_eq!(files.read("/user/name.txt").unwrap(), b"");
    }

    #[test]
    fn invalid_name_returns_bad_input() {
        let (_store, files) = files();
        assert!(matches!(
            files.write("/user/name.txt", b"   "),
            Err(VfsError::BadInput(_))
        ));
    }

    #[test]
    fn sessions_appear_and_transcripts_are_readable_but_read_only() {
        let (store, files) = files();
        assert!(files.list("/sessions").unwrap().is_empty());
        let first = store.create_session().unwrap();
        store
            .append_message(&first, "user", "Hello from Ada", None, None)
            .unwrap();
        let second = store.create_session().unwrap();
        let listed = files.list("/sessions").unwrap();
        assert!(listed.contains(&first));
        assert!(listed.contains(&second));
        assert_eq!(files.list("/sessions").unwrap().len(), 2);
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
}
